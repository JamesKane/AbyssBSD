// SPDX-License-Identifier: BSD-2-Clause
//! The decoder as programs use it: a Video for Linux 2 memory-to-memory device
//! (`/dev/videoN`, `sys/v4l2`), which takes a stream on its output queue and gives pictures on
//! its capture queue (Iris specification 03).
//!
//! An open file is one decoder session ([`super::session`]), opened when the stream's queue
//! first starts. What the firmware sends comes in the codec's interrupt thread
//! ([`Watcher::came`]) and goes on to the file from there. What needs an answer from the
//! firmware is done in the thread of the program that asks, or in the driver's thread
//! ([`Video::attend`]) for what no program asks: the pictures' port is started there when a
//! program set its queue up before the stream's settings were known and they turn out to
//! fit, and a closed file's session is closed there.
//!
//! A buffer's pages are lent to the codec through the SMMU for as long as the firmware may
//! use them: a lease dropped while its port runs stays with the session until that closes.

use alloc::boxed::Box;
use alloc::format;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;
use abi::v4l2 as abi_v;
use qcom_iris::session::{Port, Settings};
use qcom_iris::sizes::{self, Codec, Picture};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;
use v4l2::{
    Command, Context, Done, Format, FormatName, Given, Handle, Lease, Names, Notice, Rect, Side,
    Sizes,
};
use vm::dma::{DmaMemory, Lent};

use super::session::{Session, Trouble, Watcher};
use super::{Shared, Video};
use crate::Device;

/// A file's turn at what waits for the firmware: taken after the core's own for the file.
static TURN: LockClass = LockClass::new("iris decoder", 430);

/// The least and most of a picture's width and height (03 §2).
const LEAST: u32 = 128;
const MOST: u32 = 8192;
/// The stream a file is for until it says: 320 by 240 (03 §2).
const FIRST: (u32, u32) = (320, 240);
/// How many pictures' buffers a stream needs until the firmware has said (03 §4).
const PICTURES: u32 = 4;
/// How long one of a stream's first buffers waits for the firmware to say the stream's
/// settings, and how many of them do.
const SETTINGS_NS: u64 = 250_000_000;
const HURRIED: u32 = 4;
/// How long a new stream waits for the sessions of closed files to be closed.
const CLOSING_NS: u64 = 5_000_000_000;
/// The firmware's picture types (02 §5.10): a picture decodable alone, one predicted from
/// earlier ones, one from both sides.
const KEY: u32 = 0x1 | 0x8 | 0x10 | 0x20;
const PREDICTED: u32 = 0x2;
const BOTH_WAYS: u32 = 0x4;

/// The stream formats, and the codec of each (03 §2).
const STREAMS: [(u32, Codec, &str); 3] = [
    (abi_v::V4L2_PIX_FMT_H264, Codec::H264, "H.264"),
    (abi_v::V4L2_PIX_FMT_HEVC, Codec::Hevc, "HEVC"),
    (abi_v::V4L2_PIX_FMT_VP9, Codec::Vp9, "VP9"),
];

/// The codec of a stream format; H.264 for one the decoder has not.
fn codec_of(fourcc: u32) -> Codec {
    STREAMS
        .iter()
        .find(|f| f.0 == fourcc)
        .map_or(Codec::H264, |f| f.1)
}

fn fourcc_of(codec: Codec) -> u32 {
    STREAMS
        .iter()
        .find(|f| f.1 == codec)
        .map_or(abi_v::V4L2_PIX_FMT_H264, |f| f.0)
}

fn errno(e: &Trouble) -> Errno {
    match e {
        Trouble::Busy(_) => Errno::EBUSY,
        Trouble::NoMemory => Errno::ENOMEM,
        Trouble::Firmware(_) => Errno::ENXIO,
        Trouble::Silent(_) | Trouble::Refused(..) => Errno::EIO,
    }
}

/// The memory shared with the codec's firmware, which the first program to come starts and
/// which then stays.
pub(super) fn firmware(dev: &Arc<Device>, s: &Sleepable) -> Result<Arc<Shared>, Errno> {
    let video = dev.video.as_ref().ok_or(Errno::ENXIO)?;
    if video.running().is_err() {
        if video.starting.swap(true, Ordering::AcqRel) {
            return Err(Errno::EBUSY);
        }
        let name = qcom_iris::boot::FIRMWARE;
        let image = drm::read_firmware(s, name).map_err(|e| format!("no {name}: {e:?}"));
        let text = video.run(s, image);
        dev.log(format_args!("video codec: {text}"));
        video.starting.store(false, Ordering::Release);
    }
    video.running().map_err(|_| Errno::ENXIO)
}

/// Who a lease is of: told when it is dropped.
pub(super) trait Holder: Send + Sync {
    /// A lease of `side` goes. Returns `lent` if the firmware cannot be using its pages,
    /// and keeps it otherwise until the session closes.
    fn let_go(&self, side: Side, lent: Lent) -> Option<Lent>;
}

/// A file whose session the driver's thread closes.
pub(crate) trait Closing: Send + Sync {
    fn finish(&self, s: &Sleepable);
}

/// The kernel's errno for what went wrong with a session.
pub(super) fn errno_of(e: &Trouble) -> Errno {
    errno(e)
}

/// The device: the codec of one `msm`.
pub(crate) struct Decoder(pub(crate) Arc<Device>);

impl v4l2::Device for Decoder {
    fn names(&self) -> Names {
        Names {
            driver: "iris_driver",
            card: "Iris Decoder",
            bus: "platform:qcom-iris-decoder",
        }
    }

    fn open(&self, s: &Sleepable, file: Arc<Handle>) -> Result<Arc<dyn Context>, Errno> {
        let m = firmware(&self.0, s)?;
        let mut set = Settings::guess(Codec::H264);
        (set.width, set.height) = FIRST;
        let ctx = Arc::new_cyclic(|me| Ctx {
            me: me.clone(),
            dev: Arc::clone(&self.0),
            shared: m,
            file,
            turn: Mutex::new(&TURN, ()),
            lent: AtomicU32::new(0),
            state: SpinLock::new(State {
                session: None,
                codec: Codec::H264,
                format: Picture::Nv12,
                set,
                known: false,
                hurried: 0,
                stream_on: false,
                capture_on: false,
                pictures_on: false,
                held: Vec::new(),
                picture_bytes: 0,
                drain: Drain::No,
                closed: false,
                yard: Vec::new(),
                colorspace: 0,
                color: [0; 3],
            }),
        });
        Ok(ctx)
    }
}

/// Where a file is with the end of its stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drain {
    No,
    /// Asked before the pictures' port ran: sent to the firmware once it does.
    Wanted,
    /// The firmware gives what it still holds.
    Running,
    /// The last picture came: the session waits to be told to go on.
    Done,
}

struct State {
    session: Option<Arc<Session>>,
    /// The codec of the stream's format.
    codec: Codec,
    /// The pictures' format: the program's choice until the stream's depth is known.
    format: Picture,
    /// The stream's settings: the firmware's once `known`, a guess from what the program
    /// said of the stream before.
    set: Settings,
    known: bool,
    /// How many stream buffers have waited for the settings.
    hurried: u32,
    /// The program has started the queue.
    stream_on: bool,
    capture_on: bool,
    /// The firmware's port for the pictures runs.
    pictures_on: bool,
    /// Pictures' buffers the program gave before that port ran.
    held: Vec<Given>,
    /// The bytes of a pictures' buffer as the program last made them.
    picture_bytes: u32,
    drain: Drain,
    closed: bool,
    /// Leases the program dropped while the firmware might use their pages.
    yard: Vec<Lent>,
    /// The colour description the program gave with the stream, said of the pictures too.
    colorspace: u32,
    color: [u8; 3],
}

/// An open file's decoder.
pub(crate) struct Ctx {
    me: Weak<Ctx>,
    dev: Arc<Device>,
    shared: Arc<Shared>,
    file: Arc<Handle>,
    turn: Mutex<()>,
    /// How many pictures' buffers are lent.
    lent: AtomicU32,
    state: SpinLock<State>,
}

/// The width in samples, the lines, the bytes of a line and the bytes of a picture of
/// `format` for a stream of `set` (03 §2.2).
fn picture(set: &Settings, format: Picture) -> (u32, u32, u32, u32) {
    let (width, lines) = format
        .stride_lines(set.width, set.height)
        .unwrap_or((set.width, set.height));
    let line = if format == Picture::P010 {
        2 * width
    } else {
        width
    };
    let bytes = u32::try_from(format.bytes(set.width, set.height)).unwrap_or(u32::MAX);
    (width, lines, line, bytes)
}

/// The format of pictures for a stream of `depth` bits (03 §2.2).
const fn format_for(depth: u32) -> Picture {
    if depth > 8 {
        Picture::P010
    } else {
        Picture::Nv12
    }
}

impl Ctx {
    fn video(&self) -> Result<&Video, Errno> {
        self.dev.video.as_ref().ok_or(Errno::ENXIO)
    }

    fn fail(&self, what: &str, e: &Trouble) -> Errno {
        self.dev
            .log(format_args!("video codec: {what}: {}", e.text()));
        errno(e)
    }

    /// Starts the firmware's port for the pictures, if the program has started its queue,
    /// the stream's settings are known and the program's buffers fit them. With the turn.
    fn begin_pictures(&self, s: &Sleepable) -> Result<(), Errno> {
        let v = self.video()?;
        let (session, format) = {
            let state = self.state.lock();
            let (_, _, _, bytes) = picture(&state.set, state.format);
            let fits = state.picture_bytes >= bytes
                && self.lent.load(Ordering::Acquire) >= state.set.pictures;
            if !state.capture_on || state.pictures_on || !state.known || !fits {
                return Ok(());
            }
            let Some(session) = state.session.clone() else {
                return Ok(());
            };
            (session, state.format)
        };
        let set = session
            .start_pictures(v, s, format)
            .map_err(|e| self.fail("the pictures' port", &e))?;
        let (held, drain) = {
            let mut state = self.state.lock();
            state.set = set;
            state.pictures_on = true;
            let drain = state.drain == Drain::Wanted;
            (core::mem::take(&mut state.held), drain)
        };
        for b in held {
            session
                .queue_picture(v, b.index, b.address, b.length)
                .map_err(|e| self.fail("a picture's buffer", &e))?;
        }
        if drain {
            session
                .begin_drain(v)
                .map_err(|e| self.fail("the drain", &e))?;
            self.state.lock().drain = Drain::Running;
        }
        Ok(())
    }

    /// What the driver's thread does for the file: see [`Video::attend`].
    fn attend(&self, s: &Sleepable) {
        let _turn = self.turn.lock(s);
        if !self.state.lock().closed {
            let _ = self.begin_pictures(s);
        }
    }
}

impl Closing for Ctx {
    /// Closes the session of a file that is closed, and lets go of what its leases kept.
    fn finish(&self, s: &Sleepable) {
        let _turn = self.turn.lock(s);
        // The session stays where the leases look for it until the firmware has closed it:
        // the file's buffers go while this runs, and the firmware still writes to them.
        let Some(session) = self.state.lock().session.clone() else {
            return;
        };
        let closed = match self.video() {
            Ok(v) => session.close(v, s),
            Err(_) => Ok(()),
        };
        let yard = {
            let mut state = self.state.lock();
            state.session = None;
            core::mem::take(&mut state.yard)
        };
        if let Ok(v) = self.video() {
            v.answered.wake_all();
        }
        if let Err(e) = closed {
            self.dev.log(format_args!(
                "video codec: a session did not close: {}",
                e.text()
            ));
            // The firmware may still write to them.
            core::mem::forget(yard);
        }
    }
}

impl Ctx {
    fn ask_thread(&self) {
        let Ok(v) = self.video() else {
            return;
        };
        if let Some(me) = self.me.upgrade() {
            v.attention.lock().push(me);
        }
        self.dev.queue.wake_all();
    }
}

impl Watcher for Ctx {
    fn came(&self, session: &Session) {
        // A drain's answer is waited for by nobody: the last picture says as much.
        let _ = session.take_drained();
        while let Some(index) = session.take_stream_back() {
            self.file.done(
                Side::Output,
                &Done {
                    index,
                    used: 0,
                    stamp_ns: 0,
                    flags: 0,
                },
            );
        }
        while let Some(p) = session.take_picture() {
            let mut flags = 0;
            if p.kind & KEY != 0 {
                flags |= abi_v::V4L2_BUF_FLAG_KEYFRAME;
            } else if p.kind & PREDICTED != 0 {
                flags |= abi_v::V4L2_BUF_FLAG_PFRAME;
            } else if p.kind & BOTH_WAYS != 0 {
                flags |= abi_v::V4L2_BUF_FLAG_BFRAME;
            }
            if p.last {
                flags |= abi_v::V4L2_BUF_FLAG_LAST;
            }
            // Nothing to show: damaged, or empty with nothing to say why (03 §6).
            let bad = p.bad || (p.bytes == 0 && !p.last);
            if bad {
                flags |= abi_v::V4L2_BUF_FLAG_ERROR;
            }
            let ended = p.drained && {
                let mut state = self.state.lock();
                let running = state.drain == Drain::Running;
                if running {
                    state.drain = Drain::Done;
                }
                running
            };
            self.file.done(
                Side::Capture,
                &Done {
                    index: p.index,
                    used: if bad { 0 } else { p.bytes },
                    stamp_ns: p.stamp,
                    flags,
                },
            );
            if ended {
                self.file.notice(Notice::EndOfStream);
            }
        }
        if let Some(set) = session.take_change() {
            {
                let mut state = self.state.lock();
                state.set = set;
                state.known = true;
                state.format = format_for(set.depth);
            }
            self.file.notice(Notice::SourceChange);
            self.ask_thread();
        }
    }
}

/// A buffer's pages in the codec's reach.
pub(super) struct Lend {
    ctx: Arc<dyn Holder>,
    side: Side,
    lent: Option<Lent>,
    ranges: Vec<(u64, u64)>,
    memory: &'static dyn DmaMemory,
}

impl Lend {
    /// A lease of `ranges`, which `holder`'s device reaches through `shared`'s SMMU domain.
    pub(super) fn new(
        holder: Arc<dyn Holder>,
        shared: &Shared,
        side: Side,
        ranges: &[(u64, u64)],
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Self, Errno> {
        let tag = &shared.tag;
        let domain = tag.domain().ok_or(Errno::ENXIO)?;
        let lent =
            Lent::new(domain, ranges, true, tag.constraints(), pages).map_err(|_| Errno::ENOMEM)?;
        Ok(Self {
            ctx: holder,
            side,
            lent: Some(lent),
            ranges: ranges.to_vec(),
            memory: tag.memory(),
        })
    }

    /// Calls `f` for the kernel's address and length of each part of the first `bytes`.
    fn parts(&self, bytes: u64, f: &dyn Fn(*const u8, usize)) {
        let mut left = bytes;
        for &(pa, len) in &self.ranges {
            if left == 0 {
                break;
            }
            let now = len.min(left);
            f(
                self.memory.virt(pa).as_ptr(),
                usize::try_from(now).unwrap_or(0),
            );
            left -= now;
        }
    }
}

impl Lease for Lend {
    fn address(&self) -> u64 {
        self.lent.as_ref().map_or(0, Lent::addr)
    }

    fn for_device(&self, bytes: u64) {
        match self.side {
            // The stream as the program wrote it.
            Side::Output => self.parts(bytes, &|va, len| self.memory.clean(va, len)),
            // Nothing of the program's is to be written over what the codec puts there.
            Side::Capture => self.parts(bytes, &|va, len| self.memory.invalidate(va, len)),
        }
    }

    fn for_program(&self, bytes: u64) {
        self.parts(bytes, &|va, len| self.memory.invalidate(va, len));
    }
}

impl Drop for Lend {
    fn drop(&mut self) {
        if let Some(lent) = self.lent.take() {
            drop(self.ctx.let_go(self.side, lent));
        }
    }
}

impl Holder for Ctx {
    fn let_go(&self, side: Side, lent: Lent) -> Option<Lent> {
        if side == Side::Capture {
            self.lent.fetch_sub(1, Ordering::AcqRel);
        }
        let mut state = self.state.lock();
        let in_use = state.session.is_some()
            && match side {
                Side::Output => state.stream_on,
                Side::Capture => state.pictures_on,
            };
        if in_use {
            state.yard.push(lent);
            None
        } else {
            Some(lent)
        }
    }
}

impl Context for Ctx {
    fn formats(&self, side: Side, index: u32) -> Option<FormatName> {
        match side {
            Side::Output => STREAMS.get(index as usize).map(|f| FormatName {
                fourcc: f.0,
                flags: abi_v::V4L2_FMT_FLAG_COMPRESSED | abi_v::V4L2_FMT_FLAG_DYN_RESOLUTION,
                description: f.2,
            }),
            Side::Capture => match index {
                0 => Some(FormatName {
                    fourcc: abi_v::V4L2_PIX_FMT_NV12,
                    flags: 0,
                    description: "Y/UV 4:2:0",
                }),
                1 => Some(FormatName {
                    fourcc: abi_v::V4L2_PIX_FMT_P010,
                    flags: 0,
                    description: "10-bit Y/UV 4:2:0",
                }),
                _ => None,
            },
        }
    }

    fn sizes(&self, fourcc: u32) -> Option<Sizes> {
        (fourcc == abi_v::V4L2_PIX_FMT_NV12
            || fourcc == abi_v::V4L2_PIX_FMT_P010
            || STREAMS.iter().any(|f| f.0 == fourcc))
        .then_some(Sizes {
            width: (LEAST, MOST, 1),
            height: (LEAST, MOST, 1),
        })
    }

    fn format(&self, side: Side) -> Format {
        let state = self.state.lock();
        let set = &state.set;
        match side {
            Side::Output => {
                let codec = state.codec;
                let (width, height) = sizes::coded(codec, set.width, set.height);
                Format {
                    width,
                    height,
                    fourcc: fourcc_of(codec),
                    size: u32::try_from(sizes::stream(codec, width, height)).unwrap_or(u32::MAX),
                    line: 0,
                    colorspace: state.colorspace,
                    color: state.color,
                }
            }
            Side::Capture => {
                let (width, lines, line, bytes) = picture(set, state.format);
                Format {
                    width,
                    height: lines,
                    fourcc: if state.format == Picture::P010 {
                        abi_v::V4L2_PIX_FMT_P010
                    } else {
                        abi_v::V4L2_PIX_FMT_NV12
                    },
                    size: bytes,
                    line,
                    colorspace: state.colorspace,
                    color: state.color,
                }
            }
        }
    }

    fn try_format(&self, side: Side, f: &mut Format) {
        match side {
            Side::Output => {
                // A program that does not know the stream says nothing of its size.
                let (w, h) = if f.width == 0 || f.height == 0 {
                    FIRST
                } else {
                    (f.width, f.height)
                };
                let codec = codec_of(f.fourcc);
                let (width, height) =
                    sizes::coded(codec, w.clamp(LEAST, MOST), h.clamp(LEAST, MOST));
                *f = Format {
                    width,
                    height,
                    fourcc: fourcc_of(codec),
                    size: u32::try_from(sizes::stream(codec, width, height)).unwrap_or(u32::MAX),
                    line: 0,
                    ..*f
                };
            }
            // The pictures are as the stream has them.
            Side::Capture => *f = self.format(side),
        }
    }

    fn set_format(&self, side: Side, f: &mut Format) -> Result<(), Errno> {
        if side == Side::Capture {
            // The program's choice holds until the stream says how deep its samples are.
            let mut state = self.state.lock();
            if !state.known {
                state.format = if f.fourcc == abi_v::V4L2_PIX_FMT_P010 {
                    Picture::P010
                } else {
                    Picture::Nv12
                };
            }
        }
        self.try_format(side, f);
        if side == Side::Output {
            let mut state = self.state.lock();
            if state.stream_on || state.session.is_some() {
                return Err(Errno::EBUSY);
            }
            state.codec = codec_of(f.fourcc);
            state.set = Settings::guess(state.codec);
            state.known = false;
            state.set.width = f.width;
            state.set.height = f.height;
            state.colorspace = f.colorspace;
            state.color = f.color;
        }
        Ok(())
    }

    fn visible(&self) -> Rect {
        let state = self.state.lock();
        let set = &state.set;
        let [left, top, right, bottom] = if state.known { set.crop } else { [0; 4] };
        Rect {
            left,
            top,
            width: set.width.saturating_sub(left).saturating_sub(right),
            height: set.height.saturating_sub(top).saturating_sub(bottom),
        }
    }

    fn min_buffers(&self, side: Side) -> u32 {
        match side {
            Side::Output => 1,
            Side::Capture => {
                let state = self.state.lock();
                if state.known {
                    state.set.pictures
                } else {
                    PICTURES
                }
            }
        }
    }

    fn lend(
        &self,
        side: Side,
        length: u32,
        ranges: &[(u64, u64)],
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Box<dyn Lease>, Errno> {
        let me = self.me.upgrade().ok_or(Errno::ENXIO)?;
        let lend = Lend::new(me, &self.shared, side, ranges, pages)?;
        if side == Side::Capture {
            self.lent.fetch_add(1, Ordering::AcqRel);
            self.state.lock().picture_bytes = length;
        }
        Ok(Box::new(lend))
    }

    fn start(&self, s: &Sleepable, side: Side) -> Result<(), Errno> {
        let v = self.video()?;
        let _turn = self.turn.lock(s);
        match side {
            Side::Output => {
                let (session, codec, width, height) = {
                    let state = self.state.lock();
                    (
                        state.session.clone(),
                        state.codec,
                        state.set.width,
                        state.set.height,
                    )
                };
                let session = match session {
                    Some(session) => session,
                    None => {
                        // Sessions of files closed a moment ago may still be closing: each
                        // takes the driver's thread a tenth of a second.
                        let _ = bus::manager().wait_timeout(
                            s,
                            &v.answered,
                            &mut || v.sessions.lock().len() < super::session::SESSIONS,
                            CLOSING_NS,
                        );
                        let session = v.open(s, codec).map_err(|e| self.fail("a session", &e))?;
                        if let Some(me) = self.me.upgrade() {
                            session.watch(Some(me));
                        }
                        self.state.lock().session = Some(Arc::clone(&session));
                        session
                    }
                };
                session
                    .start_stream(v, s, width, height)
                    .map_err(|e| self.fail("the stream's port", &e))?;
                self.state.lock().stream_on = true;
                Ok(())
            }
            Side::Capture => {
                self.state.lock().capture_on = true;
                self.begin_pictures(s)
            }
        }
    }

    fn stop(&self, s: &Sleepable, side: Side) {
        let Ok(v) = self.video() else {
            return;
        };
        let _turn = self.turn.lock(s);
        let (session, port, runs) = {
            let mut state = self.state.lock();
            let (port, runs) = match side {
                Side::Output => {
                    state.drain = Drain::No;
                    (Port::Stream, core::mem::take(&mut state.stream_on))
                }
                Side::Capture => {
                    state.capture_on = false;
                    state.held.clear();
                    (Port::Pictures, core::mem::take(&mut state.pictures_on))
                }
            };
            (state.session.clone(), port, runs)
        };
        if let (Some(session), true) = (session, runs)
            && let Err(e) = session.stop(v, s, port)
        {
            let _ = self.fail("the stop of a port", &e);
        }
    }

    fn give(&self, s: &Sleepable, side: Side, b: &Given) -> Result<(), Errno> {
        let v = self.video()?;
        let session = {
            let mut state = self.state.lock();
            if side == Side::Capture && !state.pictures_on {
                state.held.push(*b);
                return Ok(());
            }
            state.session.clone().ok_or(Errno::EINVAL)?
        };
        match side {
            Side::Output if b.used == 0 => {
                // Nothing for the firmware in it.
                self.file.done(
                    side,
                    &Done {
                        index: b.index,
                        used: 0,
                        stamp_ns: 0,
                        flags: 0,
                    },
                );
                Ok(())
            }
            Side::Output => {
                session
                    .queue_stream(v, b.index, b.address, b.length, b.used, b.stamp_ns)
                    .map_err(|e| self.fail("a stream buffer", &e))?;
                // A program may ask for the pictures' format right after its first stream
                // buffers, without waiting to be told that the stream's settings are known
                // (FFmpeg does), and then keeps what it was told: a format of 8 bits for a
                // stream of 10, whose pictures never fit. The firmware says the settings in
                // some tens of milliseconds, so the first buffers wait that long for them.
                let wait = {
                    let mut state = self.state.lock();
                    let wait = !state.known && state.hurried < HURRIED;
                    state.hurried += u32::from(wait);
                    wait
                };
                if wait {
                    let _ = bus::manager().wait_timeout(
                        s,
                        &v.answered,
                        &mut || self.state.lock().known,
                        SETTINGS_NS,
                    );
                }
                Ok(())
            }
            Side::Capture => session
                .queue_picture(v, b.index, b.address, b.length)
                .map_err(|e| self.fail("a picture's buffer", &e)),
        }
    }

    fn command(&self, s: &Sleepable, c: Command) -> Result<(), Errno> {
        let v = self.video()?;
        let _turn = self.turn.lock(s);
        let (session, drain, pictures_on) = {
            let state = self.state.lock();
            if !state.stream_on {
                return Err(Errno::EBUSY);
            }
            (state.session.clone(), state.drain, state.pictures_on)
        };
        let session = session.ok_or(Errno::EBUSY)?;
        match (c, drain) {
            (Command::Stop, Drain::No | Drain::Done) if pictures_on => {
                if drain == Drain::Done {
                    session
                        .resume(v)
                        .map_err(|e| self.fail("the resumption", &e))?;
                }
                session
                    .begin_drain(v)
                    .map_err(|e| self.fail("the drain", &e))?;
                self.state.lock().drain = Drain::Running;
                Ok(())
            }
            (Command::Stop, Drain::No) => {
                self.state.lock().drain = Drain::Wanted;
                Ok(())
            }
            (Command::Stop, _) => Err(Errno::EBUSY),
            (Command::Start, Drain::Done) => {
                session
                    .resume(v)
                    .map_err(|e| self.fail("the resumption", &e))?;
                self.state.lock().drain = Drain::No;
                Ok(())
            }
            (Command::Start, _) => Ok(()),
        }
    }

    fn closed(&self) {
        let session = {
            let mut state = self.state.lock();
            state.closed = true;
            state.session.clone()
        };
        let Some(session) = session else {
            return;
        };
        session.watch(None);
        if let (Ok(v), Some(me)) = (self.video(), self.me.upgrade()) {
            v.closing.lock().push(me);
        }
        self.dev.queue.wake_all();
    }
}

impl Video {
    /// Whether the driver's thread has something to do for the decoder's files.
    pub(crate) fn wants_thread(&self) -> bool {
        !self.closing.lock().is_empty() || !self.attention.lock().is_empty()
    }

    /// What the decoder's files need of a thread that may wait for the firmware: the
    /// pictures' port of one whose stream's settings came, and the close of a session.
    pub(crate) fn attend(&self, s: &Sleepable) {
        let attention = core::mem::take(&mut *self.attention.lock());
        for ctx in attention {
            ctx.attend(s);
        }
        let closing = core::mem::take(&mut *self.closing.lock());
        for ctx in closing {
            ctx.finish(s);
        }
    }
}
