// SPDX-License-Identifier: BSD-2-Clause
//! The encoder as programs use it: a Video for Linux 2 memory-to-memory device
//! (`/dev/videoN`, `sys/v4l2`), which takes pictures on its output queue and gives a stream
//! on its capture queue (Iris specification 03 §6).
//!
//! An open file is one encoder session ([`super::session`]), opened when both queues have
//! started: the firmware's two ports start then, the pictures' first, and the buffers the
//! program gave before follow, pictures first. What the firmware sends comes in the codec's
//! interrupt thread ([`Watcher::came`]) and goes on to the file from there; a closed file's
//! session is closed by the driver's thread, as a decoder's is.

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;

use abi::errno::Errno;
use abi::v4l2 as abi_v;
use qcom_iris::encode::{self, Choices, RateControl};
use qcom_iris::session::Port;
use qcom_iris::sizes::{self, Codec, Picture};
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;
use v4l2::{
    Command, Context, Control, ControlKind, Done, Format, FormatName, Given, Handle, Lease, Names,
    Notice, Rect, Side, Sizes,
};
use vm::dma::Lent;

use super::program::{Closing, Holder, Lend, errno_of, firmware};
use super::session::{Session, Trouble, Watcher};
use super::{Shared, Video};
use crate::Device;

/// A file's turn at what waits for the firmware: taken after the core's own for the file.
static TURN: LockClass = LockClass::new("iris encoder", 431);

/// What a picture's line length is a multiple of, as its lines are of 32 (02 §6.3). The
/// codec was not given other lengths twice: the one boot that tried the picture's own width
/// ended in a reset of the machine.
const LINE: u32 = 128;
/// The least and most of a picture's width and height (03 §2).
const LEAST: u32 = 128;
const MOST: u32 = 8192;
/// The fewest buffers of a queue (03 §6.1).
const BUFFERS: u32 = 4;
/// How long a new stream waits for the sessions of closed files to be closed.
const CLOSING_NS: u64 = 5_000_000_000;
/// The firmware's picture types that can be decoded alone (02 §5.10).
const KEY: u32 = 0x1 | 0x8 | 0x10 | 0x20;
/// The most bits per second a program may ask for (03 §4.2).
const MOST_BITRATE: i32 = 245_000_000;

/// The stream formats, and the codec of each (03 §2).
const STREAMS: [(u32, Codec, &str); 2] = [
    (abi_v::V4L2_PIX_FMT_H264, Codec::H264, "H.264"),
    (abi_v::V4L2_PIX_FMT_HEVC, Codec::Hevc, "HEVC"),
];

const fn control(
    id: u32,
    name: &'static str,
    kind: ControlKind,
    range: (i32, i32, i32),
) -> Control {
    Control {
        id,
        name,
        kind,
        least: range.0,
        most: range.1,
        default: range.2,
    }
}

/// The controls (03 §4.2), by their numbers. Those for layers, long-term references,
/// rotation and refresh are not here: the session is made without them.
static CONTROLS: [Control; 17] = [
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_B_FRAMES,
        "Number of B Frames",
        ControlKind::Integer,
        (0, 0, 0),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_GOP_SIZE,
        "Video GOP Size",
        ControlKind::Integer,
        (0, 1 << 23, 59),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_BITRATE_MODE,
        "Video Bitrate Mode",
        ControlKind::Menu,
        (0, 1, 0),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_BITRATE,
        "Video Bitrate",
        ControlKind::Integer,
        (1, MOST_BITRATE, 20_000_000),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE,
        "Frame Level Rate Control Enable",
        ControlKind::Boolean,
        (1, 1, 1),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_HEADER_MODE,
        "Sequence Header Mode",
        ControlKind::Menu,
        (0, 1, 1),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME,
        "Force Key Frame",
        ControlKind::Button,
        (0, 0, 0),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_H264_MIN_QP,
        "H264 Minimum QP Value",
        ControlKind::Integer,
        (1, 51, 1),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_H264_MAX_QP,
        "H264 Maximum QP Value",
        ControlKind::Integer,
        (1, 51, 51),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_H264_ENTROPY_MODE,
        "H264 Entropy Mode",
        ControlKind::Menu,
        (0, 1, 1),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_H264_LEVEL,
        "H264 Level",
        ControlKind::Menu,
        (0, 17, 14),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_H264_PROFILE,
        "H264 Profile",
        ControlKind::Menu,
        (0, 17, 4),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MIN_QP,
        "HEVC Minimum QP Value",
        ControlKind::Integer,
        (1, 51, 1),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MAX_QP,
        "HEVC Maximum QP Value",
        ControlKind::Integer,
        (1, 51, 51),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_HEVC_PROFILE,
        "HEVC Profile",
        ControlKind::Menu,
        (0, 1, 0),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_HEVC_LEVEL,
        "HEVC Level",
        ControlKind::Menu,
        (0, 12, 7),
    ),
    control(
        abi_v::V4L2_CID_MPEG_VIDEO_PREPEND_SPSPPS_TO_IDR,
        "Prepend SPS and PPS to IDR",
        ControlKind::Boolean,
        (1, 1, 1),
    ),
];

/// The device: the codec of one `msm`.
pub(crate) struct Encoder(pub(crate) Arc<Device>);

impl v4l2::Device for Encoder {
    fn names(&self) -> Names {
        Names {
            driver: "iris_driver",
            card: "Iris Encoder",
            bus: "platform:qcom-iris-encoder",
        }
    }

    fn open(&self, s: &Sleepable, file: Arc<Handle>) -> Result<Arc<dyn Context>, Errno> {
        let m = firmware(&self.0, s)?;
        let first = Choices::default(Codec::H264);
        let ctx = Arc::new_cyclic(|me| Ctx {
            me: me.clone(),
            dev: Arc::clone(&self.0),
            shared: m,
            file,
            turn: Mutex::new(&TURN, ()),
            state: SpinLock::new(State {
                session: None,
                choices: first,
                asked: (first.width, first.height),
                h264: (first.profile, first.level),
                hevc: {
                    let c = Choices::default(Codec::Hevc);
                    (c.profile, c.level)
                },
                queues: [false; 2],
                ports: [false; 2],
                held: [Vec::new(), Vec::new()],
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

/// Where a file is with the end of its pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drain {
    No,
    /// Asked before the firmware's ports ran: sent once they do.
    Wanted,
    /// The firmware gives the stream it still owes.
    Running,
    /// The last of the stream came: the session waits to be told to go on.
    Done,
}

/// The place of a queue, and of the firmware's port behind it, in [`State`]'s pairs.
const fn at(side: Side) -> usize {
    match side {
        Side::Output => 0,
        Side::Capture => 1,
    }
}

struct State {
    session: Option<Arc<Session>>,
    /// What the stream is to be; its width and height are the part of the pictures that is
    /// coded.
    choices: Choices,
    /// The pictures' size as the program gave it with their format.
    asked: (u32, u32),
    /// Profile and level, for each codec.
    h264: (u32, u32),
    hevc: (u32, u32),
    /// The program has started the queue: the pictures', the stream's.
    queues: [bool; 2],
    /// The firmware's port runs: the pictures', the stream's.
    ports: [bool; 2],
    /// Buffers the program gave before the ports ran.
    held: [Vec<Given>; 2],
    drain: Drain,
    closed: bool,
    /// Leases the program dropped while the firmware might use their pages.
    yard: Vec<Lent>,
    colorspace: u32,
    color: [u8; 3],
}

/// The line length and the lines a picture of `w` by `h` is stored in.
fn stored_in(w: u32, h: u32) -> (u32, u32) {
    (w.next_multiple_of(LINE), h.next_multiple_of(32))
}

impl State {
    /// The size the pictures are stored in, and the bytes of one.
    fn stored(&self) -> (u32, u32, u32) {
        let (w, h) = stored_in(self.asked.0, self.asked.1);
        let bytes =
            u32::try_from(Picture::Nv12.bytes(self.asked.0, self.asked.1)).unwrap_or(u32::MAX);
        (w, h, bytes)
    }

    /// The choices with the profile and level of their codec.
    fn chosen(&self) -> Choices {
        let (profile, level) = match self.choices.codec {
            Codec::Hevc => self.hevc,
            Codec::H264 | Codec::Vp9 => self.h264,
        };
        Choices {
            profile,
            level,
            ..self.choices
        }
    }

    fn running(&self) -> bool {
        self.ports[0] && self.ports[1]
    }
}

/// An open file's encoder.
pub(crate) struct Ctx {
    me: Weak<Ctx>,
    dev: Arc<Device>,
    shared: Arc<Shared>,
    file: Arc<Handle>,
    turn: Mutex<()>,
    state: SpinLock<State>,
}

impl Ctx {
    fn video(&self) -> Result<&Video, Errno> {
        self.dev.video.as_ref().ok_or(Errno::ENXIO)
    }

    fn fail(&self, what: &str, e: &Trouble) -> Errno {
        self.dev
            .log(format_args!("video encoder: {what}: {}", e.text()));
        errno_of(e)
    }

    /// Starts the firmware's ports that do not run, once the program has started both
    /// queues, and gives the buffers that waited. With the turn.
    fn begin(&self, s: &Sleepable) -> Result<(), Errno> {
        let v = self.video()?;
        let (session, choices, asked, ports) = {
            let state = self.state.lock();
            if !(state.queues[0] && state.queues[1]) || state.running() {
                return Ok(());
            }
            (
                state.session.clone(),
                state.chosen(),
                state.asked,
                state.ports,
            )
        };
        let session = match session {
            Some(session) => session,
            None => {
                let _ = bus::manager().wait_timeout(
                    s,
                    &v.answered,
                    &mut || v.sessions.lock().len() < super::session::SESSIONS,
                    CLOSING_NS,
                );
                let session = v
                    .open_as(s, choices.codec, true)
                    .map_err(|e| self.fail("a session", &e))?;
                if let Some(me) = self.me.upgrade() {
                    session.watch(Some(me));
                }
                self.state.lock().session = Some(Arc::clone(&session));
                session
            }
        };
        if !ports[0] {
            session
                .start_input(v, s, &choices, asked, stored_in(asked.0, asked.1))
                .map_err(|e| self.fail("the pictures' port", &e))?;
            self.state.lock().ports[0] = true;
        }
        if !ports[1] {
            session
                .start_output(v, s, &choices)
                .map_err(|e| self.fail("the stream's port", &e))?;
            self.state.lock().ports[1] = true;
        }
        let (pictures, streams, drain) = {
            let mut state = self.state.lock();
            let [pictures, streams] = core::mem::take(&mut state.held);
            (pictures, streams, state.drain == Drain::Wanted)
        };
        for b in pictures {
            session
                .queue_input(v, b.index, b.address, b.length, b.used, b.stamp_ns)
                .map_err(|e| self.fail("a picture", &e))?;
        }
        for b in streams {
            session
                .queue_output(v, b.index, b.address, b.length)
                .map_err(|e| self.fail("a stream buffer", &e))?;
        }
        if drain {
            session
                .begin_input_drain(v)
                .map_err(|e| self.fail("the drain", &e))?;
            self.state.lock().drain = Drain::Running;
        }
        Ok(())
    }

    /// An empty buffer of `side` back to the program at once, with `flags`.
    fn back(&self, side: Side, index: u32, flags: u32) {
        self.file.done(
            side,
            &Done {
                index,
                used: 0,
                stamp_ns: 0,
                flags,
            },
        );
    }
}

impl Closing for Ctx {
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
                "video encoder: a session did not close: {}",
                e.text()
            ));
            // The firmware may still write to them.
            core::mem::forget(yard);
        }
    }
}

impl Holder for Ctx {
    fn let_go(&self, side: Side, lent: Lent) -> Option<Lent> {
        let mut state = self.state.lock();
        if state.session.is_some() && state.ports[at(side)] {
            state.yard.push(lent);
            None
        } else {
            Some(lent)
        }
    }
}

impl Watcher for Ctx {
    fn came(&self, session: &Session) {
        // A drain's answer is waited for by nobody: the last buffer says as much.
        let _ = session.take_input_drained();
        // Pictures the firmware has read.
        while let Some(index) = session.take_stream_back() {
            self.back(Side::Output, index, 0);
        }
        // Stream buffers it has filled.
        while let Some(p) = session.take_picture() {
            let mut flags = 0;
            if p.kind & KEY != 0 {
                flags |= abi_v::V4L2_BUF_FLAG_KEYFRAME;
            }
            if p.last {
                flags |= abi_v::V4L2_BUF_FLAG_LAST;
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
                    used: p.bytes,
                    stamp_ns: p.stamp,
                    flags,
                },
            );
            if ended {
                self.file.notice(Notice::EndOfStream);
            }
        }
    }
}

impl Context for Ctx {
    fn formats(&self, side: Side, index: u32) -> Option<FormatName> {
        match side {
            Side::Output => (index == 0).then_some(FormatName {
                fourcc: abi_v::V4L2_PIX_FMT_NV12,
                flags: 0,
                description: "Y/UV 4:2:0",
            }),
            Side::Capture => STREAMS.get(index as usize).map(|f| FormatName {
                fourcc: f.0,
                flags: abi_v::V4L2_FMT_FLAG_COMPRESSED
                    | abi_v::V4L2_FMT_FLAG_ENC_CAP_FRAME_INTERVAL,
                description: f.2,
            }),
        }
    }

    fn sizes(&self, fourcc: u32) -> Option<Sizes> {
        (fourcc == abi_v::V4L2_PIX_FMT_NV12 || STREAMS.iter().any(|f| f.0 == fourcc)).then_some(
            Sizes {
                width: (LEAST, MOST, 1),
                height: (LEAST, MOST, 1),
            },
        )
    }

    fn format(&self, side: Side) -> Format {
        let state = self.state.lock();
        match side {
            Side::Output => {
                let (width, height, size) = state.stored();
                Format {
                    width,
                    height,
                    fourcc: abi_v::V4L2_PIX_FMT_NV12,
                    size,
                    line: width,
                    colorspace: state.colorspace,
                    color: state.color,
                }
            }
            Side::Capture => {
                let c = &state.choices;
                let (width, height) = c.coded();
                Format {
                    width,
                    height,
                    fourcc: STREAMS
                        .iter()
                        .find(|f| f.1 == c.codec)
                        .map_or(abi_v::V4L2_PIX_FMT_H264, |f| f.0),
                    size: u32::try_from(encode::stream(c.width, c.height)).unwrap_or(u32::MAX),
                    line: 0,
                    colorspace: state.colorspace,
                    color: state.color,
                }
            }
        }
    }

    fn try_format(&self, side: Side, f: &mut Format) {
        match side {
            Side::Output => {
                let (w, h) = (f.width.clamp(LEAST, MOST), f.height.clamp(LEAST, MOST));
                let (width, height) = stored_in(w, h);
                *f = Format {
                    width,
                    height,
                    fourcc: abi_v::V4L2_PIX_FMT_NV12,
                    size: u32::try_from(Picture::Nv12.bytes(w, h)).unwrap_or(u32::MAX),
                    line: width,
                    ..*f
                };
            }
            // The stream is of the pictures' size: only its codec is the program's to say.
            Side::Capture => {
                let codec = STREAMS
                    .iter()
                    .find(|s| s.0 == f.fourcc)
                    .map_or(Codec::H264, |s| s.1);
                let (w, h) = {
                    let state = self.state.lock();
                    (state.choices.width, state.choices.height)
                };
                let (width, height) = sizes::coded(codec, w, h);
                *f = Format {
                    width,
                    height,
                    fourcc: STREAMS
                        .iter()
                        .find(|s| s.1 == codec)
                        .map_or(abi_v::V4L2_PIX_FMT_H264, |s| s.0),
                    size: u32::try_from(encode::stream(w, h)).unwrap_or(u32::MAX),
                    line: 0,
                    ..*f
                };
            }
        }
    }

    fn set_format(&self, side: Side, f: &mut Format) -> Result<(), Errno> {
        let asked = (f.width.clamp(LEAST, MOST), f.height.clamp(LEAST, MOST));
        let fourcc = f.fourcc;
        {
            let mut state = self.state.lock();
            if state.queues[at(side)] || state.session.is_some() {
                return Err(Errno::EBUSY);
            }
            match side {
                Side::Output => {
                    state.asked = asked;
                    // The whole of it is coded until the program says otherwise.
                    (state.choices.width, state.choices.height) = asked;
                    state.colorspace = f.colorspace;
                    state.color = f.color;
                }
                Side::Capture => {
                    state.choices.codec = STREAMS
                        .iter()
                        .find(|s| s.0 == fourcc)
                        .map_or(Codec::H264, |s| s.1);
                }
            }
        }
        self.try_format(side, f);
        Ok(())
    }

    fn visible(&self) -> Rect {
        let state = self.state.lock();
        Rect {
            left: 0,
            top: 0,
            width: state.choices.width,
            height: state.choices.height,
        }
    }

    fn min_buffers(&self, _: Side) -> u32 {
        BUFFERS
    }

    fn lend(
        &self,
        side: Side,
        _length: u32,
        ranges: &[(u64, u64)],
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Box<dyn Lease>, Errno> {
        let me = self.me.upgrade().ok_or(Errno::ENXIO)?;
        Ok(Box::new(Lend::new(me, &self.shared, side, ranges, pages)?))
    }

    fn start(&self, s: &Sleepable, side: Side) -> Result<(), Errno> {
        let _turn = self.turn.lock(s);
        self.state.lock().queues[at(side)] = true;
        let began = self.begin(s);
        if began.is_err() {
            self.state.lock().queues[at(side)] = false;
        }
        began
    }

    fn stop(&self, s: &Sleepable, side: Side) {
        let Ok(v) = self.video() else {
            return;
        };
        let _turn = self.turn.lock(s);
        let (session, runs) = {
            let mut state = self.state.lock();
            state.queues[at(side)] = false;
            state.held[at(side)].clear();
            if side == Side::Output {
                state.drain = Drain::No;
            }
            (
                state.session.clone(),
                core::mem::take(&mut state.ports[at(side)]),
            )
        };
        let port = match side {
            Side::Output => Port::Pictures,
            Side::Capture => Port::Stream,
        };
        if let (Some(session), true) = (session, runs)
            && let Err(e) = session.stop(v, s, port)
        {
            let _ = self.fail("the stop of a port", &e);
        }
    }

    fn give(&self, _: &Sleepable, side: Side, b: &Given) -> Result<(), Errno> {
        let v = self.video()?;
        let session = {
            let mut state = self.state.lock();
            if side == Side::Capture && state.drain == Drain::Done {
                // After the last of the stream there is nothing to put in it (03 §6.4).
                drop(state);
                self.back(side, b.index, abi_v::V4L2_BUF_FLAG_LAST);
                return Ok(());
            }
            if side == Side::Output && b.used == 0 {
                // A picture with nothing in it is none (03 §6.1).
                return Err(Errno::EINVAL);
            }
            if !state.running() {
                state.held[at(side)].push(*b);
                return Ok(());
            }
            state.session.clone().ok_or(Errno::EINVAL)?
        };
        match side {
            Side::Output => session
                .queue_input(v, b.index, b.address, b.length, b.used, b.stamp_ns)
                .map_err(|e| self.fail("a picture", &e)),
            Side::Capture => session
                .queue_output(v, b.index, b.address, b.length)
                .map_err(|e| self.fail("a stream buffer", &e)),
        }
    }

    fn command(&self, s: &Sleepable, c: Command) -> Result<(), Errno> {
        let v = self.video()?;
        let _turn = self.turn.lock(s);
        let (session, drain, running) = {
            let state = self.state.lock();
            if !state.queues[0] {
                return Err(Errno::EBUSY);
            }
            (state.session.clone(), state.drain, state.running())
        };
        match (c, drain) {
            (Command::Stop, Drain::No) if running => {
                let session = session.ok_or(Errno::EBUSY)?;
                session
                    .begin_input_drain(v)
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
                let session = session.ok_or(Errno::EBUSY)?;
                session
                    .resume(v)
                    .map_err(|e| self.fail("the resumption", &e))?;
                self.state.lock().drain = Drain::No;
                Ok(())
            }
            (Command::Start, _) => Ok(()),
        }
    }

    fn controls(&self) -> &'static [Control] {
        &CONTROLS
    }

    fn control(&self, id: u32) -> Option<i32> {
        let state = self.state.lock();
        let c = &state.choices;
        let value = match id {
            abi_v::V4L2_CID_MPEG_VIDEO_B_FRAMES | abi_v::V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME => 0,
            abi_v::V4L2_CID_MPEG_VIDEO_GOP_SIZE => c.gop,
            abi_v::V4L2_CID_MPEG_VIDEO_BITRATE_MODE => c.control as u32,
            abi_v::V4L2_CID_MPEG_VIDEO_BITRATE => c.bitrate,
            abi_v::V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE
            | abi_v::V4L2_CID_MPEG_VIDEO_HEADER_MODE
            | abi_v::V4L2_CID_MPEG_VIDEO_PREPEND_SPSPPS_TO_IDR => 1,
            abi_v::V4L2_CID_MPEG_VIDEO_H264_MIN_QP | abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MIN_QP => {
                c.qp.0
            }
            abi_v::V4L2_CID_MPEG_VIDEO_H264_MAX_QP | abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MAX_QP => {
                c.qp.1
            }
            abi_v::V4L2_CID_MPEG_VIDEO_H264_ENTROPY_MODE => u32::from(c.cabac),
            abi_v::V4L2_CID_MPEG_VIDEO_H264_LEVEL => state.h264.1,
            abi_v::V4L2_CID_MPEG_VIDEO_H264_PROFILE => state.h264.0,
            abi_v::V4L2_CID_MPEG_VIDEO_HEVC_PROFILE => state.hevc.0,
            abi_v::V4L2_CID_MPEG_VIDEO_HEVC_LEVEL => state.hevc.1,
            _ => return None,
        };
        i32::try_from(value).ok()
    }

    fn set_control(&self, _: &Sleepable, id: u32, value: i32) -> Result<(), Errno> {
        let v = self.video()?;
        let value = u32::try_from(value).map_err(|_| Errno::ERANGE)?;
        let mut state = self.state.lock();
        let live = match id {
            abi_v::V4L2_CID_MPEG_VIDEO_BITRATE => Some(encode::TOTAL_BITRATE),
            abi_v::V4L2_CID_MPEG_VIDEO_GOP_SIZE => Some(encode::MAX_GOP_FRAMES),
            abi_v::V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME => Some(encode::REQUEST_SYNC_FRAME),
            _ => None,
        };
        // The others hold for a whole stream (03 §4.2).
        if live.is_none() && state.queues[0] {
            return Err(Errno::EBUSY);
        }
        match id {
            abi_v::V4L2_CID_MPEG_VIDEO_GOP_SIZE => state.choices.gop = value,
            abi_v::V4L2_CID_MPEG_VIDEO_BITRATE_MODE => {
                state.choices.control = if value == 1 {
                    RateControl::Constant
                } else {
                    RateControl::Variable
                };
            }
            abi_v::V4L2_CID_MPEG_VIDEO_BITRATE => state.choices.bitrate = value,
            abi_v::V4L2_CID_MPEG_VIDEO_H264_MIN_QP | abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MIN_QP => {
                state.choices.qp.0 = value;
            }
            abi_v::V4L2_CID_MPEG_VIDEO_H264_MAX_QP | abi_v::V4L2_CID_MPEG_VIDEO_HEVC_MAX_QP => {
                state.choices.qp.1 = value;
            }
            abi_v::V4L2_CID_MPEG_VIDEO_H264_ENTROPY_MODE => state.choices.cabac = value == 1,
            abi_v::V4L2_CID_MPEG_VIDEO_H264_LEVEL => state.h264.1 = value,
            abi_v::V4L2_CID_MPEG_VIDEO_H264_PROFILE => {
                // Baseline, constrained baseline, main, high, constrained high (02 §3.4).
                if !matches!(value, 0 | 1 | 2 | 4 | 17) {
                    return Err(Errno::EINVAL);
                }
                state.h264.0 = value;
            }
            abi_v::V4L2_CID_MPEG_VIDEO_HEVC_PROFILE => state.hevc.0 = value,
            abi_v::V4L2_CID_MPEG_VIDEO_HEVC_LEVEL => state.hevc.1 = value,
            // The rest have one value, or do something.
            _ => {}
        }
        let (Some(property), true, Some(session)) = (live, state.ports[0], state.session.clone())
        else {
            return Ok(());
        };
        drop(state);
        let sent = if property == encode::REQUEST_SYNC_FRAME {
            session.key_frame(v)
        } else {
            session.live(v, property, value)
        };
        sent.map_err(|e| self.fail("a setting", &e))
    }

    fn interval(&self, _: Side) -> Option<(u32, u32)> {
        Some((1, self.state.lock().choices.rate))
    }

    fn set_interval(&self, _: Side, time: (u32, u32)) -> Result<(u32, u32), Errno> {
        // A time of nothing is a thirtieth of a second (03 §6.3).
        let (n, d) = (
            if time.0 == 0 { 1 } else { time.0 },
            if time.1 == 0 { 30 } else { time.1 },
        );
        let rate = d / n;
        let mut state = self.state.lock();
        if rate == 0 {
            return Err(Errno::EINVAL);
        }
        if rate > encode::MOST_RATE {
            state.choices.rate = 30;
            return Err(Errno::EINVAL);
        }
        state.choices.rate = rate;
        Ok((1, rate))
    }

    fn crop(&self) -> Option<(Rect, Rect)> {
        let state = self.state.lock();
        let (width, height, _) = state.stored();
        let whole = |width, height| Rect {
            left: 0,
            top: 0,
            width,
            height,
        };
        Some((
            whole(width, height),
            whole(state.choices.width, state.choices.height),
        ))
    }

    fn set_crop(&self, r: Rect) -> Result<Rect, Errno> {
        let mut state = self.state.lock();
        if state.queues[0] || state.session.is_some() {
            return Err(Errno::EBUSY);
        }
        // From the corner, and within what the program said the pictures are (03 §6.2).
        if r.width < LEAST
            || r.height < LEAST
            || r.width > state.asked.0
            || r.height > state.asked.1
        {
            return Err(Errno::EINVAL);
        }
        (state.choices.width, state.choices.height) = (r.width, r.height);
        Ok(Rect {
            left: 0,
            top: 0,
            ..r
        })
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
