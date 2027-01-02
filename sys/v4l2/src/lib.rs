// SPDX-License-Identifier: BSD-2-Clause
//! Video for Linux 2 memory-to-memory devices: `/dev/videoN` for a device that takes buffers
//! of one kind from a program and gives back buffers of another, as a video decoder takes a
//! stream and gives pictures. The core has the files, the two queues of buffers with their
//! memory, the events and what `poll` reports; a driver ([`Device`], [`Context`]) has the
//! formats and the work.
//!
//! The interface is the one programs built for FreeBSD already speak (`abi::v4l2`; FFmpeg's
//! `*_v4l2m2m` codecs, GStreamer, mpv). FreeBSD's kernel has no counterpart: there the same
//! programs reach such devices through a user-level daemon.
//!
//! A queue's names are V4L2's, which are the program's view turned round: the **output**
//! queue is what the program puts out, so the device's input; the **capture** queue is what
//! the program captures, the device's result. Both are multi-planar with one plane.
//!
//! Buffers are pages of an anonymous object, which the program maps and the driver lends to
//! its device ([`Context::lend`]). A buffer given to the device ([`Context::give`]) comes
//! back by [`Handle::done`], from the driver's own thread.
//!
//! Locks: a file's requests take its mutex, but a wait for a buffer does not hold it; the
//! state [`Handle::done`] changes is under a spin lock, and no driver call is made with it.
//!
//! Behavior reference: the Linux media interface documentation (the memory-to-memory
//! stateful decoder interface); `abi::v4l2` for the layouts.

#![no_std]
#![deny(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::v4l2 as v;
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use sync::{Once, SpinLock};
use vfs::CharDevice;
use vm::object::{Object, PageOps};

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;

/// The caller's memory, for the requests that carry addresses (a buffer's planes, several
/// controls).
pub trait UserMemory: Sync {
    /// Copies `dst.len()` bytes from the user address `src`.
    ///
    /// # Errors
    /// `EFAULT`.
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno>;
    /// Copies `src` to the user address `dst`.
    ///
    /// # Errors
    /// `EFAULT`.
    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno>;
}

/// What the kernel gives the core.
#[allow(
    missing_debug_implementations,
    reason = "it holds trait objects and a fn"
)]
pub struct Env {
    pub user: &'static dyn UserMemory,
    /// Where buffer pages come from.
    pub pages: &'static dyn PageOps,
    /// Nanoseconds of uptime, on the clock programs read as `CLOCK_MONOTONIC`.
    pub now_ns: fn() -> u64,
    /// A new descriptor in the calling process for `pages` pages of an object from
    /// `first_page`, which other devices and programs take as a buffer (`VIDIOC_EXPBUF`);
    /// close on exec and open for writing as the flags say.
    pub export: Export,
    /// The buffer the calling process's descriptor names.
    pub import: fn(&Sleepable, i32) -> Result<Imported, Errno>,
}

/// [`Env::export`].
pub type Export = fn(&Sleepable, &Arc<Object>, u64, u64, bool, bool) -> Result<i32, Errno>;

/// Another device's buffer, named by a descriptor.
#[allow(missing_debug_implementations, reason = "it holds a trait object")]
pub struct Imported {
    /// Its pages in order, as physical address and length.
    pub ranges: Vec<(u64, u64)>,
    pub bytes: u64,
    /// Keeps the pages.
    pub keep: Arc<dyn Any + Send + Sync>,
    /// The same for two descriptors of one buffer, and for no two buffers that both live.
    pub identity: usize,
}

static ENV: Once<Env> = Once::new();
static REQUESTS: LockClass = LockClass::new("v4l2 file", 245);

/// Installs the environment, before any device registers.
pub fn init(env: Env) {
    let _ = ENV.set(env);
}

/// The units in use, and the devices by unit.
static UNITS: SpinLock<Vec<(u32, Arc<Unit>)>> = SpinLock::new(Vec::new());

/// The mode, owner and group of a node: as the graphics nodes.
const MODE: u16 = 0o660;
const GID_VIDEO: u32 = 44;
/// How many buffers a queue may have (`VIDEO_MAX_FRAME`).
pub const MAX_BUFFERS: u32 = v::VIDEO_MAX_FRAME;
/// How many events a file keeps for a program that does not take them.
const EVENTS: usize = 16;
/// The interface's version, as `KERNEL_VERSION(6, 12, 0)`: programs compare it with the
/// versions features came in.
const VERSION: u32 = 6 << 16 | 12 << 8;
/// A buffer's offset for `mmap`: its index in steps of eight pages, the capture queue's
/// from 1 GiB. The pages of a buffer's object are at this offset.
const fn offset(side: Side, index: u32) -> u32 {
    (match side {
        Side::Output => 0,
        Side::Capture => 1 << 30,
    }) + (index << 15)
}

/// One of the two queues, by V4L2's name for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// What the program puts out: the device's input.
    Output,
    /// What the program captures: the device's result.
    Capture,
}

impl Side {
    const fn of(buf_type: u32) -> Option<Self> {
        match buf_type {
            v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE => Some(Self::Output),
            v::V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE => Some(Self::Capture),
            _ => None,
        }
    }

    const fn buf_type(self) -> u32 {
        match self {
            Self::Output => v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE,
            Self::Capture => v::V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE,
        }
    }

    const fn at(self) -> usize {
        self as usize
    }
}

/// A queue's format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    /// The bytes of a buffer, and of a line of it (0 for a compressed format).
    pub size: u32,
    pub line: u32,
    /// The colour description, passed through as the program gave it: the colour space,
    /// and the encoding, quantization and transfer function in one word's bytes.
    pub colorspace: u32,
    pub color: [u8; 3],
}

/// One of the formats a queue takes.
#[derive(Clone, Copy, Debug)]
pub struct FormatName {
    pub fourcc: u32,
    /// `V4L2_FMT_FLAG_*`.
    pub flags: u32,
    pub description: &'static str,
}

/// The picture sizes of a format: least, most and step, for the width and the height.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub width: (u32, u32, u32),
    pub height: (u32, u32, u32),
}

/// A rectangle of a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// A buffer given to the device.
#[derive(Clone, Copy, Debug)]
pub struct Given {
    pub index: u32,
    /// Where the device sees it ([`Lease::address`]), and its whole length.
    pub address: u64,
    pub length: u32,
    /// The bytes the program filled (output queue).
    pub used: u32,
    /// The program's time stamp, in nanoseconds: a signed number's bits.
    pub stamp_ns: u64,
}

/// A buffer the device is done with.
#[derive(Clone, Copy, Debug)]
pub struct Done {
    pub index: u32,
    pub used: u32,
    /// The stamp of what the device made (capture queue).
    pub stamp_ns: u64,
    /// `V4L2_BUF_FLAG_KEYFRAME`, `PFRAME`, `BFRAME`, `ERROR`, `LAST`.
    pub flags: u32,
}

/// What a control's value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Integer,
    Boolean,
    /// One of a list, by its number.
    Menu,
    /// No value: setting it does something.
    Button,
}

/// A control of a device's own.
#[derive(Clone, Copy, Debug)]
pub struct Control {
    pub id: u32,
    pub name: &'static str,
    pub kind: ControlKind,
    pub least: i32,
    pub most: i32,
    pub default: i32,
}

/// What a program tells a decoder or encoder between buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// No more comes for now: what the device still holds is to come out, the last marked.
    Stop,
    /// Go on after that.
    Start,
}

/// What a device tells a program besides buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The capture queue's format changed with the stream: the program sets it up again.
    SourceChange,
    EndOfStream,
}

/// What a device is called.
#[derive(Clone, Copy, Debug)]
pub struct Names {
    pub driver: &'static str,
    pub card: &'static str,
    pub bus: &'static str,
}

/// A buffer's pages as the device reaches them. Dropping it takes them from the device.
pub trait Lease: Send + Sync {
    /// The device's address of the first byte.
    fn address(&self) -> u64;
    /// The buffer goes to the device, which is to see the first `bytes` as the program
    /// wrote them (output queue), or to write as many itself (capture queue).
    fn for_device(&self, bytes: u64);
    /// The device wrote the first `bytes`: the program is to see them.
    fn for_program(&self, bytes: u64);
}

/// A memory-to-memory device.
pub trait Device: Send + Sync {
    fn names(&self) -> Names;
    /// A program opened the device: its own context, which reports through `file`.
    ///
    /// # Errors
    /// What the open reports: `EBUSY` for too many, `ENXIO` for a device not ready.
    fn open(&self, s: &Sleepable, file: Arc<Handle>) -> Result<Arc<dyn Context>, Errno>;
}

/// One open file's use of a device.
pub trait Context: Send + Sync {
    /// The `index`th format of a queue.
    fn formats(&self, side: Side, index: u32) -> Option<FormatName>;
    /// The picture sizes of a format, if it is one of the device's.
    fn sizes(&self, fourcc: u32) -> Option<Sizes>;
    /// A queue's format now.
    fn format(&self, side: Side) -> Format;
    /// Makes `f` what the device would set for it.
    fn try_format(&self, side: Side, f: &mut Format);
    /// Sets a queue's format from `f`, adjusted as by [`Context::try_format`].
    ///
    /// # Errors
    /// `EBUSY` while it cannot change.
    fn set_format(&self, side: Side, f: &mut Format) -> Result<(), Errno>;
    /// The part of a captured picture that is to be shown.
    fn visible(&self) -> Rect;
    /// The fewest buffers a queue works with.
    fn min_buffers(&self, side: Side) -> u32;
    /// Lets the device reach a buffer's pages, the physical `ranges` in order, for as long
    /// as the lease lives; `pages` keeps them.
    ///
    /// # Errors
    /// `ENOMEM`.
    fn lend(
        &self,
        side: Side,
        length: u32,
        ranges: &[(u64, u64)],
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Box<dyn Lease>, Errno>;
    /// A queue starts: buffers follow by [`Context::give`].
    ///
    /// # Errors
    /// What `VIDIOC_STREAMON` reports.
    fn start(&self, s: &Sleepable, side: Side) -> Result<(), Errno>;
    /// A queue stops: on return the device holds none of its buffers, and reports none.
    fn stop(&self, s: &Sleepable, side: Side);
    /// A buffer for the device, of a queue that has started.
    ///
    /// # Errors
    /// What `VIDIOC_QBUF` reports.
    fn give(&self, s: &Sleepable, side: Side, b: &Given) -> Result<(), Errno>;
    /// # Errors
    /// `EBUSY` when it does not fit what the device is doing.
    fn command(&self, s: &Sleepable, c: Command) -> Result<(), Errno>;
    /// The controls of the device's own, in the order of their numbers.
    fn controls(&self) -> &'static [Control] {
        &[]
    }
    /// The value of one of them.
    fn control(&self, _id: u32) -> Option<i32> {
        None
    }
    /// Sets one of them, to a value within its limits.
    ///
    /// # Errors
    /// `EBUSY` while it cannot change.
    fn set_control(&self, _s: &Sleepable, _id: u32, _value: i32) -> Result<(), Errno> {
        Err(Errno::EINVAL)
    }
    /// The time of a frame on a queue, as a fraction of a second, where the device has one
    /// (an encoder).
    fn interval(&self, _side: Side) -> Option<(u32, u32)> {
        None
    }
    /// Sets it, and returns what it is then.
    ///
    /// # Errors
    /// `ENOTTY` for a device without one; `EINVAL` for one it cannot do.
    fn set_interval(&self, _side: Side, _time: (u32, u32)) -> Result<(u32, u32), Errno> {
        Err(Errno::ENOTTY)
    }
    /// For a device that takes pictures (an encoder): the size they are stored in and the
    /// part of it that is the picture.
    fn crop(&self) -> Option<(Rect, Rect)> {
        None
    }
    /// Sets that part, and returns what it is then.
    ///
    /// # Errors
    /// `EINVAL` for one the device cannot do.
    fn set_crop(&self, _r: Rect) -> Result<Rect, Errno> {
        Err(Errno::EINVAL)
    }
    /// The file is closed, or the device gone. Called once, from where nothing may sleep:
    /// the driver ends the context's work in its own time, and reports nothing more.
    fn closed(&self);
}

/// Where a buffer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The program's.
    Program,
    /// Asked to be queued before the queue started.
    Waiting,
    /// The device's.
    Device,
    /// Done, and not yet taken.
    Done,
}

struct Buffer {
    /// Its pages, unless they are another device's.
    object: Option<Arc<Object>>,
    first_page: u64,
    length: u32,
    /// Shared so that its cache work is done outside the state's lock. A buffer of a queue
    /// of descriptors has one from when the first descriptor is queued.
    lease: Option<Arc<dyn Lease>>,
    /// Of the other device's buffer it is now ([`Imported::identity`]), and the descriptor
    /// the program named it by.
    identity: usize,
    fd: i32,
    place: Place,
    used: u32,
    flags: u32,
    stamp_ns: u64,
    sequence: u32,
}

/// A buffer's index in its queue. A type of its own, so that the queues' code is the core's
/// alone and no module's (docs/drivers/modules.md §5.3).
#[derive(Clone, Copy)]
struct Slot(u32);

#[derive(Default)]
struct Queue {
    buffers: Vec<Buffer>,
    /// `V4L2_MEMORY_DMABUF`: the buffers are other devices', named at each `VIDIOC_QBUF`.
    descriptors: bool,
    /// The bytes of the format the buffers were made for: the least a capture buffer of
    /// another device's must have. The format may move on (a stream's settings change)
    /// while buffers made for the one before are still being filled.
    made_for: u32,
    streaming: bool,
    /// Indexes, in the order they were queued or done.
    waiting: VecDeque<Slot>,
    done: VecDeque<Slot>,
    /// The buffer marked last was taken: nothing more comes until the queue starts again.
    ended: bool,
    sequence: u32,
}

struct Event {
    kind: u32,
    sequence: u32,
    stamp_ns: u64,
}

#[derive(Default)]
struct State {
    queues: [Queue; 2],
    events: VecDeque<Event>,
    subscribed: Vec<u32>,
    event_sequence: u32,
}

/// An open file, as its driver reports to it.
pub struct Handle {
    state: SpinLock<State>,
    wait: WaitQueue,
    notify: vfs::event::Notify,
    gone: AtomicBool,
}

impl core::fmt::Debug for Handle {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Handle")
    }
}

impl Handle {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: SpinLock::new(State::default()),
            wait: WaitQueue::new(),
            notify: vfs::event::Notify::new(),
            gone: AtomicBool::new(false),
        })
    }

    fn wake(&self) {
        self.wait.wake_all();
        self.notify.notify(0);
    }

    /// The device is done with a buffer it was given. From a thread, not an interrupt
    /// handler. One the device does not hold is ignored.
    pub fn done(&self, side: Side, d: &Done) {
        {
            let mut state = self.state.lock();
            let q = &mut state.queues[side.at()];
            let sequence = q.sequence;
            let Some(b) = q.buffers.get_mut(d.index as usize) else {
                return;
            };
            if b.place != Place::Device {
                return;
            }
            b.place = Place::Done;
            b.used = d.used.min(b.length);
            b.flags = d.flags;
            // What the program put out keeps the stamp it came with.
            if side == Side::Capture {
                b.stamp_ns = d.stamp_ns;
            }
            b.sequence = sequence;
            q.sequence = sequence.wrapping_add(1);
            q.done.push_back(Slot(d.index));
        }
        self.wake();
    }

    /// Tells the program something besides buffers, if it asked to be told.
    pub fn notice(&self, n: Notice) {
        let kind = match n {
            Notice::SourceChange => v::V4L2_EVENT_SOURCE_CHANGE,
            Notice::EndOfStream => v::V4L2_EVENT_EOS,
        };
        {
            let mut state = self.state.lock();
            if !state.subscribed.contains(&kind) {
                return;
            }
            // One of a kind says as much as two.
            if state.events.iter().any(|e| e.kind == kind) {
                return;
            }
            if state.events.len() >= EVENTS {
                state.events.pop_front();
            }
            let sequence = state.event_sequence;
            state.event_sequence = sequence.wrapping_add(1);
            let stamp_ns = ENV.get().map_or(0, |e| (e.now_ns)());
            state.events.push_back(Event {
                kind,
                sequence,
                stamp_ns,
            });
        }
        self.wake();
    }
}

/// A registered device: `/dev/video<unit>`.
pub struct Unit {
    unit: u32,
    device: Arc<dyn Device>,
    files: SpinLock<Vec<alloc::sync::Weak<Open>>>,
    gone: AtomicBool,
}

impl core::fmt::Debug for Unit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Unit(video{})", self.unit)
    }
}

/// Registers `device` as the lowest free `/dev/video<N>`.
///
/// # Errors
/// `ENXIO` if the core has no environment, no devfs, or the name is taken.
pub fn register(device: Arc<dyn Device>) -> Result<Arc<Unit>, Errno> {
    if ENV.get().is_none() {
        return Err(Errno::ENXIO);
    }
    let unit = {
        let mut units = UNITS.lock();
        let n = (0..)
            .find(|n| !units.iter().any(|u| u.0 == *n))
            .ok_or(Errno::ENXIO)?;
        let unit = Unit::new(n, device);
        units.push((n, Arc::clone(&unit)));
        unit
    };
    let node = Arc::new(Node(Arc::clone(&unit)));
    let path = format!("video{}", unit.unit);
    if vfs::devices::make_dev(path.as_bytes(), MODE, 0, GID_VIDEO, node).is_none() {
        UNITS.lock().retain(|u| u.0 != unit.unit);
        return Err(Errno::ENXIO);
    }
    Ok(unit)
}

impl Unit {
    fn new(unit: u32, device: Arc<dyn Device>) -> Arc<Self> {
        Arc::new(Self {
            unit,
            device,
            files: SpinLock::new(Vec::new()),
            gone: AtomicBool::new(false),
        })
    }

    /// The node's name under `/dev`.
    #[must_use]
    pub fn name(&self) -> String {
        format!("video{}", self.unit)
    }

    /// Takes the device away: its node goes, its open files answer `ENXIO`, and every
    /// context is closed and every lease dropped before this returns, so that nothing of
    /// the driver is called or held afterwards.
    pub fn unregister(&self, s: &Sleepable) {
        self.gone.store(true, Ordering::Release);
        let files: Vec<Arc<Open>> = self
            .files
            .lock()
            .iter()
            .filter_map(alloc::sync::Weak::upgrade)
            .collect();
        for f in files {
            f.end(Some(s));
        }
        vfs::devices::destroy_dev(s, self.name().as_bytes());
        UNITS.lock().retain(|u| u.0 != self.unit);
    }
}

/// The node: each open of it gets a file of its own.
struct Node(Arc<Unit>);

impl CharDevice for Node {
    fn instance(&self, s: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        if self.0.gone.load(Ordering::Acquire) {
            return Err(Errno::ENXIO);
        }
        let handle = Handle::new();
        let context = self.0.device.open(s, Arc::clone(&handle))?;
        let open = Arc::new(Open {
            unit: Arc::clone(&self.0),
            handle,
            context: SpinLock::new(Some(context)),
            requests: Mutex::new(&REQUESTS, ()),
        });
        let mut files = self.0.files.lock();
        files.retain(|f| f.strong_count() != 0);
        files.push(Arc::downgrade(&open));
        Ok(Some(open))
    }
}

/// An open file.
struct Open {
    unit: Arc<Unit>,
    handle: Arc<Handle>,
    /// The driver's context, until the file closes or the device goes.
    context: SpinLock<Option<Arc<dyn Context>>>,
    requests: Mutex<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.end(None);
    }
}

impl Open {
    fn context(&self) -> Result<Arc<dyn Context>, Errno> {
        self.context.lock().clone().ok_or(Errno::ENXIO)
    }

    /// Ends the file's use of the device: with a thread to wait in, the queues are stopped
    /// first; the buffers' leases go, and the driver is told.
    fn end(&self, s: Option<&Sleepable>) {
        let Some(context) = self.context.lock().take() else {
            return;
        };
        self.handle.gone.store(true, Ordering::Release);
        if let Some(s) = s {
            let _turn = self.requests.lock(s);
            for side in [Side::Output, Side::Capture] {
                let streaming = self.handle.state.lock().queues[side.at()].streaming;
                if streaming {
                    context.stop(s, side);
                }
            }
        }
        context.closed();
        let old: Vec<Buffer> = {
            let mut state = self.handle.state.lock();
            let mut old = Vec::new();
            for q in &mut state.queues {
                old.append(&mut q.buffers);
                *q = Queue::default();
            }
            old
        };
        drop(old);
        self.handle.wake();
    }

    fn env() -> Result<&'static Env, Errno> {
        ENV.get().ok_or(Errno::ENXIO)
    }

    fn querycap(&self, arg: &mut [u8]) {
        let names = self.unit.device.names();
        v::put_text(arg, v::capability::DRIVER, 16, names.driver);
        v::put_text(arg, v::capability::CARD, 32, names.card);
        v::put_text(arg, v::capability::BUS_INFO, 32, names.bus);
        let caps = v::V4L2_CAP_VIDEO_M2M_MPLANE | v::V4L2_CAP_STREAMING;
        v::put32(arg, v::capability::VERSION, VERSION);
        v::put32(
            arg,
            v::capability::CAPABILITIES,
            caps | v::V4L2_CAP_DEVICE_CAPS,
        );
        v::put32(arg, v::capability::DEVICE_CAPS, caps);
    }

    fn enum_fmt(c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        let side = Side::of(v::get32(arg, v::fmtdesc::TYPE)).ok_or(Errno::EINVAL)?;
        let name = c
            .formats(side, v::get32(arg, v::fmtdesc::INDEX))
            .ok_or(Errno::EINVAL)?;
        v::put32(arg, v::fmtdesc::FLAGS, name.flags);
        v::put_text(arg, v::fmtdesc::DESCRIPTION, 32, name.description);
        v::put32(arg, v::fmtdesc::PIXELFORMAT, name.fourcc);
        Ok(())
    }

    fn read_format(arg: &[u8]) -> Format {
        let byte = |at: usize| arg.get(at).copied().unwrap_or(0);
        Format {
            width: v::get32(arg, v::format::WIDTH),
            height: v::get32(arg, v::format::HEIGHT),
            fourcc: v::get32(arg, v::format::PIXELFORMAT),
            size: v::get32(arg, v::format::SIZEIMAGE),
            line: v::get32(arg, v::format::BYTESPERLINE),
            colorspace: v::get32(arg, v::format::COLORSPACE),
            color: [
                byte(v::format::YCBCR_ENC),
                byte(v::format::QUANTIZATION),
                byte(v::format::XFER_FUNC),
            ],
        }
    }

    fn write_format(arg: &mut [u8], side: Side, f: &Format) {
        arg[4..].fill(0);
        v::put32(arg, v::format::TYPE, side.buf_type());
        v::put32(arg, v::format::WIDTH, f.width);
        v::put32(arg, v::format::HEIGHT, f.height);
        v::put32(arg, v::format::PIXELFORMAT, f.fourcc);
        v::put32(arg, v::format::FIELD, v::V4L2_FIELD_NONE);
        v::put32(arg, v::format::COLORSPACE, f.colorspace);
        v::put32(arg, v::format::SIZEIMAGE, f.size);
        v::put32(arg, v::format::BYTESPERLINE, f.line);
        let mut byte = |at: usize, b: u8| {
            if let Some(to) = arg.get_mut(at) {
                *to = b;
            }
        };
        byte(v::format::NUM_PLANES, 1);
        byte(v::format::YCBCR_ENC, f.color[0]);
        byte(v::format::QUANTIZATION, f.color[1]);
        byte(v::format::XFER_FUNC, f.color[2]);
    }

    fn fmt(&self, c: &dyn Context, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        let side = Side::of(v::get32(arg, v::format::TYPE)).ok_or(Errno::EINVAL)?;
        let f = match req {
            v::VIDIOC_G_FMT => c.format(side),
            v::VIDIOC_TRY_FMT => {
                let mut f = Self::read_format(arg);
                c.try_format(side, &mut f);
                f
            }
            _ => {
                if !self.handle.state.lock().queues[side.at()]
                    .buffers
                    .is_empty()
                {
                    return Err(Errno::EBUSY);
                }
                let mut f = Self::read_format(arg);
                c.set_format(side, &mut f)?;
                f
            }
        };
        Self::write_format(arg, side, &f);
        Ok(())
    }

    /// Makes a queue's buffers, or frees them (`VIDIOC_REQBUFS`).
    fn reqbufs(&self, c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        let env = Self::env()?;
        let side = Side::of(v::get32(arg, v::requestbuffers::TYPE)).ok_or(Errno::EINVAL)?;
        let descriptors = match v::get32(arg, v::requestbuffers::MEMORY) {
            v::V4L2_MEMORY_MMAP => false,
            v::V4L2_MEMORY_DMABUF => true,
            _ => return Err(Errno::EINVAL),
        };
        let mut count = v::get32(arg, v::requestbuffers::COUNT);
        let old = {
            let mut state = self.handle.state.lock();
            let q = &mut state.queues[side.at()];
            if q.streaming {
                return Err(Errno::EBUSY);
            }
            q.waiting.clear();
            q.done.clear();
            core::mem::take(&mut q.buffers)
        };
        drop(old);
        let mut made = Vec::new();
        let made_for = c.format(side).size;
        if count != 0 {
            count = count.clamp(c.min_buffers(side).max(1), MAX_BUFFERS);
            let length = c.format(side).size;
            if length == 0 {
                return Err(Errno::EINVAL);
            }
            let pages = u64::from(length).div_ceil(addr::PAGE_SIZE);
            for index in 0..count {
                if descriptors {
                    made.push(Buffer {
                        object: None,
                        first_page: u64::MAX,
                        length: 0,
                        lease: None,
                        identity: 0,
                        fd: -1,
                        place: Place::Program,
                        used: 0,
                        flags: 0,
                        stamp_ns: 0,
                        sequence: 0,
                    });
                    continue;
                }
                let first_page = u64::from(offset(side, index)) / addr::PAGE_SIZE;
                let object = Object::anonymous(env.pages);
                object.set_shared();
                object.populate_runs(first_page, pages, 9, first_page);
                let mut ranges: Vec<(u64, u64)> = Vec::new();
                for i in 0..pages {
                    let pfn = object
                        .page_for_write(first_page + i)
                        .map_err(|_| Errno::ENOMEM)?;
                    let at = pfn.0 * addr::PAGE_SIZE;
                    match ranges.last_mut() {
                        Some(last) if last.0 + last.1 == at => last.1 += addr::PAGE_SIZE,
                        _ => ranges.push((at, addr::PAGE_SIZE)),
                    }
                }
                let keep: Arc<dyn Any + Send + Sync> = Arc::new(Arc::clone(&object));
                let lease: Arc<dyn Lease> = Arc::from(c.lend(side, length, &ranges, keep)?);
                made.push(Buffer {
                    object: Some(object),
                    first_page,
                    length,
                    lease: Some(lease),
                    identity: 0,
                    fd: -1,
                    place: Place::Program,
                    used: 0,
                    flags: 0,
                    stamp_ns: 0,
                    sequence: 0,
                });
            }
        }
        {
            let mut state = self.handle.state.lock();
            let q = &mut state.queues[side.at()];
            q.buffers = made;
            q.descriptors = descriptors;
            q.made_for = made_for;
        }
        v::put32(arg, v::requestbuffers::COUNT, count);
        v::put32(
            arg,
            v::requestbuffers::CAPABILITIES,
            v::V4L2_BUF_CAP_SUPPORTS_MMAP | v::V4L2_BUF_CAP_SUPPORTS_DMABUF,
        );
        Ok(())
    }

    /// Writes a buffer's state into the request's argument and its one plane.
    fn describe(&self, arg: &mut [u8], side: Side, index: u32) -> Result<(), Errno> {
        let env = Self::env()?;
        let planes = v::get64(arg, v::buffer::PLANES);
        if v::get32(arg, v::buffer::LENGTH) == 0 || planes == 0 {
            return Err(Errno::EINVAL);
        }
        let (length, used, flags, stamp_ns, sequence, place, fd) = {
            let state = self.handle.state.lock();
            let q = &state.queues[side.at()];
            let b = q.buffers.get(index as usize).ok_or(Errno::EINVAL)?;
            (
                b.length,
                b.used,
                b.flags,
                b.stamp_ns,
                b.sequence,
                b.place,
                q.descriptors.then_some(b.fd),
            )
        };
        let mut plane = [0u8; v::plane::SIZE];
        v::put32(&mut plane, v::plane::BYTESUSED, used);
        v::put32(&mut plane, v::plane::LENGTH, length);
        v::put32(
            &mut plane,
            v::plane::MEM_OFFSET,
            fd.map_or(offset(side, index), i32::cast_unsigned),
        );
        env.user.copy_out(planes, &plane)?;
        let place_flags = match place {
            Place::Program => 0,
            Place::Waiting | Place::Device => v::V4L2_BUF_FLAG_QUEUED,
            Place::Done => v::V4L2_BUF_FLAG_DONE,
        };
        v::put32(arg, v::buffer::INDEX, index);
        v::put32(arg, v::buffer::TYPE, side.buf_type());
        v::put32(arg, v::buffer::BYTESUSED, 0);
        v::put32(
            arg,
            v::buffer::FLAGS,
            flags | place_flags | v::V4L2_BUF_FLAG_TIMESTAMP_COPY,
        );
        v::put32(arg, v::buffer::FIELD, v::V4L2_FIELD_NONE);
        // A stamp may be below zero, as a stream's first are when its pictures come out of
        // their order: the seconds carry the sign.
        let signed = stamp_ns.cast_signed();
        v::put64(
            arg,
            v::buffer::TIMESTAMP_SEC,
            signed.div_euclid(1_000_000_000).cast_unsigned(),
        );
        v::put64(
            arg,
            v::buffer::TIMESTAMP_USEC,
            (signed.rem_euclid(1_000_000_000) / 1000).cast_unsigned(),
        );
        v::put32(arg, v::buffer::SEQUENCE, sequence);
        v::put32(
            arg,
            v::buffer::MEMORY,
            if fd.is_some() {
                v::V4L2_MEMORY_DMABUF
            } else {
                v::V4L2_MEMORY_MMAP
            },
        );
        v::put32(arg, v::buffer::LENGTH, 1);
        Ok(())
    }

    fn qbuf(&self, s: &Sleepable, c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        let env = Self::env()?;
        let side = Side::of(v::get32(arg, v::buffer::TYPE)).ok_or(Errno::EINVAL)?;
        let index = v::get32(arg, v::buffer::INDEX);
        let descriptors = match v::get32(arg, v::buffer::MEMORY) {
            v::V4L2_MEMORY_MMAP => false,
            v::V4L2_MEMORY_DMABUF => true,
            _ => return Err(Errno::EINVAL),
        };
        let planes = v::get64(arg, v::buffer::PLANES);
        if v::get32(arg, v::buffer::LENGTH) == 0 || planes == 0 {
            return Err(Errno::EINVAL);
        }
        let mut plane = [0u8; v::plane::SIZE];
        env.user.copy_in(&mut plane, planes)?;
        {
            let state = self.handle.state.lock();
            let q = &state.queues[side.at()];
            let b = q.buffers.get(index as usize).ok_or(Errno::EINVAL)?;
            if q.descriptors != descriptors || b.place != Place::Program {
                return Err(Errno::EINVAL);
            }
        }
        if descriptors {
            self.take_descriptor(s, c, side, index, &plane)?;
        }
        let stamp_ns = v::get64(arg, v::buffer::TIMESTAMP_SEC)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(v::get64(arg, v::buffer::TIMESTAMP_USEC).wrapping_mul(1000));
        let given = {
            let mut state = self.handle.state.lock();
            let q = &mut state.queues[side.at()];
            let streaming = q.streaming;
            let b = q.buffers.get_mut(index as usize).ok_or(Errno::EINVAL)?;
            if b.place != Place::Program {
                return Err(Errno::EINVAL);
            }
            let used = match side {
                Side::Output => v::get32(&plane, v::plane::BYTESUSED),
                Side::Capture => 0,
            };
            if used > b.length {
                return Err(Errno::EINVAL);
            }
            b.used = used;
            b.flags = 0;
            b.stamp_ns = stamp_ns;
            let lease = b.lease.clone().ok_or(Errno::EINVAL)?;
            let given = Given {
                index,
                address: lease.address(),
                length: b.length,
                used,
                stamp_ns,
            };
            if streaming {
                b.place = Place::Device;
                Some((given, lease))
            } else {
                b.place = Place::Waiting;
                q.waiting.push_back(Slot(index));
                None
            }
        };
        if let Some((given, lease)) = given {
            lease.for_device(u64::from(match side {
                Side::Output => given.used,
                Side::Capture => given.length,
            }));
            if let Err(e) = c.give(s, side, &given) {
                let mut state = self.handle.state.lock();
                if let Some(b) = state.queues[side.at()].buffers.get_mut(index as usize) {
                    b.place = Place::Program;
                }
                return Err(e);
            }
        }
        self.describe(arg, side, index)
    }

    /// Makes buffer `index` of a queue of descriptors the buffer that the descriptor in
    /// `plane` names. A buffer queued again under another descriptor of the same memory
    /// keeps its lease.
    fn take_descriptor(
        &self,
        s: &Sleepable,
        c: &dyn Context,
        side: Side,
        index: u32,
        plane: &[u8],
    ) -> Result<(), Errno> {
        let env = Self::env()?;
        let fd = v::get32(plane, v::plane::MEM_OFFSET).cast_signed();
        if v::get32(plane, v::plane::DATA_OFFSET) != 0 {
            return Err(Errno::EINVAL);
        }
        let imported = (env.import)(s, fd)?;
        let least = match side {
            Side::Output => v::get32(plane, v::plane::BYTESUSED),
            Side::Capture => self.handle.state.lock().queues[side.at()].made_for,
        };
        let length = u32::try_from(imported.bytes).unwrap_or(u32::MAX);
        if length == 0 || length < least || imported.identity == 0 {
            return Err(Errno::EINVAL);
        }
        let same = {
            let mut state = self.handle.state.lock();
            let b = state.queues[side.at()]
                .buffers
                .get_mut(index as usize)
                .ok_or(Errno::EINVAL)?;
            b.fd = fd;
            b.lease.is_some() && b.identity == imported.identity
        };
        if same {
            return Ok(());
        }
        let lease: Arc<dyn Lease> =
            Arc::from(c.lend(side, length, &imported.ranges, imported.keep)?);
        let old = {
            let mut state = self.handle.state.lock();
            let b = state.queues[side.at()]
                .buffers
                .get_mut(index as usize)
                .ok_or(Errno::EINVAL)?;
            b.identity = imported.identity;
            b.length = length;
            b.lease.replace(lease)
        };
        drop(old);
        Ok(())
    }

    /// A descriptor for a buffer's memory (`VIDIOC_EXPBUF`).
    fn expbuf(&self, s: &Sleepable, arg: &mut [u8]) -> Result<(), Errno> {
        let env = Self::env()?;
        let side = Side::of(v::get32(arg, v::exportbuffer::TYPE)).ok_or(Errno::EINVAL)?;
        let index = v::get32(arg, v::exportbuffer::INDEX);
        let flags = v::get32(arg, v::exportbuffer::FLAGS);
        if v::get32(arg, v::exportbuffer::PLANE) != 0
            || flags & !(abi::fcntl::O_CLOEXEC | abi::fcntl::O_ACCMODE) != 0
        {
            return Err(Errno::EINVAL);
        }
        let (object, first_page, length) = {
            let state = self.handle.state.lock();
            let b = state.queues[side.at()]
                .buffers
                .get(index as usize)
                .ok_or(Errno::EINVAL)?;
            (
                b.object.clone().ok_or(Errno::EINVAL)?,
                b.first_page,
                b.length,
            )
        };
        let fd = (env.export)(
            s,
            &object,
            first_page,
            u64::from(length).div_ceil(addr::PAGE_SIZE),
            flags & abi::fcntl::O_CLOEXEC != 0,
            flags & abi::fcntl::O_ACCMODE != abi::fcntl::O_RDONLY,
        )?;
        v::put32(arg, v::exportbuffer::FD, fd.cast_unsigned());
        Ok(())
    }

    fn dqbuf(&self, s: &Sleepable, arg: &mut [u8], nonblock: bool) -> Result<(), Errno> {
        let side = Side::of(v::get32(arg, v::buffer::TYPE)).ok_or(Errno::EINVAL)?;
        loop {
            // What there is to take, or why there is nothing.
            let taken = {
                let mut state = self.handle.state.lock();
                let q = &mut state.queues[side.at()];
                match q.done.pop_front() {
                    Some(Slot(index)) => {
                        let b = &mut q.buffers[index as usize];
                        b.place = Place::Program;
                        let filled = b
                            .lease
                            .clone()
                            .filter(|_| side == Side::Capture && b.used != 0)
                            .map(|l| (l, b.used));
                        let last = b.flags & v::V4L2_BUF_FLAG_LAST != 0;
                        q.ended |= last;
                        Ok((index, filled))
                    }
                    None if self.handle.gone.load(Ordering::Acquire) => Err(Errno::ENXIO),
                    None if q.ended => Err(Errno::EPIPE),
                    None if !q.streaming => Err(Errno::EINVAL),
                    None if nonblock => Err(Errno::EAGAIN),
                    None => Err(Errno::EINTR),
                }
            };
            match taken {
                Ok((index, filled)) => {
                    if let Some((lease, used)) = filled {
                        lease.for_program(u64::from(used));
                    }
                    return self.describe(arg, side, index);
                }
                Err(Errno::EINTR) => {
                    let handle = &self.handle;
                    handle
                        .wait
                        .wait_until_interruptible(s, || {
                            let state = handle.state.lock();
                            let q = &state.queues[side.at()];
                            !q.done.is_empty()
                                || q.ended
                                || !q.streaming
                                || handle.gone.load(Ordering::Acquire)
                        })
                        .map_err(|_| Errno::EINTR)?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn stream(&self, s: &Sleepable, c: &dyn Context, arg: &[u8], on: bool) -> Result<(), Errno> {
        let side = Side::of(v::get32(arg, 0)).ok_or(Errno::EINVAL)?;
        let was = self.handle.state.lock().queues[side.at()].streaming;
        if on {
            if was {
                return Ok(());
            }
            c.start(s, side)?;
            // What was queued before goes to the device, in its order.
            loop {
                let given = {
                    let mut state = self.handle.state.lock();
                    let q = &mut state.queues[side.at()];
                    q.streaming = true;
                    q.ended = false;
                    let Some(Slot(index)) = q.waiting.pop_front() else {
                        break;
                    };
                    let b = &mut q.buffers[index as usize];
                    // A buffer that waits has its lease.
                    let Some(lease) = b.lease.clone() else {
                        b.place = Place::Program;
                        continue;
                    };
                    b.place = Place::Device;
                    let given = Given {
                        index,
                        address: lease.address(),
                        length: b.length,
                        used: b.used,
                        stamp_ns: b.stamp_ns,
                    };
                    (given, lease)
                };
                given.1.for_device(u64::from(match side {
                    Side::Output => given.0.used,
                    Side::Capture => given.0.length,
                }));
                c.give(s, side, &given.0)?;
            }
        } else {
            if was {
                c.stop(s, side);
            }
            let mut state = self.handle.state.lock();
            let q = &mut state.queues[side.at()];
            q.streaming = false;
            q.ended = false;
            q.waiting.clear();
            q.done.clear();
            q.sequence = 0;
            for b in &mut q.buffers {
                b.place = Place::Program;
            }
            drop(state);
            self.handle.wake();
        }
        Ok(())
    }

    fn subscribe(&self, arg: &[u8], on: bool) -> Result<(), Errno> {
        let kind = v::get32(arg, v::event_subscription::TYPE);
        if !matches!(
            kind,
            v::V4L2_EVENT_EOS | v::V4L2_EVENT_SOURCE_CHANGE | v::V4L2_EVENT_CTRL
        ) {
            return Err(Errno::EINVAL);
        }
        let mut state = self.handle.state.lock();
        state.subscribed.retain(|k| *k != kind);
        if on {
            state.subscribed.push(kind);
        } else {
            state.events.retain(|e| e.kind != kind);
        }
        Ok(())
    }

    fn dqevent(&self, s: &Sleepable, arg: &mut [u8], nonblock: bool) -> Result<(), Errno> {
        loop {
            let taken = {
                let mut state = self.handle.state.lock();
                let pending = state.events.len();
                state
                    .events
                    .pop_front()
                    .map(|e| (e, pending.saturating_sub(1)))
            };
            if let Some((e, pending)) = taken {
                arg.fill(0);
                v::put32(arg, v::event::TYPE, e.kind);
                if e.kind == v::V4L2_EVENT_SOURCE_CHANGE {
                    v::put32(arg, v::event::CHANGES, v::V4L2_EVENT_SRC_CH_RESOLUTION);
                }
                v::put32(arg, v::event::PENDING, u32::try_from(pending).unwrap_or(0));
                v::put32(arg, v::event::SEQUENCE, e.sequence);
                v::put64(arg, v::event::TIMESTAMP_SEC, e.stamp_ns / 1_000_000_000);
                v::put64(arg, v::event::TIMESTAMP_NSEC, e.stamp_ns % 1_000_000_000);
                return Ok(());
            }
            if self.handle.gone.load(Ordering::Acquire) {
                return Err(Errno::ENXIO);
            }
            if nonblock {
                return Err(Errno::ENOENT);
            }
            let handle = &self.handle;
            handle
                .wait
                .wait_until_interruptible(s, || {
                    !handle.state.lock().events.is_empty() || handle.gone.load(Ordering::Acquire)
                })
                .map_err(|_| Errno::EINTR)?;
        }
    }

    /// The one kind of control there is: how few buffers a queue works with.
    fn control(c: &dyn Context, id: u32) -> Result<u32, Errno> {
        match id {
            v::V4L2_CID_MIN_BUFFERS_FOR_CAPTURE => Ok(c.min_buffers(Side::Capture)),
            v::V4L2_CID_MIN_BUFFERS_FOR_OUTPUT => Ok(c.min_buffers(Side::Output)),
            _ => c.control(id).map(i32::cast_unsigned).ok_or(Errno::EINVAL),
        }
    }

    /// Sets a control of the device's own, or with `try_only` says whether it could be.
    fn set_control(
        s: &Sleepable,
        c: &dyn Context,
        id: u32,
        value: i32,
        try_only: bool,
    ) -> Result<(), Errno> {
        let control = c
            .controls()
            .iter()
            .find(|k| k.id == id)
            .ok_or(Errno::EINVAL)?;
        if control.kind != ControlKind::Button && !(control.least..=control.most).contains(&value) {
            return Err(Errno::ERANGE);
        }
        if try_only {
            return Ok(());
        }
        c.set_control(s, id, value)
    }

    /// `VIDIOC_S_EXT_CTRLS` and `VIDIOC_TRY_EXT_CTRLS`.
    fn set_ext_ctrls(
        s: &Sleepable,
        c: &dyn Context,
        arg: &mut [u8],
        try_only: bool,
    ) -> Result<(), Errno> {
        let env = Self::env()?;
        let count = v::get32(arg, v::ext_controls::COUNT);
        let at = v::get64(arg, v::ext_controls::CONTROLS);
        if count > 64 {
            return Err(Errno::EINVAL);
        }
        for i in 0..count {
            let mut one = [0u8; v::ext_control::SIZE];
            env.user
                .copy_in(&mut one, at + u64::from(i) * v::ext_control::SIZE as u64)?;
            Self::set_control(
                s,
                c,
                v::get32(&one, v::ext_control::ID),
                v::get32(&one, v::ext_control::VALUE).cast_signed(),
                try_only,
            )?;
        }
        Ok(())
    }

    /// `VIDIOC_G_PARM` and `VIDIOC_S_PARM`: the time of a frame.
    fn parm(c: &dyn Context, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        let side = match v::get32(arg, v::streamparm::TYPE) {
            v::V4L2_BUF_TYPE_VIDEO_OUTPUT | v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE => Side::Output,
            v::V4L2_BUF_TYPE_VIDEO_CAPTURE | v::V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE => Side::Capture,
            _ => return Err(Errno::EINVAL),
        };
        let time = if req == v::VIDIOC_S_PARM {
            c.set_interval(
                side,
                (
                    v::get32(arg, v::streamparm::NUMERATOR),
                    v::get32(arg, v::streamparm::DENOMINATOR),
                ),
            )?
        } else {
            c.interval(side).ok_or(Errno::ENOTTY)?
        };
        arg[4..].fill(0);
        v::put32(arg, v::streamparm::CAPABILITY, v::V4L2_CAP_TIMEPERFRAME);
        v::put32(arg, v::streamparm::NUMERATOR, time.0);
        v::put32(arg, v::streamparm::DENOMINATOR, time.1);
        Ok(())
    }

    /// The rectangle of the pictures an encoder takes (`VIDIOC_G_SELECTION` and
    /// `VIDIOC_S_SELECTION` on the output queue).
    fn crop(c: &dyn Context, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        let (stored, crop) = c.crop().ok_or(Errno::EINVAL)?;
        let target = v::get32(arg, v::selection::TARGET);
        let r = if req == v::VIDIOC_S_SELECTION {
            if target != v::V4L2_SEL_TGT_CROP {
                return Err(Errno::EINVAL);
            }
            c.set_crop(Rect {
                left: v::get32(arg, v::selection::LEFT),
                top: v::get32(arg, v::selection::TOP),
                width: v::get32(arg, v::selection::WIDTH),
                height: v::get32(arg, v::selection::HEIGHT),
            })?
        } else {
            match target {
                v::V4L2_SEL_TGT_CROP => crop,
                v::V4L2_SEL_TGT_CROP_DEFAULT | v::V4L2_SEL_TGT_CROP_BOUNDS => stored,
                _ => return Err(Errno::EINVAL),
            }
        };
        v::put32(arg, v::selection::LEFT, r.left);
        v::put32(arg, v::selection::TOP, r.top);
        v::put32(arg, v::selection::WIDTH, r.width);
        v::put32(arg, v::selection::HEIGHT, r.height);
        Ok(())
    }

    fn ext_ctrls(c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        let env = Self::env()?;
        let count = v::get32(arg, v::ext_controls::COUNT);
        let at = v::get64(arg, v::ext_controls::CONTROLS);
        if count > 64 {
            return Err(Errno::EINVAL);
        }
        for i in 0..count {
            let one_at = at + u64::from(i) * v::ext_control::SIZE as u64;
            let mut one = [0u8; v::ext_control::SIZE];
            env.user.copy_in(&mut one, one_at)?;
            match Self::control(c, v::get32(&one, v::ext_control::ID)) {
                Ok(value) => v::put32(&mut one, v::ext_control::VALUE, value),
                Err(e) => {
                    // The argument is not copied back with an error: the index is lost, as
                    // FreeBSD's ioctl has it.
                    return Err(e);
                }
            }
            env.user.copy_out(one_at, &one)?;
        }
        Ok(())
    }

    fn queryctrl(c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        const BUFFERS: [Control; 2] = [
            Control {
                id: v::V4L2_CID_MIN_BUFFERS_FOR_CAPTURE,
                name: "Min Number of Capture Buffers",
                kind: ControlKind::Integer,
                least: 1,
                most: MAX_BUFFERS.cast_signed(),
                default: 1,
            },
            Control {
                id: v::V4L2_CID_MIN_BUFFERS_FOR_OUTPUT,
                name: "Min Number of Output Buffers",
                kind: ControlKind::Integer,
                least: 1,
                most: MAX_BUFFERS.cast_signed(),
                default: 1,
            },
        ];
        let asked = v::get32(arg, v::queryctrl::ID);
        let next = v::V4L2_CTRL_FLAG_NEXT_CTRL | v::V4L2_CTRL_FLAG_NEXT_COMPOUND;
        let id = asked & !next;
        // The two of every device come before a codec's own by their numbers.
        let mut all = BUFFERS.iter().chain(c.controls());
        let found = if asked & next != 0 {
            all.find(|c| c.id > id)
        } else {
            all.find(|c| c.id == id)
        };
        let k = found.ok_or(Errno::EINVAL)?;
        let own = k.id >= v::V4L2_CID_CODEC_BASE;
        arg.fill(0);
        v::put32(arg, v::queryctrl::ID, k.id);
        v::put32(
            arg,
            v::queryctrl::TYPE,
            match k.kind {
                ControlKind::Integer => v::V4L2_CTRL_TYPE_INTEGER,
                ControlKind::Boolean => v::V4L2_CTRL_TYPE_BOOLEAN,
                ControlKind::Menu => v::V4L2_CTRL_TYPE_MENU,
                ControlKind::Button => v::V4L2_CTRL_TYPE_BUTTON,
            },
        );
        v::put_text(arg, v::queryctrl::NAME, 32, k.name);
        v::put32(arg, v::queryctrl::MINIMUM, k.least.cast_unsigned());
        v::put32(arg, v::queryctrl::MAXIMUM, k.most.cast_unsigned());
        v::put32(arg, v::queryctrl::STEP, 1);
        v::put32(arg, v::queryctrl::DEFAULT, k.default.cast_unsigned());
        v::put32(
            arg,
            v::queryctrl::FLAGS,
            if own {
                0
            } else {
                v::V4L2_CTRL_FLAG_READ_ONLY | v::V4L2_CTRL_FLAG_VOLATILE
            },
        );
        Ok(())
    }

    fn selection(c: &dyn Context, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        // Both requests name the capture queue by its single-planar type as well.
        let kind = v::get32(arg, 0);
        if req != v::VIDIOC_G_CROP
            && (kind == v::V4L2_BUF_TYPE_VIDEO_OUTPUT
                || kind == v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE)
        {
            return Self::crop(c, req, arg);
        }
        if req == v::VIDIOC_S_SELECTION {
            return Err(Errno::EINVAL);
        }
        if kind != v::V4L2_BUF_TYPE_VIDEO_CAPTURE && kind != v::V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE {
            return Err(Errno::EINVAL);
        }
        let r = c.visible();
        if req == v::VIDIOC_G_CROP {
            v::put32(arg, v::crop::LEFT, r.left);
            v::put32(arg, v::crop::TOP, r.top);
            v::put32(arg, v::crop::WIDTH, r.width);
            v::put32(arg, v::crop::HEIGHT, r.height);
            return Ok(());
        }
        if !matches!(
            v::get32(arg, v::selection::TARGET),
            v::V4L2_SEL_TGT_CROP
                | v::V4L2_SEL_TGT_CROP_DEFAULT
                | v::V4L2_SEL_TGT_CROP_BOUNDS
                | v::V4L2_SEL_TGT_COMPOSE
                | v::V4L2_SEL_TGT_COMPOSE_DEFAULT
                | v::V4L2_SEL_TGT_COMPOSE_BOUNDS
                | v::V4L2_SEL_TGT_COMPOSE_PADDED
        ) {
            return Err(Errno::EINVAL);
        }
        v::put32(arg, v::selection::LEFT, r.left);
        v::put32(arg, v::selection::TOP, r.top);
        v::put32(arg, v::selection::WIDTH, r.width);
        v::put32(arg, v::selection::HEIGHT, r.height);
        Ok(())
    }

    fn framesizes(c: &dyn Context, arg: &mut [u8]) -> Result<(), Errno> {
        if v::get32(arg, v::frmsizeenum::INDEX) != 0 {
            return Err(Errno::EINVAL);
        }
        let sizes = c
            .sizes(v::get32(arg, v::frmsizeenum::PIXEL_FORMAT))
            .ok_or(Errno::EINVAL)?;
        v::put32(arg, v::frmsizeenum::TYPE, v::V4L2_FRMSIZE_TYPE_STEPWISE);
        v::put32(arg, v::frmsizeenum::MIN_WIDTH, sizes.width.0);
        v::put32(arg, v::frmsizeenum::MAX_WIDTH, sizes.width.1);
        v::put32(arg, v::frmsizeenum::STEP_WIDTH, sizes.width.2);
        v::put32(arg, v::frmsizeenum::MIN_HEIGHT, sizes.height.0);
        v::put32(arg, v::frmsizeenum::MAX_HEIGHT, sizes.height.1);
        v::put32(arg, v::frmsizeenum::STEP_HEIGHT, sizes.height.2);
        Ok(())
    }

    fn decoder_cmd(
        &self,
        s: &Sleepable,
        c: &dyn Context,
        req: u32,
        arg: &[u8],
    ) -> Result<(), Errno> {
        // The two commands have the same numbers for a decoder and an encoder, in the
        // same place.
        let command = match v::get32(arg, v::decoder_cmd::CMD) {
            v::V4L2_DEC_CMD_STOP => Command::Stop,
            v::V4L2_DEC_CMD_START => Command::Start,
            _ => return Err(Errno::EINVAL),
        };
        if req == v::VIDIOC_TRY_DECODER_CMD || req == v::VIDIOC_TRY_ENCODER_CMD {
            return Ok(());
        }
        c.command(s, command)?;
        if command == Command::Start {
            self.handle.state.lock().queues[Side::Capture.at()].ended = false;
        }
        Ok(())
    }
}

impl CharDevice for Open {
    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        fflag: u32,
    ) -> Result<usize, Errno> {
        if self.unit.gone.load(Ordering::Acquire) {
            return Err(Errno::ENXIO);
        }
        let nonblock = fflag & abi::fcntl::O_NONBLOCK != 0;
        // The two that wait do so without the file's turn, and with nothing of the driver's
        // that a device taken away meanwhile would leave behind.
        match req {
            v::VIDIOC_DQBUF => return self.dqbuf(s, arg, nonblock).map(|()| 0),
            v::VIDIOC_DQEVENT => return self.dqevent(s, arg, nonblock).map(|()| 0),
            _ => {}
        }
        let _turn = self.requests.lock(s);
        let context = self.context()?;
        let c = &*context;
        match req {
            v::VIDIOC_QUERYCAP => self.querycap(arg),
            v::VIDIOC_ENUM_FMT => Self::enum_fmt(c, arg)?,
            v::VIDIOC_G_FMT | v::VIDIOC_S_FMT | v::VIDIOC_TRY_FMT => self.fmt(c, req, arg)?,
            v::VIDIOC_REQBUFS => self.reqbufs(c, arg)?,
            v::VIDIOC_EXPBUF => self.expbuf(s, arg)?,
            v::VIDIOC_QUERYBUF => {
                let side = Side::of(v::get32(arg, v::buffer::TYPE)).ok_or(Errno::EINVAL)?;
                self.describe(arg, side, v::get32(arg, v::buffer::INDEX))?;
            }
            v::VIDIOC_QBUF => self.qbuf(s, c, arg)?,
            v::VIDIOC_STREAMON => self.stream(s, c, arg, true)?,
            v::VIDIOC_STREAMOFF => self.stream(s, c, arg, false)?,
            v::VIDIOC_SUBSCRIBE_EVENT => self.subscribe(arg, true)?,
            v::VIDIOC_UNSUBSCRIBE_EVENT => self.subscribe(arg, false)?,
            v::VIDIOC_G_CTRL => {
                let value = Self::control(c, v::get32(arg, v::control::ID))?;
                v::put32(arg, v::control::VALUE, value);
            }
            v::VIDIOC_G_EXT_CTRLS => Self::ext_ctrls(c, arg)?,
            v::VIDIOC_S_CTRL => Self::set_control(
                s,
                c,
                v::get32(arg, v::control::ID),
                v::get32(arg, v::control::VALUE).cast_signed(),
                false,
            )?,
            v::VIDIOC_S_EXT_CTRLS => Self::set_ext_ctrls(s, c, arg, false)?,
            v::VIDIOC_TRY_EXT_CTRLS => Self::set_ext_ctrls(s, c, arg, true)?,
            v::VIDIOC_QUERYCTRL => Self::queryctrl(c, arg)?,
            v::VIDIOC_G_PARM | v::VIDIOC_S_PARM => Self::parm(c, req, arg)?,
            v::VIDIOC_G_SELECTION | v::VIDIOC_S_SELECTION | v::VIDIOC_G_CROP => {
                Self::selection(c, req, arg)?;
            }
            v::VIDIOC_ENUM_FRAMESIZES => Self::framesizes(c, arg)?,
            v::VIDIOC_DECODER_CMD
            | v::VIDIOC_TRY_DECODER_CMD
            | v::VIDIOC_ENCODER_CMD
            | v::VIDIOC_TRY_ENCODER_CMD => {
                self.decoder_cmd(s, c, req, arg)?;
            }
            _ => return Err(Errno::ENOTTY),
        }
        Ok(0)
    }

    fn mmap_for(&self, page: u64, pages: u64, _write: bool) -> Result<Arc<Object>, Errno> {
        let state = self.handle.state.lock();
        for q in &state.queues {
            for b in &q.buffers {
                if b.first_page == page {
                    let has = u64::from(b.length).div_ceil(addr::PAGE_SIZE);
                    return match &b.object {
                        Some(object) if pages <= has => Ok(Arc::clone(object)),
                        _ => Err(Errno::EINVAL),
                    };
                }
            }
        }
        Err(Errno::EINVAL)
    }

    fn poll(&self, events: i16, w: Option<&Arc<dyn vfs::event::Wake>>) -> i16 {
        use abi::event::{POLLERR, POLLHUP, POLLIN, POLLOUT, POLLPRI, POLLRDNORM};
        if self.handle.gone.load(Ordering::Acquire) {
            return POLLHUP | POLLERR;
        }
        if let Some(w) = w {
            self.handle.notify.record(w);
        }
        let state = self.handle.state.lock();
        let [output, capture] = &state.queues;
        let mut now = 0;
        if !state.events.is_empty() {
            now |= POLLPRI;
        }
        if !output.streaming && !capture.streaming {
            return (now & events) | POLLERR;
        }
        if !capture.done.is_empty() || capture.ended {
            now |= POLLIN | POLLRDNORM;
        }
        if !output.done.is_empty() {
            now |= POLLOUT;
        }
        now & events
    }
}

/// What modules import from this crate that only it can name (docs/drivers/modules.md §5.3).
pub fn exports() {
    export::keep!(
        register,
        Unit::unregister,
        Unit::name,
        Handle::done,
        Handle::notice,
    );
}
