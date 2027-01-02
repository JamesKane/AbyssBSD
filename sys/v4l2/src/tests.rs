// SPDX-License-Identifier: BSD-2-Clause
//! The core on the host: a device that answers each buffer at once, heap pages, and a
//! user-memory arena.

#![allow(unsafe_code, reason = "Sleepable::assume on a host thread")]

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use std::collections::HashMap;
use std::sync::Mutex;

use abi::errno::Errno;
use abi::event::{POLLERR, POLLIN, POLLOUT, POLLPRI, POLLRDNORM};
use abi::v4l2 as v;
use sched::Sleepable;
use vfs::CharDevice;

use crate::{
    Command, Context, Device, Done, Env, Format, FormatName, Given, Handle, Lease, Names, Node,
    Notice, Rect, Side, Sizes, Unit, UserMemory,
};

fn s() -> Sleepable {
    // SAFETY: a host test thread may sleep.
    unsafe { Sleepable::assume() }
}

#[derive(Default)]
struct HeapPages {
    pages: Mutex<HashMap<u64, Box<[u8; 4096]>>>,
    next: core::sync::atomic::AtomicU64,
}

impl HeapPages {
    fn insert(&self, page: Box<[u8; 4096]>) -> vm::Pfn {
        let n = self
            .next
            .fetch_add(1, core::sync::atomic::Ordering::Relaxed)
            + 1;
        self.pages.lock().unwrap().insert(n, page);
        vm::Pfn(n)
    }
}

// SAFETY: no `page_ptr` of its own: the default lends no address.
unsafe impl vm::object::PageOps for HeapPages {
    fn unmap(&self, _s: &Sleepable, _cut: &[vm::object::Evicted]) {}
    fn alloc_zeroed(&self) -> Option<vm::Pfn> {
        Some(self.insert(Box::new([0; 4096])))
    }
    fn alloc_copy(&self, from: vm::Pfn) -> Option<vm::Pfn> {
        let c = Box::new(*self.pages.lock().unwrap()[&from.0]);
        Some(self.insert(c))
    }
    fn alloc_filled(&self, fill: &mut dyn FnMut(&mut [u8])) -> Option<vm::Pfn> {
        let mut p = Box::new([0; 4096]);
        fill(&mut p[..]);
        Some(self.insert(p))
    }
    fn free(&self, pfn: vm::Pfn) {
        assert!(
            self.pages.lock().unwrap().remove(&pfn.0).is_some(),
            "double free"
        );
    }
    fn access(&self, pfn: vm::Pfn, f: &mut dyn FnMut(vm::object::PageBytes<'_>)) {
        f(vm::object::PageBytes::over(
            &mut self
                .pages
                .lock()
                .unwrap()
                .get_mut(&pfn.0)
                .expect("freed page")[..],
        ));
    }
}

/// "User memory": addresses are offsets into one arena, from `BASE`.
struct Arena(Mutex<Vec<u8>>);
const BASE: u64 = 0x1000;
/// Where the tests keep a buffer's plane.
const PLANE: u64 = BASE + 0x100;

impl UserMemory for Arena {
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno> {
        let m = self.0.lock().unwrap();
        let at = usize::try_from(src.checked_sub(BASE).ok_or(Errno::EFAULT)?).unwrap();
        dst.copy_from_slice(m.get(at..at + dst.len()).ok_or(Errno::EFAULT)?);
        Ok(())
    }
    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno> {
        let mut m = self.0.lock().unwrap();
        let at = usize::try_from(dst.checked_sub(BASE).ok_or(Errno::EFAULT)?).unwrap();
        m.get_mut(at..at + src.len())
            .ok_or(Errno::EFAULT)?
            .copy_from_slice(src);
        Ok(())
    }
}

static ARENA: Arena = Arena(Mutex::new(Vec::new()));

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        ARENA.0.lock().unwrap().resize(1 << 12, 0);
        let pages: &'static HeapPages = Box::leak(Box::default());
        crate::init(Env {
            user: &ARENA,
            pages,
            now_ns: || 5_000_000_123,
            export: |_, _, _, pages, _, _| Ok(30 + i32::try_from(pages).unwrap()),
            import: another_devices,
        });
    });
}

/// The buffers of "another device" by descriptor: 5 and 6 name one of four pages, 7 another
/// of four, 8 one of a single page.
fn another_devices(_: &Sleepable, fd: i32) -> Result<crate::Imported, Errno> {
    let (at, pages, identity) = match fd {
        5 | 6 => (0x4000_0000, 4, 0x55),
        7 => (0x5000_0000, 4, 0x77),
        8 => (0x6000_0000, 1, 0x88),
        _ => return Err(Errno::EBADF),
    };
    Ok(crate::Imported {
        ranges: alloc::vec![(at, pages * 4096)],
        bytes: pages * 4096,
        keep: Arc::new(()),
        identity,
    })
}

/// What the fake device was asked, in order.
#[derive(Default)]
struct Asked {
    log: Vec<std::string::String>,
    leases: usize,
}

struct Fake {
    asked: Arc<Mutex<Asked>>,
}

struct FakeContext {
    asked: Arc<Mutex<Asked>>,
    formats: Mutex<[Format; 2]>,
    /// The one control of its own, the time of a frame, and the part of a picture it codes.
    bitrate: Mutex<i32>,
    time: Mutex<(u32, u32)>,
    coded: Mutex<Rect>,
}

const BITRATE: crate::Control = crate::Control {
    id: v::V4L2_CID_MPEG_VIDEO_BITRATE,
    name: "Video Bitrate",
    kind: crate::ControlKind::Integer,
    least: 1,
    most: 100,
    default: 10,
};

struct FakeLease(
    u64,
    Arc<Mutex<Asked>>,
    #[expect(dead_code, reason = "held")] Arc<dyn Any + Send + Sync>,
);

impl Lease for FakeLease {
    fn address(&self) -> u64 {
        self.0
    }
    fn for_device(&self, bytes: u64) {
        self.1
            .lock()
            .unwrap()
            .log
            .push(std::format!("for device {bytes}"));
    }
    fn for_program(&self, bytes: u64) {
        self.1
            .lock()
            .unwrap()
            .log
            .push(std::format!("for program {bytes}"));
    }
}

impl Drop for FakeLease {
    fn drop(&mut self) {
        self.1.lock().unwrap().leases -= 1;
    }
}

impl Device for Fake {
    fn names(&self) -> Names {
        Names {
            driver: "fake",
            card: "A Fake Decoder",
            bus: "platform:fake",
        }
    }
    fn open(&self, _: &Sleepable, _: Arc<Handle>) -> Result<Arc<dyn Context>, Errno> {
        let stream = Format {
            width: 320,
            height: 240,
            fourcc: v::V4L2_PIX_FMT_H264,
            size: 8192,
            ..Format::default()
        };
        let pictures = Format {
            fourcc: v::V4L2_PIX_FMT_NV12,
            size: 3 * 4096 + 1,
            line: 384,
            ..stream
        };
        Ok(Arc::new(FakeContext {
            asked: Arc::clone(&self.asked),
            formats: Mutex::new([stream, pictures]),
            bitrate: Mutex::new(BITRATE.default),
            time: Mutex::new((1, 30)),
            coded: Mutex::new(Rect {
                left: 0,
                top: 0,
                width: 320,
                height: 240,
            }),
        }))
    }
}

impl Context for FakeContext {
    fn formats(&self, side: Side, index: u32) -> Option<FormatName> {
        (index == 0).then_some(match side {
            Side::Output => FormatName {
                fourcc: v::V4L2_PIX_FMT_H264,
                flags: v::V4L2_FMT_FLAG_COMPRESSED,
                description: "H.264",
            },
            Side::Capture => FormatName {
                fourcc: v::V4L2_PIX_FMT_NV12,
                flags: 0,
                description: "Y/UV 4:2:0",
            },
        })
    }
    fn sizes(&self, fourcc: u32) -> Option<Sizes> {
        (fourcc == v::V4L2_PIX_FMT_H264).then_some(Sizes {
            width: (128, 8192, 1),
            height: (128, 8192, 1),
        })
    }
    fn format(&self, side: Side) -> Format {
        self.formats.lock().unwrap()[side as usize]
    }
    fn try_format(&self, side: Side, f: &mut Format) {
        let now = self.format(side);
        f.fourcc = now.fourcc;
        f.size = now.size;
        f.line = now.line;
        f.width = f.width.clamp(128, 8192);
        f.height = f.height.clamp(128, 8192);
    }
    fn set_format(&self, side: Side, f: &mut Format) -> Result<(), Errno> {
        self.try_format(side, f);
        self.formats.lock().unwrap()[side as usize] = *f;
        Ok(())
    }
    fn visible(&self) -> Rect {
        Rect {
            left: 0,
            top: 0,
            width: 320,
            height: 180,
        }
    }
    fn min_buffers(&self, side: Side) -> u32 {
        match side {
            Side::Output => 1,
            Side::Capture => 3,
        }
    }
    fn lend(
        &self,
        _: Side,
        _: u32,
        ranges: &[(u64, u64)],
        pages: Arc<dyn Any + Send + Sync>,
    ) -> Result<Box<dyn Lease>, Errno> {
        let mut asked = self.asked.lock().unwrap();
        asked.leases += 1;
        let bytes: u64 = ranges.iter().map(|r| r.1).sum();
        asked.log.push(std::format!("lend {bytes}"));
        Ok(Box::new(FakeLease(
            0x2580_0000 + ranges[0].0,
            Arc::clone(&self.asked),
            pages,
        )))
    }
    fn start(&self, _: &Sleepable, side: Side) -> Result<(), Errno> {
        self.asked
            .lock()
            .unwrap()
            .log
            .push(std::format!("start {side:?}"));
        Ok(())
    }
    fn stop(&self, _: &Sleepable, side: Side) {
        self.asked
            .lock()
            .unwrap()
            .log
            .push(std::format!("stop {side:?}"));
    }
    fn give(&self, _: &Sleepable, side: Side, b: &Given) -> Result<(), Errno> {
        self.asked.lock().unwrap().log.push(std::format!(
            "give {side:?} {} used {}",
            b.index,
            b.used
        ));
        Ok(())
    }
    fn command(&self, _: &Sleepable, c: Command) -> Result<(), Errno> {
        self.asked.lock().unwrap().log.push(std::format!("{c:?}"));
        Ok(())
    }
    fn closed(&self) {
        self.asked.lock().unwrap().log.push("closed".into());
    }
    fn controls(&self) -> &'static [crate::Control] {
        &[BITRATE]
    }
    fn control(&self, id: u32) -> Option<i32> {
        (id == BITRATE.id).then(|| *self.bitrate.lock().unwrap())
    }
    fn set_control(&self, _: &Sleepable, id: u32, value: i32) -> Result<(), Errno> {
        assert_eq!(id, BITRATE.id);
        *self.bitrate.lock().unwrap() = value;
        Ok(())
    }
    fn interval(&self, _: Side) -> Option<(u32, u32)> {
        Some(*self.time.lock().unwrap())
    }
    fn set_interval(&self, _: Side, time: (u32, u32)) -> Result<(u32, u32), Errno> {
        let whole = (1, time.1 / time.0.max(1));
        *self.time.lock().unwrap() = whole;
        Ok(whole)
    }
    fn crop(&self) -> Option<(Rect, Rect)> {
        let stored = Rect {
            left: 0,
            top: 0,
            width: 384,
            height: 256,
        };
        Some((stored, *self.coded.lock().unwrap()))
    }
    fn set_crop(&self, r: Rect) -> Result<Rect, Errno> {
        let r = Rect {
            left: 0,
            top: 0,
            ..r
        };
        *self.coded.lock().unwrap() = r;
        Ok(r)
    }
}

/// An open file of a fake device, what the device was asked, and the file as its driver
/// reports to it.
struct Rig {
    unit: Arc<Unit>,
    file: Arc<dyn CharDevice>,
    asked: Arc<Mutex<Asked>>,
}

impl Rig {
    fn new() -> Self {
        setup();
        let asked = Arc::new(Mutex::new(Asked::default()));
        let unit = Unit::new(
            9,
            Arc::new(Fake {
                asked: Arc::clone(&asked),
            }),
        );
        let file = Node(Arc::clone(&unit)).instance(&s()).unwrap().unwrap();
        Self { unit, file, asked }
    }

    fn handle(&self) -> Arc<Handle> {
        let files = self.unit.files.lock();
        Arc::clone(&files[0].upgrade().unwrap().handle)
    }

    fn ioctl(&self, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        assert_eq!(arg.len(), abi::ioctl::param_len(req) as usize);
        self.file
            .ioctl_file(&s(), req, arg, abi::fcntl::O_NONBLOCK)
            .map(|_| ())
    }

    fn log(&self) -> Vec<std::string::String> {
        core::mem::take(&mut self.asked.lock().unwrap().log)
    }

    fn reqbufs(&self, side: Side, count: u32) -> Result<u32, Errno> {
        let mut arg = [0u8; v::requestbuffers::SIZE];
        v::put32(&mut arg, v::requestbuffers::COUNT, count);
        v::put32(&mut arg, v::requestbuffers::TYPE, side.buf_type());
        v::put32(&mut arg, v::requestbuffers::MEMORY, v::V4L2_MEMORY_MMAP);
        self.ioctl(v::VIDIOC_REQBUFS, &mut arg)?;
        Ok(v::get32(&arg, v::requestbuffers::COUNT))
    }

    fn buffer(side: Side, index: u32) -> [u8; v::buffer::SIZE] {
        let mut arg = [0u8; v::buffer::SIZE];
        v::put32(&mut arg, v::buffer::INDEX, index);
        v::put32(&mut arg, v::buffer::TYPE, side.buf_type());
        v::put32(&mut arg, v::buffer::MEMORY, v::V4L2_MEMORY_MMAP);
        v::put64(&mut arg, v::buffer::PLANES, PLANE);
        v::put32(&mut arg, v::buffer::LENGTH, 1);
        arg
    }

    fn plane(at: usize) -> u32 {
        let mut plane = [0u8; v::plane::SIZE];
        ARENA.copy_in(&mut plane, PLANE).unwrap();
        v::get32(&plane, at)
    }

    fn qbuf(&self, side: Side, index: u32, used: u32, usec: u64) -> Result<(), Errno> {
        let mut plane = [0u8; v::plane::SIZE];
        v::put32(&mut plane, v::plane::BYTESUSED, used);
        ARENA.copy_out(PLANE, &plane).unwrap();
        let mut arg = Self::buffer(side, index);
        v::put64(&mut arg, v::buffer::TIMESTAMP_SEC, 7);
        v::put64(&mut arg, v::buffer::TIMESTAMP_USEC, usec);
        self.ioctl(v::VIDIOC_QBUF, &mut arg)
    }

    fn dqbuf(&self, side: Side) -> Result<[u8; v::buffer::SIZE], Errno> {
        let mut arg = Self::buffer(side, 99);
        self.ioctl(v::VIDIOC_DQBUF, &mut arg)?;
        Ok(arg)
    }

    fn stream(&self, side: Side, on: bool) -> Result<(), Errno> {
        let mut arg = side.buf_type().to_le_bytes();
        self.ioctl(
            if on {
                v::VIDIOC_STREAMON
            } else {
                v::VIDIOC_STREAMOFF
            },
            &mut arg,
        )
    }

    fn poll(&self) -> i16 {
        self.file
            .poll(POLLIN | POLLRDNORM | POLLOUT | POLLPRI, None)
    }
}

// The arena is shared: one test at a time uses the plane.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn a_device_says_what_it_is_and_what_it_takes() {
    let _turn = turn();
    let r = Rig::new();
    let mut cap = [0u8; v::capability::SIZE];
    r.ioctl(v::VIDIOC_QUERYCAP, &mut cap).unwrap();
    assert_eq!(&cap[..5], b"fake\0");
    assert_eq!(&cap[16..31], b"A Fake Decoder\0");
    let caps = v::V4L2_CAP_VIDEO_M2M_MPLANE | v::V4L2_CAP_STREAMING;
    assert_eq!(v::get32(&cap, v::capability::DEVICE_CAPS), caps);
    assert_eq!(
        v::get32(&cap, v::capability::CAPABILITIES),
        caps | v::V4L2_CAP_DEVICE_CAPS
    );

    let mut f = [0u8; v::fmtdesc::SIZE];
    v::put32(
        &mut f,
        v::fmtdesc::TYPE,
        v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE,
    );
    r.ioctl(v::VIDIOC_ENUM_FMT, &mut f).unwrap();
    assert_eq!(v::get32(&f, v::fmtdesc::PIXELFORMAT), v::V4L2_PIX_FMT_H264);
    assert_eq!(v::get32(&f, v::fmtdesc::FLAGS), v::V4L2_FMT_FLAG_COMPRESSED);
    v::put32(&mut f, v::fmtdesc::INDEX, 1);
    assert_eq!(r.ioctl(v::VIDIOC_ENUM_FMT, &mut f), Err(Errno::EINVAL));
    // The single-planar types are not the device's.
    v::put32(&mut f, v::fmtdesc::INDEX, 0);
    v::put32(&mut f, v::fmtdesc::TYPE, v::V4L2_BUF_TYPE_VIDEO_CAPTURE);
    assert_eq!(r.ioctl(v::VIDIOC_ENUM_FMT, &mut f), Err(Errno::EINVAL));

    let mut g = [0u8; v::format::SIZE];
    v::put32(
        &mut g,
        v::format::TYPE,
        v::V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE,
    );
    r.ioctl(v::VIDIOC_G_FMT, &mut g).unwrap();
    assert_eq!(v::get32(&g, v::format::PIXELFORMAT), v::V4L2_PIX_FMT_NV12);
    assert_eq!(v::get32(&g, v::format::BYTESPERLINE), 384);
    assert_eq!(g[v::format::NUM_PLANES], 1);
    assert_eq!(v::get32(&g, v::format::FIELD), v::V4L2_FIELD_NONE);
    // A format is set as the device adjusts it, and a queue with buffers keeps its own.
    v::put32(
        &mut g,
        v::format::TYPE,
        v::V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE,
    );
    v::put32(&mut g, v::format::WIDTH, 16);
    v::put32(&mut g, v::format::HEIGHT, 720);
    g[v::format::XFER_FUNC] = 5;
    r.ioctl(v::VIDIOC_S_FMT, &mut g).unwrap();
    assert_eq!(v::get32(&g, v::format::WIDTH), 128);
    assert_eq!(v::get32(&g, v::format::HEIGHT), 720);
    assert_eq!(g[v::format::XFER_FUNC], 5);
    assert_eq!(r.reqbufs(Side::Output, 2), Ok(2));
    assert_eq!(r.ioctl(v::VIDIOC_S_FMT, &mut g), Err(Errno::EBUSY));

    let mut sel = [0u8; v::selection::SIZE];
    v::put32(&mut sel, v::selection::TYPE, v::V4L2_BUF_TYPE_VIDEO_CAPTURE);
    v::put32(&mut sel, v::selection::TARGET, v::V4L2_SEL_TGT_COMPOSE);
    r.ioctl(v::VIDIOC_G_SELECTION, &mut sel).unwrap();
    assert_eq!(v::get32(&sel, v::selection::HEIGHT), 180);
    let mut ctrl = [0u8; v::control::SIZE];
    v::put32(
        &mut ctrl,
        v::control::ID,
        v::V4L2_CID_MIN_BUFFERS_FOR_CAPTURE,
    );
    r.ioctl(v::VIDIOC_G_CTRL, &mut ctrl).unwrap();
    assert_eq!(v::get32(&ctrl, v::control::VALUE), 3);
    let mut sizes = [0u8; v::frmsizeenum::SIZE];
    v::put32(
        &mut sizes,
        v::frmsizeenum::PIXEL_FORMAT,
        v::V4L2_PIX_FMT_H264,
    );
    r.ioctl(v::VIDIOC_ENUM_FRAMESIZES, &mut sizes).unwrap();
    assert_eq!(v::get32(&sizes, v::frmsizeenum::MAX_HEIGHT), 8192);
    let mut other = [0u8; 4];
    assert_eq!(r.ioctl(v::VIDIOC_G_INPUT, &mut other), Err(Errno::ENOTTY));
}

#[test]
fn buffers_are_pages_the_program_maps_and_the_device_is_lent() {
    let _turn = turn();
    let r = Rig::new();
    // At least as many as the device works with.
    assert_eq!(r.reqbufs(Side::Capture, 1), Ok(3));
    assert_eq!(r.asked.lock().unwrap().leases, 3);
    // A buffer of three pages and a byte is four pages.
    assert_eq!(r.log(), ["lend 16384", "lend 16384", "lend 16384"]);
    let mut b = Rig::buffer(Side::Capture, 2);
    r.ioctl(v::VIDIOC_QUERYBUF, &mut b).unwrap();
    assert_eq!(Rig::plane(v::plane::LENGTH), 3 * 4096 + 1);
    let at = Rig::plane(v::plane::MEM_OFFSET);
    assert_eq!(at, (1 << 30) + (2 << 15));
    assert_eq!(
        v::get32(&b, v::buffer::FLAGS),
        v::V4L2_BUF_FLAG_TIMESTAMP_COPY
    );
    let page = u64::from(at) / 4096;
    let object = r.file.mmap_for(page, 4, true).unwrap();
    assert!(object.page_for_write(page + 3).is_ok());
    assert!(r.file.mmap_for(page, 5, true).is_err());
    assert!(r.file.mmap_for(page + 1, 1, true).is_err());
    let mut none = Rig::buffer(Side::Capture, 3);
    assert_eq!(r.ioctl(v::VIDIOC_QUERYBUF, &mut none), Err(Errno::EINVAL));
    // Asking for none frees them; the mapping keeps its pages.
    assert_eq!(r.reqbufs(Side::Capture, 0), Ok(0));
    assert_eq!(r.asked.lock().unwrap().leases, 0);
    assert!(r.file.mmap_for(page, 4, true).is_err());
    assert!(object.page_for_write(page).is_ok());
}

#[test]
fn buffers_go_to_the_device_and_come_back_in_order() {
    let _turn = turn();
    let r = Rig::new();
    let file = r.handle();
    assert_eq!(r.reqbufs(Side::Output, 2), Ok(2));
    assert_eq!(r.reqbufs(Side::Capture, 3), Ok(3));
    r.log();
    // Nothing streams: poll says so, and there is nothing to take.
    assert_eq!(r.poll(), POLLERR);
    assert_eq!(r.dqbuf(Side::Capture).unwrap_err(), Errno::EINVAL);
    // Queued before the start, a buffer waits for it.
    r.qbuf(Side::Output, 1, 100, 250).unwrap();
    assert!(r.log().is_empty());
    assert_eq!(r.qbuf(Side::Output, 1, 100, 250), Err(Errno::EINVAL));
    assert_eq!(r.qbuf(Side::Output, 0, 9000, 0), Err(Errno::EINVAL));
    r.stream(Side::Output, true).unwrap();
    assert_eq!(
        r.log(),
        ["start Output", "for device 100", "give Output 1 used 100"]
    );
    r.stream(Side::Capture, true).unwrap();
    r.qbuf(Side::Capture, 0, 55, 0).unwrap();
    r.qbuf(Side::Capture, 2, 0, 0).unwrap();
    assert_eq!(
        r.log(),
        [
            "start Capture",
            "for device 12289",
            "give Capture 0 used 0",
            "for device 12289",
            "give Capture 2 used 0"
        ]
    );
    assert_eq!(r.poll(), 0);
    assert_eq!(r.dqbuf(Side::Capture).unwrap_err(), Errno::EAGAIN);

    // The device reads the stream buffer and fills a picture, the second it was given.
    file.done(
        Side::Output,
        &Done {
            index: 1,
            used: 0,
            stamp_ns: 0,
            flags: 0,
        },
    );
    assert_eq!(r.poll(), POLLOUT);
    file.done(
        Side::Capture,
        &Done {
            index: 2,
            used: 4000,
            stamp_ns: 7_000_250_000,
            flags: v::V4L2_BUF_FLAG_KEYFRAME,
        },
    );
    // One it does not hold is not the device's to give back.
    file.done(
        Side::Capture,
        &Done {
            index: 1,
            used: 1,
            stamp_ns: 0,
            flags: 0,
        },
    );
    assert_eq!(r.poll(), POLLOUT | POLLIN | POLLRDNORM);
    let b = r.dqbuf(Side::Capture).unwrap();
    assert_eq!(r.log(), ["for program 4000"]);
    assert_eq!(v::get32(&b, v::buffer::INDEX), 2);
    assert_eq!(Rig::plane(v::plane::BYTESUSED), 4000);
    assert_eq!(v::get64(&b, v::buffer::TIMESTAMP_SEC), 7);
    assert_eq!(v::get64(&b, v::buffer::TIMESTAMP_USEC), 250);
    assert_eq!(
        v::get32(&b, v::buffer::FLAGS),
        v::V4L2_BUF_FLAG_KEYFRAME | v::V4L2_BUF_FLAG_TIMESTAMP_COPY
    );
    assert_eq!(v::get32(&b, v::buffer::SEQUENCE), 0);
    assert_eq!(r.dqbuf(Side::Capture).unwrap_err(), Errno::EAGAIN);
    let b = r.dqbuf(Side::Output).unwrap();
    assert_eq!(v::get32(&b, v::buffer::INDEX), 1);
    assert_eq!(r.poll(), 0);

    // A stamp below zero comes back as it went.
    r.qbuf(Side::Capture, 2, 0, 0).unwrap();
    r.log();
    file.done(
        Side::Capture,
        &Done {
            index: 2,
            used: 1,
            stamp_ns: (-100_000_000i64).cast_unsigned(),
            flags: 0,
        },
    );
    let b = r.dqbuf(Side::Capture).unwrap();
    r.log();
    assert_eq!(v::get64(&b, v::buffer::TIMESTAMP_SEC).cast_signed(), -1);
    assert_eq!(v::get64(&b, v::buffer::TIMESTAMP_USEC), 900_000);

    // The last buffer ends the queue until it starts again.
    file.done(
        Side::Capture,
        &Done {
            index: 0,
            used: 0,
            stamp_ns: 0,
            flags: v::V4L2_BUF_FLAG_LAST,
        },
    );
    let b = r.dqbuf(Side::Capture).unwrap();
    assert_ne!(v::get32(&b, v::buffer::FLAGS) & v::V4L2_BUF_FLAG_LAST, 0);
    assert_eq!(v::get32(&b, v::buffer::SEQUENCE), 2);
    assert_eq!(r.dqbuf(Side::Capture).unwrap_err(), Errno::EPIPE);
    assert_eq!(r.poll(), POLLIN | POLLRDNORM);
    let mut cmd = [0u8; v::decoder_cmd::SIZE];
    v::put32(&mut cmd, v::decoder_cmd::CMD, v::V4L2_DEC_CMD_START);
    r.ioctl(v::VIDIOC_DECODER_CMD, &mut cmd).unwrap();
    assert_eq!(r.log(), ["Start"]);
    assert_eq!(r.dqbuf(Side::Capture).unwrap_err(), Errno::EAGAIN);

    // A stop takes every buffer back from the device.
    r.qbuf(Side::Capture, 1, 0, 0).unwrap();
    r.stream(Side::Capture, false).unwrap();
    assert_eq!(
        r.log(),
        ["for device 12289", "give Capture 1 used 0", "stop Capture"]
    );
    r.qbuf(Side::Capture, 1, 0, 0).unwrap();
    assert!(r.log().is_empty());
    assert_eq!(r.reqbufs(Side::Output, 0), Err(Errno::EBUSY));
}

#[test]
fn a_program_is_told_what_it_asked_to_be_told() {
    let _turn = turn();
    let r = Rig::new();
    let file = r.handle();
    let mut event = [0u8; v::event::SIZE];
    file.notice(Notice::SourceChange);
    assert_eq!(r.ioctl(v::VIDIOC_DQEVENT, &mut event), Err(Errno::ENOENT));
    let mut sub = [0u8; v::event_subscription::SIZE];
    v::put32(
        &mut sub,
        v::event_subscription::TYPE,
        v::V4L2_EVENT_SOURCE_CHANGE,
    );
    r.ioctl(v::VIDIOC_SUBSCRIBE_EVENT, &mut sub).unwrap();
    v::put32(&mut sub, v::event_subscription::TYPE, 77);
    assert_eq!(
        r.ioctl(v::VIDIOC_SUBSCRIBE_EVENT, &mut sub),
        Err(Errno::EINVAL)
    );
    file.notice(Notice::SourceChange);
    file.notice(Notice::SourceChange);
    file.notice(Notice::EndOfStream);
    assert_eq!(r.poll() & POLLPRI, POLLPRI);
    r.ioctl(v::VIDIOC_DQEVENT, &mut event).unwrap();
    assert_eq!(
        v::get32(&event, v::event::TYPE),
        v::V4L2_EVENT_SOURCE_CHANGE
    );
    assert_eq!(
        v::get32(&event, v::event::CHANGES),
        v::V4L2_EVENT_SRC_CH_RESOLUTION
    );
    assert_eq!(v::get32(&event, v::event::PENDING), 0);
    assert_eq!(v::get64(&event, v::event::TIMESTAMP_SEC), 5);
    assert_eq!(v::get64(&event, v::event::TIMESTAMP_NSEC), 123);
    assert_eq!(r.ioctl(v::VIDIOC_DQEVENT, &mut event), Err(Errno::ENOENT));
    assert_eq!(r.poll() & POLLPRI, 0);
}

#[test]
fn a_device_that_goes_takes_its_buffers_and_is_told_once() {
    let _turn = turn();
    let r = Rig::new();
    assert_eq!(r.reqbufs(Side::Output, 2), Ok(2));
    r.stream(Side::Output, true).unwrap();
    r.log();
    let open = r.unit.files.lock()[0].upgrade().unwrap();
    r.unit
        .gone
        .store(true, core::sync::atomic::Ordering::Release);
    open.end(Some(&s()));
    assert_eq!(r.log(), ["stop Output", "closed"]);
    assert_eq!(r.asked.lock().unwrap().leases, 0);
    let mut cap = [0u8; v::capability::SIZE];
    assert_eq!(r.ioctl(v::VIDIOC_QUERYCAP, &mut cap), Err(Errno::ENXIO));
    assert_ne!(r.poll() & POLLERR, 0);
    drop(open);
    drop(r.file);
    // The close of the file tells the driver nothing more.
    assert!(r.asked.lock().unwrap().log.is_empty());
}

impl Rig {
    /// `VIDIOC_REQBUFS` for buffers that are other devices'.
    fn reqbufs_of_descriptors(&self, side: Side, count: u32) -> Result<u32, Errno> {
        let mut arg = [0u8; v::requestbuffers::SIZE];
        v::put32(&mut arg, v::requestbuffers::COUNT, count);
        v::put32(&mut arg, v::requestbuffers::TYPE, side.buf_type());
        v::put32(&mut arg, v::requestbuffers::MEMORY, v::V4L2_MEMORY_DMABUF);
        self.ioctl(v::VIDIOC_REQBUFS, &mut arg)?;
        Ok(v::get32(&arg, v::requestbuffers::COUNT))
    }

    /// `VIDIOC_QBUF` of the buffer a descriptor names.
    fn qbuf_descriptor(&self, side: Side, index: u32, fd: u32, memory: u32) -> Result<(), Errno> {
        let mut plane = [0u8; v::plane::SIZE];
        v::put32(&mut plane, v::plane::MEM_OFFSET, fd);
        ARENA.copy_out(PLANE, &plane).unwrap();
        let mut arg = Self::buffer(side, index);
        v::put32(&mut arg, v::buffer::MEMORY, memory);
        self.ioctl(v::VIDIOC_QBUF, &mut arg)
    }

    fn done(&self, side: Side, index: u32, used: u32) {
        self.handle().done(
            side,
            &Done {
                index,
                used,
                stamp_ns: 0,
                flags: 0,
            },
        );
    }
}

#[test]
fn another_devices_buffers_are_lent_when_they_are_queued() {
    let _turn = turn();
    let r = Rig::new();
    let side = Side::Capture;
    assert_eq!(r.reqbufs_of_descriptors(side, 3), Ok(3));
    // Nothing is lent before a descriptor says what.
    assert!(r.log().is_empty());
    r.stream(side, true).unwrap();
    let _ = r.log();
    let dmabuf = v::V4L2_MEMORY_DMABUF;

    r.qbuf_descriptor(side, 0, 5, dmabuf).unwrap();
    assert_eq!(
        r.log(),
        ["lend 16384", "for device 16384", "give Capture 0 used 0"]
    );
    // What the program sees of it: the descriptor and the other device's size.
    let mut arg = Rig::buffer(side, 0);
    r.ioctl(v::VIDIOC_QUERYBUF, &mut arg).unwrap();
    assert_eq!(v::get32(&arg, v::buffer::MEMORY), dmabuf);
    assert_eq!(Rig::plane(v::plane::MEM_OFFSET), 5);
    assert_eq!(Rig::plane(v::plane::LENGTH), 16384);
    // Queued twice it is refused, as any buffer is.
    assert_eq!(r.qbuf_descriptor(side, 0, 5, dmabuf), Err(Errno::EINVAL));

    // The same memory under another descriptor keeps its lease.
    r.done(side, 0, 100);
    r.dqbuf(side).unwrap();
    let _ = r.log();
    r.qbuf_descriptor(side, 0, 6, dmabuf).unwrap();
    assert_eq!(r.log(), ["for device 16384", "give Capture 0 used 0"]);

    // Other memory is lent anew, and the old lease ends.
    r.done(side, 0, 100);
    r.dqbuf(side).unwrap();
    let _ = r.log();
    r.qbuf_descriptor(side, 0, 7, dmabuf).unwrap();
    assert_eq!(
        r.log(),
        ["lend 16384", "for device 16384", "give Capture 0 used 0"]
    );
    assert_eq!(r.asked.lock().unwrap().leases, 1);

    // Too small for a picture, not a buffer at all, and the wrong kind of queue.
    assert_eq!(r.qbuf_descriptor(side, 1, 8, dmabuf), Err(Errno::EINVAL));
    assert_eq!(r.qbuf_descriptor(side, 1, 9, dmabuf), Err(Errno::EBADF));
    assert_eq!(
        r.qbuf_descriptor(side, 1, 5, v::V4L2_MEMORY_MMAP),
        Err(Errno::EINVAL)
    );
    // Such a buffer has no pages of the file's to map.
    assert!(r.file.mmap_for(0x4_0000, 1, true).is_err());

    r.stream(side, false).unwrap();
    assert_eq!(r.reqbufs_of_descriptors(side, 0), Ok(0));
    assert_eq!(r.asked.lock().unwrap().leases, 0);
}

#[test]
fn a_buffer_is_exported_as_a_descriptor() {
    let _turn = turn();
    let r = Rig::new();
    assert_eq!(r.reqbufs(Side::Capture, 3), Ok(3));
    let mut arg = [0u8; v::exportbuffer::SIZE];
    v::put32(&mut arg, v::exportbuffer::TYPE, Side::Capture.buf_type());
    v::put32(&mut arg, v::exportbuffer::INDEX, 1);
    v::put32(&mut arg, v::exportbuffer::FLAGS, abi::fcntl::O_CLOEXEC);
    r.ioctl(v::VIDIOC_EXPBUF, &mut arg).unwrap();
    // The fake says 30 and the pages it was given: a picture here is four.
    assert_eq!(v::get32(&arg, v::exportbuffer::FD), 34);

    v::put32(&mut arg, v::exportbuffer::INDEX, 3);
    assert_eq!(r.ioctl(v::VIDIOC_EXPBUF, &mut arg), Err(Errno::EINVAL));
    v::put32(&mut arg, v::exportbuffer::INDEX, 1);
    v::put32(&mut arg, v::exportbuffer::PLANE, 1);
    assert_eq!(r.ioctl(v::VIDIOC_EXPBUF, &mut arg), Err(Errno::EINVAL));
    // A buffer that is another device's is that device's to export.
    assert_eq!(r.reqbufs_of_descriptors(Side::Capture, 3), Ok(3));
    v::put32(&mut arg, v::exportbuffer::PLANE, 0);
    assert_eq!(r.ioctl(v::VIDIOC_EXPBUF, &mut arg), Err(Errno::EINVAL));
}

#[test]
fn a_devices_own_controls_its_frame_time_and_its_crop() {
    let _turn = turn();
    let r = Rig::new();
    // The controls in the order of their numbers: the two of every device, then its own.
    let mut ids = Vec::new();
    let mut id = 0;
    loop {
        let mut q = [0u8; v::queryctrl::SIZE];
        v::put32(&mut q, v::queryctrl::ID, id | v::V4L2_CTRL_FLAG_NEXT_CTRL);
        if r.ioctl(v::VIDIOC_QUERYCTRL, &mut q).is_err() {
            break;
        }
        id = v::get32(&q, v::queryctrl::ID);
        ids.push((id, v::get32(&q, v::queryctrl::FLAGS)));
    }
    let read_only = v::V4L2_CTRL_FLAG_READ_ONLY | v::V4L2_CTRL_FLAG_VOLATILE;
    assert_eq!(
        ids,
        [
            (v::V4L2_CID_MIN_BUFFERS_FOR_CAPTURE, read_only),
            (v::V4L2_CID_MIN_BUFFERS_FOR_OUTPUT, read_only),
            (BITRATE.id, 0)
        ]
    );

    let mut c = [0u8; v::control::SIZE];
    let set = |c: &mut [u8], id: u32, value: u32| {
        v::put32(c, v::control::ID, id);
        v::put32(c, v::control::VALUE, value);
    };
    set(&mut c, BITRATE.id, 42);
    r.ioctl(v::VIDIOC_S_CTRL, &mut c).unwrap();
    set(&mut c, BITRATE.id, 0);
    r.ioctl(v::VIDIOC_G_CTRL, &mut c).unwrap();
    assert_eq!(v::get32(&c, v::control::VALUE), 42);
    // Outside its limits, one that is not the device's, and one nobody sets.
    set(&mut c, BITRATE.id, 101);
    assert_eq!(r.ioctl(v::VIDIOC_S_CTRL, &mut c), Err(Errno::ERANGE));
    set(&mut c, BITRATE.id + 1, 1);
    assert_eq!(r.ioctl(v::VIDIOC_S_CTRL, &mut c), Err(Errno::EINVAL));
    set(&mut c, v::V4L2_CID_MIN_BUFFERS_FOR_CAPTURE, 1);
    assert_eq!(r.ioctl(v::VIDIOC_S_CTRL, &mut c), Err(Errno::EINVAL));

    // Several at once; trying them sets nothing.
    let at = BASE + 0x200;
    let mut one = [0u8; v::ext_control::SIZE];
    v::put32(&mut one, v::ext_control::ID, BITRATE.id);
    v::put32(&mut one, v::ext_control::VALUE, 7);
    ARENA.copy_out(at, &one).unwrap();
    let mut e = [0u8; v::ext_controls::SIZE];
    v::put32(&mut e, v::ext_controls::COUNT, 1);
    v::put64(&mut e, v::ext_controls::CONTROLS, at);
    r.ioctl(v::VIDIOC_TRY_EXT_CTRLS, &mut e).unwrap();
    r.ioctl(v::VIDIOC_G_CTRL, &mut c).ok();
    set(&mut c, BITRATE.id, 0);
    r.ioctl(v::VIDIOC_G_CTRL, &mut c).unwrap();
    assert_eq!(v::get32(&c, v::control::VALUE), 42);
    r.ioctl(v::VIDIOC_S_EXT_CTRLS, &mut e).unwrap();
    r.ioctl(v::VIDIOC_G_CTRL, &mut c).unwrap();
    assert_eq!(v::get32(&c, v::control::VALUE), 7);

    // The time of a frame.
    let mut p = [0u8; v::streamparm::SIZE];
    v::put32(&mut p, v::streamparm::TYPE, Side::Output.buf_type());
    r.ioctl(v::VIDIOC_G_PARM, &mut p).unwrap();
    assert_eq!(v::get32(&p, v::streamparm::DENOMINATOR), 30);
    v::put32(&mut p, v::streamparm::NUMERATOR, 1001);
    v::put32(&mut p, v::streamparm::DENOMINATOR, 60000);
    r.ioctl(v::VIDIOC_S_PARM, &mut p).unwrap();
    assert_eq!(
        v::get32(&p, v::streamparm::CAPABILITY),
        v::V4L2_CAP_TIMEPERFRAME
    );
    assert_eq!(
        (
            v::get32(&p, v::streamparm::NUMERATOR),
            v::get32(&p, v::streamparm::DENOMINATOR)
        ),
        (1, 59)
    );

    // The part of its pictures an encoder codes, and the size they are stored in.
    let mut sel = [0u8; v::selection::SIZE];
    v::put32(&mut sel, v::selection::TYPE, Side::Output.buf_type());
    v::put32(&mut sel, v::selection::TARGET, v::V4L2_SEL_TGT_CROP_BOUNDS);
    r.ioctl(v::VIDIOC_G_SELECTION, &mut sel).unwrap();
    assert_eq!(v::get32(&sel, v::selection::WIDTH), 384);
    v::put32(&mut sel, v::selection::TARGET, v::V4L2_SEL_TGT_CROP);
    v::put32(&mut sel, v::selection::LEFT, 8);
    v::put32(&mut sel, v::selection::WIDTH, 300);
    v::put32(&mut sel, v::selection::HEIGHT, 200);
    r.ioctl(v::VIDIOC_S_SELECTION, &mut sel).unwrap();
    assert_eq!(v::get32(&sel, v::selection::LEFT), 0);
    r.ioctl(v::VIDIOC_G_SELECTION, &mut sel).unwrap();
    assert_eq!(
        (
            v::get32(&sel, v::selection::WIDTH),
            v::get32(&sel, v::selection::HEIGHT)
        ),
        (300, 200)
    );
    // The pictures a decoder gives are not the program's to cut.
    v::put32(&mut sel, v::selection::TYPE, Side::Capture.buf_type());
    assert_eq!(r.ioctl(v::VIDIOC_S_SELECTION, &mut sel), Err(Errno::EINVAL));

    // An encoder is told of the end as a decoder is.
    let _ = r.log();
    let mut cmd = [0u8; v::encoder_cmd::SIZE];
    v::put32(&mut cmd, v::encoder_cmd::CMD, v::V4L2_ENC_CMD_STOP);
    r.ioctl(v::VIDIOC_TRY_ENCODER_CMD, &mut cmd).unwrap();
    assert!(r.log().is_empty());
    r.ioctl(v::VIDIOC_ENCODER_CMD, &mut cmd).unwrap();
    assert_eq!(r.log(), ["Stop"]);
}
