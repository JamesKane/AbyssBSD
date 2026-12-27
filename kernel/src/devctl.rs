// SPDX-License-Identifier: BSD-2-Clause
//! `/dev/devctl`, the device events `devd(8)` reads, and `/dev/devctl2`,
//! the requests `devctl(8)` makes of the device tree.
//!
//! - `/dev/devctl` has one reader at a time (`EBUSY` otherwise). Each read
//!   takes one event line from the bus manager's queue
//!   ([`bus::Manager::take_event`]), as much of it as the buffer holds:
//!   the rest is lost, as FreeBSD's `devread` loses it. A read waits for
//!   an event, or fails with `EAGAIN` without blocking; `poll`, `select`,
//!   and `EVFILT_READ` see the queue, and `FIOASYNC` asks for `SIGIO` when
//!   an event comes. Events queue whether or not the device is open.
//! - `/dev/devctl2` answers `DEV_*` with `struct devreq`, through the
//!   manager's devctl operations; all but `DEV_GET_PATH` need
//!   `PRIV_DRIVER`, checked first.
//!
//! Behavior reference: sys/kern/kern_devctl.c (`devopen`, `devclose`,
//! `devread`, `devioctl`, `devpoll`, `devkqfilter`), sys/kern/subr_bus.c
//! (`devctl2_ioctl`).

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::mem::{offset_of, size_of};
use core::sync::atomic::{AtomicBool, Ordering};

use abi::bus::*;
use abi::errno::Errno;
use abi::event::{EVFILT_READ, Kevent, POLLIN, POLLRDNORM};
use abi::ioctl::{FIOASYNC, FIOGETOWN, FIONBIO, FIOSETOWN};
use event::{Filter, Knote, Note, Notify, Wake};
use sched::{Sleepable, WaitQueue};
use vfs::{CharDevice, Uio};

use event::Sigio;

/// `/dev/devctl` is open (`devsoftc.inuse`).
static OPEN: AtomicBool = AtomicBool::new(false);
/// `FIOASYNC` is on (`devsoftc.async`).
static ASYNC: AtomicBool = AtomicBool::new(false);
static SIGIO: Sigio = Sigio::new();
/// Readers (`devsoftc.cv`).
static WAIT: WaitQueue = WaitQueue::new();
/// Pollers and knotes (`devsoftc.sel`).
static NOTIFY: Notify = Notify::new();

/// An event was queued (`devctl_queue`'s wakeups).
fn queued() {
    WAIT.wake_all();
    NOTIFY.notify(0);
    if ASYNC.load(Ordering::Acquire) {
        SIGIO.signal(abi::signal::SIGIO, false);
    }
}

fn queue_len() -> usize {
    bus::manager().events_queued()
}

/// `/dev/devctl`'s node: each open is a [`DevctlOpen`].
struct Devctl;

impl CharDevice for Devctl {
    /// `devopen`.
    fn instance(&self, _s: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        if OPEN.swap(true, Ordering::AcqRel) {
            return Err(Errno::EBUSY);
        }
        Ok(Some(Arc::new(DevctlOpen)))
    }

    fn read(&self, _: &Sleepable, _: &mut dyn Uio, _: u64, _: bool) -> Result<usize, Errno> {
        Err(Errno::ENXIO)
    }
}

/// An open of `/dev/devctl`; its last close is `devclose`.
struct DevctlOpen;

impl Drop for DevctlOpen {
    fn drop(&mut self) {
        ASYNC.store(false, Ordering::Release);
        SIGIO.clear();
        OPEN.store(false, Ordering::Release);
        WAIT.wake_all();
    }
}

fn int(arg: &[u8]) -> i32 {
    arg.get(..4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, i32::from_ne_bytes)
}

impl CharDevice for DevctlOpen {
    /// `devread`: one event per read.
    fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        _: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        let m = bus::manager();
        loop {
            if let Some(line) = m.take_event() {
                return uio.copy_out(line.as_bytes());
            }
            if nonblock {
                return Err(Errno::EAGAIN);
            }
            let _w = sched::wait_message("dev cv");
            crate::signal::sleep(s, &WAIT, || m.events_queued() > 0, None)?;
        }
    }

    /// `devioctl`: the rest (`FIONREAD`, `TIOCSPGRP`, ...) is `ENOTTY`.
    fn ioctl(&self, _: &Sleepable, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        match req {
            // The file's flag is the non-blocking state reads see.
            FIONBIO => Ok(()),
            FIOASYNC => {
                ASYNC.store(int(arg) != 0, Ordering::Release);
                Ok(())
            }
            FIOSETOWN => SIGIO.set(int(arg)),
            FIOGETOWN => {
                if let Some(a) = arg.get_mut(..4) {
                    a.copy_from_slice(&SIGIO.get().to_ne_bytes());
                }
                Ok(())
            }
            _ => Err(Errno::ENOTTY),
        }
    }

    fn set_async(&self, on: bool) {
        ASYNC.store(on, Ordering::Release);
    }

    /// `devpoll`: readable with an event queued.
    fn poll(&self, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
        if events & (POLLIN | POLLRDNORM) == 0 {
            return 0;
        }
        if let Some(w) = w {
            NOTIFY.record(w);
        }
        if queue_len() > 0 {
            events & (POLLIN | POLLRDNORM)
        } else {
            0
        }
    }

    /// `devkqfilter`: `EVFILT_READ` only.
    fn kqfilter(&self, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
        if kev.filter != EVFILT_READ {
            return Err(Errno::EINVAL);
        }
        Ok(Box::new(DevctlFilter))
    }
}

/// `devctl_rfiltops`: active with events queued, their number as data.
struct DevctlFilter;

impl Filter for DevctlFilter {
    fn attach(&self, kn: &Arc<Knote>) -> Result<(), Errno> {
        NOTIFY.add(kn);
        Ok(())
    }

    fn detach(&self, kn: &Knote) {
        NOTIFY.remove(kn);
    }

    fn event(&self, _kn: &Knote, note: &mut Note, _hint: u64) -> bool {
        let n = queue_len();
        note.kev.data = i64::try_from(n).unwrap_or(i64::MAX);
        n != 0
    }

    fn fork(&self, _kn: &Knote) -> Option<Box<dyn Filter>> {
        Some(Box::new(Self))
    }
}

/// `/dev/devctl2`: requests only.
struct Devctl2;

/// A `struct devreq` field at `at`.
fn get_usize(arg: &[u8], at: usize) -> usize {
    arg.get(at..at + size_of::<usize>())
        .and_then(|b| b.try_into().ok())
        .map_or(0, usize::from_ne_bytes)
}

/// A string the caller passes by address, of at most `max` bytes with its
/// NUL (`copyinstr`). One that is not UTF-8 names nothing here.
fn user_str(addr: usize, max: usize) -> Result<alloc::string::String, Errno> {
    let b = crate::uaccess::copy_in_str_vec(addr as u64, max)?;
    alloc::string::String::from_utf8(b).map_err(|_| Errno::ENOENT)
}

impl Devctl2 {
    /// `devctl2_ioctl`.
    fn request(s: &Sleepable, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        // Which requests name a device, and which need privilege.
        let (find, privileged) = match req {
            DEV_ATTACH | DEV_DETACH | DEV_ENABLE | DEV_DISABLE | DEV_SUSPEND | DEV_RESUME
            | DEV_SET_DRIVER | DEV_CLEAR_DRIVER | DEV_RESCAN | DEV_DELETE | DEV_RESET => {
                (true, true)
            }
            DEV_FREEZE | DEV_THAW => (false, true),
            DEV_GET_PATH => (true, false),
            _ => return Err(Errno::ENOTTY),
        };
        if arg.len() != size_of::<Devreq>() {
            return Err(Errno::EINVAL);
        }
        if privileged {
            crate::fs::priv_check(crate::cred::Priv::Driver)?;
        }
        let m = bus::manager();
        let flags = int(&arg[offset_of!(Devreq, dr_flags)..]);
        let buffer = get_usize(
            arg,
            offset_of!(Devreq, dr_buffer) + offset_of!(DevreqBuffer, buffer),
        );
        let id = if find {
            // `find_device`: the name must end within its field.
            let name = &arg[offset_of!(Devreq, dr_name)..][..128];
            let len = name.iter().position(|&b| b == 0).ok_or(Errno::EINVAL)?;
            let name = core::str::from_utf8(&name[..len]).map_err(|_| Errno::ENOENT)?;
            Some(m.lookup(name, s).ok_or(Errno::ENOENT)?)
        } else {
            None
        };
        let Some(id) = id else {
            return if req == DEV_FREEZE {
                m.devctl_freeze()
            } else {
                m.devctl_thaw()
            };
        };
        match req {
            DEV_ATTACH => m.devctl_attach(id, s),
            DEV_DETACH => m.devctl_detach(id, flags & DEVF_FORCE_DETACH != 0, s),
            DEV_ENABLE => m.devctl_enable(id, s),
            DEV_DISABLE => m.devctl_disable(id, flags & DEVF_FORCE_DETACH != 0, s),
            DEV_SUSPEND => m.devctl_suspend(id, s),
            DEV_RESUME => m.devctl_resume(id, s),
            DEV_SET_DRIVER => {
                let driver = user_str(buffer, 128)?;
                m.devctl_set_driver(id, &driver, flags & DEVF_SET_DRIVER_DETACH != 0, s)
            }
            DEV_CLEAR_DRIVER => m.devctl_clear_driver(id, flags & DEVF_CLEAR_DRIVER_DETACH != 0, s),
            DEV_RESCAN => m.devctl_rescan(id, s),
            DEV_DELETE => m.devctl_delete(id, flags & DEVF_FORCE_DELETE != 0, s),
            DEV_RESET => m.devctl_reset(id, flags, s),
            _ => {
                let locator = user_str(buffer, 64)?;
                let mut path = m.device_path(id, &locator, s)?.into_bytes();
                path.push(0);
                let at = offset_of!(Devreq, dr_buffer) + offset_of!(DevreqBuffer, length);
                let room = get_usize(arg, at);
                arg[at..at + size_of::<usize>()].copy_from_slice(&path.len().to_ne_bytes());
                if room < path.len() {
                    return Err(Errno::ENAMETOOLONG);
                }
                crate::uaccess::copy_out(buffer as u64, &path).map_err(|_| Errno::EFAULT)
            }
        }
    }
}

impl CharDevice for Devctl2 {
    fn ioctl(&self, s: &Sleepable, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        Self::request(s, req, arg)
    }
}

/// Adds `/dev/devctl` and `/dev/devctl2` (FreeBSD's modes, owned by
/// `root:wheel`), and has the manager wake `/dev/devctl`'s readers.
pub(crate) fn init() {
    bus::manager().set_event_hook(queued);
    crate::fs::devfs::add(b"devctl", 0o600, 0, 0, Arc::new(Devctl));
    crate::fs::devfs::add(b"devctl2", 0o644, 0, 0, Arc::new(Devctl2));
}

#[cfg(feature = "ktest")]
pub(crate) mod ktests {
    use alloc::format;
    use alloc::string::String;

    use abi::event::{EV_ADD, EVFILT_WRITE};
    use abi::ioctl::{FIONREAD, TIOCSPGRP};
    use ktest::ktest;
    use vfs::ReadBuf;

    use super::*;

    pub(crate) fn cx() -> Sleepable {
        // SAFETY: tests run in threads, holding no spin locks.
        unsafe { Sleepable::assume() }
    }

    /// Opens `/dev/<name>` read-write as `open(2)` would: its per-open
    /// device, or the node's own.
    pub(crate) fn open(s: &Sleepable, name: &[u8]) -> Result<Arc<dyn CharDevice>, Errno> {
        let v = crate::fs::devfs::vnode_of(s, name).ok_or(Errno::ENOENT)?;
        let d = v.device(s)?.ops;
        Ok(d.instance_open(s, false, true, true)?.unwrap_or(d))
    }

    /// One descriptor, `dev`, for a kqueue to watch.
    pub(crate) struct One(pub(crate) Arc<dyn CharDevice>);

    impl event::Source for One {
        fn ident(&self, _: &Kevent) -> Result<event::Ident, Errno> {
            Ok(event::Ident::Fd)
        }

        fn filter(&self, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
            self.0.kqfilter(kev)
        }
    }

    pub(crate) struct NoWake;

    impl Wake for NoWake {
        fn wake(&self) {}
    }

    pub(crate) fn kev(filter: i16) -> Kevent {
        Kevent {
            ident: 3,
            filter,
            flags: EV_ADD,
            ..Kevent::default()
        }
    }

    fn read(
        d: &Arc<dyn CharDevice>,
        s: &Sleepable,
        len: usize,
        nonblock: bool,
    ) -> Result<String, Errno> {
        let mut buf = alloc::vec![0u8; len];
        let n = d.read(s, &mut ReadBuf::new(&mut buf), 0, nonblock)?;
        Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
    }

    ktest! {
        fn devctl_queues_events_for_one_reader() {
            let s = cx();
            let m = bus::manager();
            let _ = m.take_events();
            // What was queued before the open is there for the reader.
            m.notify("KTEST", "devctl", "before", None);
            let d = open(&s, b"devctl").unwrap();
            assert_eq!(open(&s, b"devctl").err(), Some(Errno::EBUSY));
            assert_eq!(read(&d, &s, 256, true).unwrap(), "!system=KTEST subsystem=devctl type=before\n");
            assert_eq!(read(&d, &s, 256, true), Err(Errno::EAGAIN));
            assert_eq!(d.poll(POLLIN | POLLRDNORM, None), 0);
            // A knote, for reads only.
            let kq = event::Kqueue::new(Box::new(NoWake));
            kq.register(&kev(EVFILT_READ), &One(Arc::clone(&d))).unwrap();
            assert_eq!(kq.register(&kev(EVFILT_WRITE), &One(Arc::clone(&d))), Err(Errno::EINVAL));
            assert_eq!(kq.pending(), 0);
            m.notify("KTEST", "devctl", "two", Some("a=1"));
            m.notify("KTEST", "devctl", "three", None);
            assert_eq!(d.poll(POLLIN | POLLRDNORM, None), POLLIN | POLLRDNORM);
            assert_eq!(d.poll(abi::event::POLLOUT, None), 0);
            assert_eq!(kq.pending(), 1);
            let mut out = [Kevent::default(); 2];
            assert_eq!(kq.collect(&mut None, &mut out), 1);
            assert_eq!((out[0].filter, out[0].data), (EVFILT_READ, 2));
            // A short read loses the rest of its line.
            assert_eq!(read(&d, &s, 8, true).unwrap(), "!system=");
            assert_eq!(read(&d, &s, 256, true).unwrap(), "!system=KTEST subsystem=devctl type=three\n");
            // A blocked reader wakes for the next event.
            let t = sched::spawn("devctl-ev", sched::Priority::KERNEL, |s| {
                crate::time::sleep_ns(s, 20_000_000);
                bus::manager().notify("KTEST", "devctl", "later", None);
            })
            .unwrap();
            assert_eq!(read(&d, &s, 256, false).unwrap(), "!system=KTEST subsystem=devctl type=later\n");
            t.join(&s);
            // devctl's requests; the rest are not its.
            let mut arg = [0u8; 4];
            assert_eq!(d.ioctl(&s, FIONREAD, &mut arg), Err(Errno::ENOTTY));
            assert_eq!(d.ioctl(&s, TIOCSPGRP, &mut arg), Err(Errno::ENOTTY));
            assert_eq!(d.ioctl(&s, FIOGETOWN, &mut arg), Ok(()));
            assert_eq!(i32::from_ne_bytes(arg), 0);
            assert_eq!(d.ioctl(&s, FIONBIO, &mut 1i32.to_ne_bytes()), Ok(()));
            kq.close();
            drop(d);
            // Closed, it opens again.
            drop(open(&s, b"devctl").unwrap());
            // Only turning the queue off may be asked once up.
            assert_eq!(m.set_devctl_queue(5), Err(Errno::EINVAL));
            assert_eq!(m.devctl_queue(), bus::DEVCTL_DEFAULT_QUEUE);
            let _ = m.take_events();
        }
    }

    /// A `struct devreq` naming `name`.
    fn devreq(name: &str, flags: i32) -> [u8; size_of::<Devreq>()] {
        let mut r = [0u8; size_of::<Devreq>()];
        r[..name.len()].copy_from_slice(name.as_bytes());
        r[offset_of!(Devreq, dr_flags)..][..4].copy_from_slice(&flags.to_ne_bytes());
        r
    }

    ktest! {
        fn devctl2_detaches_and_attaches_a_device() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str, flags: i32| d2.ioctl(&s, req, &mut devreq(name, flags));
            let (transport, rnd) =
                crate::devices::find_named(m, &s, crate::devices::nexus(), "vtrnd0").expect("vtrnd0");
            let tname = m.nameunit(transport, &s).unwrap();
            let _ = m.take_events();
            // Names, and what is not a request.
            assert_eq!(ask(DEV_ATTACH, "nosuch0", 0), Err(Errno::ENOENT));
            let mut long = [b'x'; size_of::<Devreq>()];
            assert_eq!(d2.ioctl(&s, DEV_ATTACH, &mut long), Err(Errno::EINVAL));
            assert_eq!(d2.ioctl(&s, abi::ioctl::FIONREAD, &mut [0; 4]), Err(Errno::ENOTTY));
            assert_eq!(m.lookup("vtrnd0", &s), Some(rnd));
            // The path from the root down.
            let path = m.device_path(rnd, BUS_LOCATOR_FREEBSD, &s).unwrap();
            assert!(path.starts_with("/nexus0/") && path.ends_with(&format!("/{tname}/vtrnd0")), "{path}");
            assert_eq!(m.device_path(m.root(), BUS_LOCATOR_UEFI, &s).as_deref(), Ok("/"));
            assert_eq!(m.device_path(rnd, BUS_LOCATOR_UEFI, &s), Err(Errno::EIO));
            // What a bus without it answers.
            assert_eq!(ask(DEV_ATTACH, "vtrnd0", 0), Err(Errno::EBUSY));
            assert_eq!(ask(DEV_SUSPEND, "root0", 0), Err(Errno::EINVAL));
            assert_eq!(ask(DEV_RESUME, "vtrnd0", 0), Err(Errno::EINVAL));
            assert_eq!(ask(DEV_RESCAN, "vtrnd0", 0), Err(Errno::ENODEV));
            assert_eq!(ask(DEV_RESET, "vtrnd0", 2), Err(Errno::EINVAL));
            // Its bus resets nothing.
            assert_eq!(ask(DEV_RESET, "vtrnd0", 0), Err(Errno::ENXIO));
            assert_eq!(ask(DEV_DELETE, "vtrnd0", 0), Err(Errno::EBUSY));
            assert_eq!(ask(DEV_DELETE, &tname, 0), Err(Errno::EBUSY));
            assert_eq!(ask(DEV_DELETE, "root0", DEVF_FORCE_DELETE), Err(Errno::EINVAL));
            assert_eq!(ask(DEV_DETACH, "nexus0", DEVF_FORCE_DETACH), Err(Errno::ENXIO));
            assert_eq!(ask(DEV_FREEZE, "", 0), Ok(()));
            assert_eq!(ask(DEV_FREEZE, "", 0), Err(Errno::EBUSY));
            assert_eq!(ask(DEV_THAW, "", 0), Ok(()));
            assert_eq!(ask(DEV_THAW, "", 0), Err(Errno::EBUSY));
            // The bus's own name for the transport outlives its driver's.
            let selector = match m.ident(transport, &s) {
                Some(bus::Ident::Pci(_, a, _)) => format!("pci{}:{}:{}:{}", a.domain, a.bus, a.slot, a.function),
                other => panic!("vtrnd0's transport is {other:?}"),
            };
            assert_eq!(m.lookup(&selector, &s), Some(transport));
            // Detach, and the events devd sees.
            assert_eq!(ask(DEV_DETACH, &tname, 0), Ok(()));
            assert_eq!(m.state(transport, &s), Some(bus::NodeState::NotPresent));
            let events = m.take_events();
            assert!(events.iter().any(|e| e.starts_with("-vtrnd0 at ")), "{events:?}");
            assert!(events.iter().any(|e| e.starts_with(&format!("-{tname} at "))), "{events:?}");
            assert_eq!(ask(DEV_DETACH, &selector, 0), Err(Errno::ENXIO));
            assert_eq!(ask(DEV_ATTACH, &tname, 0), Err(Errno::ENOENT));
            // Attach by the selector: the same transport, a working vtrnd0.
            assert_eq!(ask(DEV_ATTACH, &selector, 0), Ok(()));
            m.wait_idle(&s);
            assert_eq!(m.state(transport, &s), Some(bus::NodeState::Attached));
            let events = m.take_events();
            assert!(events.iter().any(|e| e.starts_with("+vtrnd0 at ")), "{events:?}");
            let mut buf = [0u8; 32];
            assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            // Disabled, it keeps its name and does not attach.
            let tname = m.nameunit(transport, &s).unwrap();
            assert_eq!(ask(DEV_DISABLE, &tname, 0), Ok(()));
            assert!(m.is_disabled(transport, &s));
            assert_eq!(m.nameunit(transport, &s).as_deref(), Some(tname.as_str()));
            assert_eq!(ask(DEV_DISABLE, &tname, 0), Err(Errno::ENXIO));
            assert_eq!(ask(DEV_ATTACH, &tname, 0), Err(Errno::ENXIO));
            assert_eq!(ask(DEV_ENABLE, &tname, 0), Ok(()));
            m.wait_idle(&s);
            assert_eq!(ask(DEV_ENABLE, &selector, 0), Err(Errno::EBUSY));
            assert_eq!(m.state(transport, &s), Some(bus::NodeState::Attached));
            assert!(crate::devices::find_named(m, &s, crate::devices::nexus(), "vtrnd0").is_some());
            assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            let _ = m.take_events();
        }
    }

    ktest! {
        /// `devctl suspend` of a transport takes what is on it along, and
        /// `devctl resume` brings both back; a detach does so by itself.
        fn devctl_suspend_and_resume() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            let find = |name: &str| crate::devices::find_named(m, &s, crate::devices::nexus(), name);
            let mut buf = [0u8; 32];
            let (transport, rnd) = find("vtrnd0").expect("vtrnd0");
            let tname = m.nameunit(transport, &s).unwrap();
            for _ in 0..2 {
                assert_eq!(ask(DEV_SUSPEND, &tname), Ok(()));
                assert!(m.is_suspended(transport, &s) && m.is_suspended(rnd, &s));
                assert_eq!(ask(DEV_SUSPEND, &tname), Err(Errno::EBUSY));
                // Its parent is suspended.
                assert_eq!(ask(DEV_RESUME, "vtrnd0"), Err(Errno::EBUSY));
                assert_eq!(virtio_random::read(&s, &mut buf), Some(0));
                assert_eq!(ask(DEV_RESUME, &tname), Ok(()));
                assert!(!m.is_suspended(transport, &s) && !m.is_suspended(rnd, &s));
                assert_eq!(ask(DEV_RESUME, &tname), Err(Errno::EINVAL));
                assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            }
            // The child by itself, its parent awake.
            assert_eq!(ask(DEV_SUSPEND, "vtrnd0"), Ok(()));
            assert!(!m.is_suspended(transport, &s));
            assert_eq!(ask(DEV_RESUME, "vtrnd0"), Ok(()));
            assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            // The bus with all on it, whose functions keep their registers.
            let parent = m.nameunit(m.parent(transport, &s).unwrap(), &s).unwrap();
            let kept = || {
                let e = pci::user::snapshot().1.into_iter().find(|e| e.id == transport).unwrap();
                let read = |r| pci::user::read_config(&e.child, r, pci::config::Width::Dword);
                [0, 4, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x3c].map(read)
            };
            let before = kept();
            assert_eq!(ask(DEV_SUSPEND, &parent), Ok(()), "{parent}");
            assert_eq!(ask(DEV_RESUME, &parent), Ok(()), "{parent}");
            assert_eq!(kept(), before);
            assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            // Detached while suspended, and back.
            assert_eq!(ask(DEV_SUSPEND, &tname), Ok(()));
            assert_eq!(ask(DEV_DETACH, &tname), Ok(()));
            let e = pci::user::snapshot().1.into_iter().find(|e| e.id == transport).unwrap();
            let a = e.child.function.addr;
            assert_eq!(ask(DEV_ATTACH, &format!("pci{}:{}:{}:{}", a.domain, a.bus, a.slot, a.function)), Ok(()));
            m.wait_idle(&s);
            assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            // Every device of these there is, its disk read before, across
            // and after.
            let mut seen = 0;
            for name in ["vtblk0", "vtnet0", "nvme0", "ahci0", "hdac0", "igc0", "re0", "bge0"] {
                if find(name).is_none() {
                    continue;
                }
                seen += 1;
                assert_eq!(ask(DEV_SUSPEND, name), Ok(()), "{name}");
                assert!(m.is_suspended(find(name).unwrap().1, &s));
                assert_eq!(ask(DEV_RESUME, name), Ok(()), "{name}");
                kprintln!("ktest: {name} suspended and resumed");
            }
            assert!(seen > 0);
            let _ = m.take_events();
        }
    }

    ktest! {
        /// A disk's requests sent while it is suspended wait, and are done
        /// once it is back.
        fn suspended_disks_hold_requests() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            for (dev, disk) in [("vtblk0", "vtbd0"), ("nvme0", "nda0"), ("ahci0", "ada0")] {
                let Some(d) = storage::find(disk) else { continue };
                if crate::devices::find_named(m, &s, crate::devices::nexus(), dev).is_none() {
                    continue;
                }
                let parts: [(u64, usize); 32] = core::array::from_fn(|i| (i as u64 * 4096, 4096));
                let want = d.read_parts(&s, &parts).unwrap();
                for _ in 0..3 {
                    assert_eq!(ask(DEV_SUSPEND, dev), Ok(()), "{dev}");
                    let pending = d.start_read_parts(&s, &parts);
                    m.sleep_ms(&s, 20);
                    assert_eq!(ask(DEV_RESUME, dev), Ok(()), "{dev}");
                    let got = d.finish_reads(&s, pending).unwrap();
                    assert!(got == want, "{dev}");
                }
                kprintln!("ktest: {disk} held its requests");
            }
        }
    }

    ktest! {
        /// What waits for a disk whose controller does not come back from a
        /// suspend fails, and nothing more is asked of it until its driver
        /// has detached and attached.
        fn lost_disks_fail_their_requests() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            // Not `vtbd0`: the ESP on it is mounted.
            let listed = || (storage::devstat::all().len() - 8) / abi::devstat::SIZE;
            for (dev, disk) in [("vtblk1", "vtbd1"), ("nvme0", "nda0"), ("ahci0", "ada0")] {
                let Some(d) = storage::find(disk) else { continue };
                let Some((parent, id)) =
                    crate::devices::find_named(m, &s, crate::devices::nexus(), dev)
                else {
                    continue;
                };
                // The PCI function: virtio's is the transport's.
                let at = if dev == "vtblk1" { parent } else { id };
                let name = m.nameunit(at, &s).unwrap();
                let parts: [(u64, usize); 32] = core::array::from_fn(|i| (i as u64 * 4096, 4096));
                let want = d.read_parts(&s, &parts).unwrap();
                assert_eq!(ask(DEV_SUSPEND, &name), Ok(()), "{name}");
                let pending = d.start_read_parts(&s, &parts);
                pci::fault::lose_next_resume();
                assert_eq!(ask(DEV_RESUME, &name), Err(Errno::ENXIO), "{name}");
                assert!(d.finish_reads(&s, pending).is_err(), "{name}");
                assert!(d.read_parts(&s, &parts).is_err(), "{name}");
                assert_eq!(ask(DEV_SUSPEND, &name), Err(Errno::ENXIO), "{name}");
                assert_eq!(ask(DEV_RESET, &name), Err(if dev == "nvme0" {
                    Errno::ENXIO
                } else {
                    Errno::EOPNOTSUPP
                }), "{name}");
                drop(d);
                // Without a driver it has no name but its place.
                let Some(bus::Ident::Pci(_, a, _)) = m.ident(at, &s) else {
                    panic!("{name} is not a PCI function");
                };
                let place = format!("pci{}:{}:{}:{}", a.domain, a.bus, a.slot, a.function);
                assert_eq!(ask(DEV_DETACH, &place), Ok(()), "{name}");
                assert_eq!(ask(DEV_ATTACH, &place), Ok(()), "{name}");
                m.wait_idle(&s);
                let mut back = None;
                for _ in 0..100 {
                    back = storage::find(disk);
                    if back.is_some() {
                        break;
                    }
                    m.sleep_ms(&s, 50);
                }
                let got = back.expect(disk).read_parts(&s, &parts).unwrap();
                assert!(got == want, "{dev}");
                // Nothing holds the disk that went.
                assert_eq!(storage::devstat::num_devs() as usize, listed(), "{dev}");
                kprintln!("ktest: {disk} was lost and is back");
            }
            let _ = m.take_events();
        }
    }

    ktest! {
        /// A USB controller's devices are taken for unplugged when it is
        /// suspended, and found again when it resumes.
        fn suspended_usb_controller_finds_its_devices_again() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            let find = |name: &str| crate::devices::find_named(m, &s, crate::devices::nexus(), name);
            let Some((_, xhci)) = find("xhci0") else {
                kprintln!("ktest: no xhci0 on this machine");
                return;
            };
            // What is attached below it.
            let below = || {
                m.wait_idle(&s);
                let (mut names, mut todo) = (alloc::vec::Vec::new(), alloc::vec![xhci]);
                while let Some(id) = todo.pop() {
                    if m.state(id, &s) == Some(bus::NodeState::Attached) {
                        names.extend(m.nameunit(id, &s));
                    }
                    todo.extend(m.children(id, &s));
                }
                names.sort();
                names
            };
            let before = below();
            assert!(before.len() > 2, "{before:?}");
            // It has no suspended state of its own.
            assert_eq!(ask(DEV_SUSPEND, "usbus0"), Err(Errno::EOPNOTSUPP));
            for _ in 0..3 {
                assert_eq!(ask(DEV_SUSPEND, "xhci0"), Ok(()));
                assert!(m.is_suspended(xhci, &s));
                assert_eq!(below(), ["xhci0"]);
                assert_eq!(ask(DEV_RESUME, "xhci0"), Ok(()));
                for _ in 0..200 {
                    if below() == before {
                        break;
                    }
                    m.sleep_ms(&s, 50);
                }
                assert_eq!(below(), before);
            }
            kprintln!("ktest: xhci0 has its {} devices again", before.len());
            let _ = m.take_events();
        }
    }

    ktest! {
        /// `devctl reset` leaves the drivers attached: a disk under constant
        /// writes and reads loses nothing over resets of its function, and of
        /// the bus behind its port.
        fn devctl_reset_under_load() {
            use alloc::sync::Arc;
            use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
            const BLOCK: usize = 16384;
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            let find = |name: &str| crate::devices::find_named(m, &s, crate::devices::nexus(), name);
            for (dev, disk) in [("nvme0", "nda0"), ("ahci0", "ada0"), ("vtblk0", "vtbd0")] {
                let (Some(d), Some((above, id))) = (storage::find(disk), find(dev)) else {
                    continue;
                };
                let quit = Arc::new(AtomicBool::new(false));
                // Each writes its own blocks at the disk's end what they held,
                // and a pattern of its own between.
                let blocks = d.sectors() * u64::from(d.sector_size()) / BLOCK as u64;
                let threads: alloc::vec::Vec<_> = (0..4u8)
                    .map(|n| {
                        let (d, quit) = (Arc::clone(&d), Arc::clone(&quit));
                        let rounds = Arc::new(AtomicU32::new(0));
                        let count = Arc::clone(&rounds);
                        let t = sched::spawn("ktest-io", sched::Priority::KERNEL, move |s| {
                            let at = (blocks - 1 - u64::from(n)) * BLOCK as u64;
                            let old = d.read(s, at, BLOCK).unwrap();
                            let mut i = 0u8;
                            while !quit.load(Ordering::Acquire) {
                                i = i.wrapping_add(1);
                                let new = alloc::vec![i ^ n << 6; BLOCK];
                                d.write(s, at, &new).unwrap();
                                assert!(d.read(s, at, BLOCK).unwrap() == new, "{n}: {i}");
                                count.fetch_add(1, Ordering::AcqRel);
                            }
                            d.write(s, at, &old).unwrap();
                        })
                        .unwrap();
                        (t, rounds)
                    })
                    .collect();
                // The function, by its driver's or its transport's name; then
                // the bus it is on, where that is behind a port.
                let function = if dev.starts_with("vt") { above } else { id };
                let mut names = alloc::vec![m.nameunit(function, &s).unwrap()];
                let bus = m.nameunit(m.parent(function, &s).unwrap(), &s).unwrap();
                match ask(DEV_RESET, &bus) {
                    Ok(()) => names.push(bus),
                    // Not behind a port, or something on it stays awake.
                    Err(e) => assert!(matches!(e, Errno::ENXIO | Errno::EOPNOTSUPP), "{bus}: {e:?}"),
                }
                let mut resets = 0;
                for name in names {
                    match ask(DEV_RESET, &name) {
                        Ok(()) => {}
                        // QEMU's controller has no reset.
                        Err(Errno::EOPNOTSUPP) => {
                            kprintln!("ktest: {name} has no reset");
                            continue;
                        }
                        e => panic!("{name}: {e:?}"),
                    }
                    for _ in 0..8 {
                        let before: alloc::vec::Vec<u32> =
                            threads.iter().map(|t| t.1.load(Ordering::Acquire)).collect();
                        assert_eq!(ask(DEV_RESET, &name), Ok(()), "{name}");
                        assert!(m.state(id, &s) == Some(bus::NodeState::Attached));
                        // Each goes on.
                        for ((_, now), was) in threads.iter().zip(before) {
                            for _ in 0..1000 {
                                if now.load(Ordering::Acquire) > was {
                                    break;
                                }
                                m.sleep_ms(&s, 5);
                            }
                            assert!(now.load(Ordering::Acquire) > was, "{name}: a writer hangs");
                        }
                        resets += 1;
                    }
                }
                quit.store(true, Ordering::Release);
                for (t, _) in threads {
                    t.join(&s);
                }
                kprintln!("ktest: {disk} went on over {resets} resets");
            }
        }
    }

    ktest! {
        /// `devctl reset -d` of a function, and of the bus behind a port with
        /// all below it: each detaches, is reset, and works again.
        fn devctl_reset_with_detach() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str, flags: i32| d2.ioctl(&s, req, &mut devreq(name, flags));
            let find = || crate::devices::find_named(m, &s, crate::devices::nexus(), "vtrnd0").expect("vtrnd0");
            let (transport, _) = find();
            let parent = m.parent(transport, &s).unwrap();
            let bus_name = m.nameunit(parent, &s).unwrap();
            // What of a function's registers a reset must not lose.
            let kept = || {
                let e = pci::user::snapshot().1.into_iter().find(|e| e.id == find().0).unwrap();
                let read = |r| pci::user::read_config(&e.child, r, pci::config::Width::Dword);
                [0, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x3c].map(read)
            };
            let before = kept();
            for (name, twice) in [(None, true), (Some(&bus_name), true)] {
                for _ in 0..1 + usize::from(twice) {
                    let name = name.cloned().unwrap_or_else(|| m.nameunit(find().0, &s).unwrap());
                    let _ = m.take_events();
                    assert_eq!(ask(DEV_RESET, &name, DEVF_RESET_DETACH), Ok(()), "{name}");
                    m.wait_idle(&s);
                    let events = m.take_events();
                    assert!(events.iter().any(|e| e.starts_with("-vtrnd0 at ")), "{events:?}");
                    assert!(events.iter().any(|e| e.starts_with("+vtrnd0 at ")), "{events:?}");
                    assert_eq!(kept(), before, "{name}");
                    let mut buf = [0u8; 32];
                    assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
                }
            }
            // The same with the driver suspended instead.
            for _ in 0..3 {
                for name in [&bus_name, &m.nameunit(find().0, &s).unwrap()] {
                    let _ = m.take_events();
                    assert_eq!(ask(DEV_RESET, name, 0), Ok(()), "{name}");
                    let events = m.take_events();
                    assert!(!events.iter().any(|e| e.contains("vtrnd0 at ")), "{events:?}");
                    assert_eq!(kept(), before, "{name}");
                    let mut buf = [0u8; 32];
                    assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
                }
            }
            // A bus that is not behind a port, and a device whose bus resets nothing.
            let root = m.parent(m.parent(parent, &s).unwrap(), &s).unwrap();
            let root = m.nameunit(root, &s).unwrap();
            assert_eq!(ask(DEV_RESET, &root, DEVF_RESET_DETACH), Err(Errno::ENXIO), "{root}");
            assert_eq!(ask(DEV_RESET, "vtrnd0", DEVF_RESET_DETACH), Err(Errno::ENXIO));
            // The NVMe controller, with its disk.
            if crate::devices::find_named(m, &s, crate::devices::nexus(), "nvme0").is_some() {
                assert_eq!(ask(DEV_RESET, "nvme0", DEVF_RESET_DETACH), Ok(()));
                m.wait_idle(&s);
                assert!(crate::devices::find_named(m, &s, crate::devices::nexus(), "nvme0").is_some());
            } else {
                kprintln!("ktest: no nvme0 on this machine");
            }
            let _ = m.take_events();
        }
    }

    ktest! {
        /// A PCI function deleted from the tree and `/dev/pci` comes back,
        /// and works, once its bus is scanned again; the bus's other
        /// functions stay as they are, as they do for a second scan.
        fn devctl_rescan_finds_a_deleted_function() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str, flags: i32| d2.ioctl(&s, req, &mut devreq(name, flags));
            let (transport, _) =
                crate::devices::find_named(m, &s, crate::devices::nexus(), "vtrnd0").expect("vtrnd0");
            let Some(bus::Ident::Pci(_, at, _)) = m.ident(transport, &s) else {
                panic!("vtrnd0 is not on PCI");
            };
            let selector = format!("pci{}:{}:{}:{}", at.domain, at.bus, at.slot, at.function);
            let parent = m.parent(transport, &s).unwrap();
            let bus_name = m.nameunit(parent, &s).unwrap();
            let listed = || pci::user::snapshot().1.iter().filter(|e| e.child.function.addr == at).count();
            let others = || {
                let mut c = m.children(parent, &s);
                c.retain(|&c| m.lookup(&selector, &s) != Some(c));
                c.into_iter().map(|c| (c, m.state(c, &s))).collect::<alloc::vec::Vec<_>>()
            };
            let before = others();
            assert_eq!(listed(), 1);
            // Nothing changed: nothing changes.
            assert_eq!(ask(DEV_RESCAN, &bus_name, 0), Ok(()));
            assert_eq!(m.state(transport, &s), Some(bus::NodeState::Attached));
            for _ in 0..3 {
                assert_eq!(ask(DEV_DELETE, &selector, DEVF_FORCE_DELETE), Ok(()));
                assert_eq!(m.lookup(&selector, &s), None);
                assert_eq!(listed(), 0);
                assert_eq!(others(), before);
                assert_eq!(ask(DEV_RESCAN, &bus_name, 0), Ok(()));
                m.wait_idle(&s);
                assert_eq!((listed(), others()), (1, before.clone()));
                let back = m.lookup(&selector, &s).expect("the function again");
                assert_eq!(m.state(back, &s), Some(bus::NodeState::Attached));
                assert!(crate::devices::find_named(m, &s, crate::devices::nexus(), "vtrnd0").is_some());
                let mut buf = [0u8; 32];
                assert_eq!(virtio_random::read(&s, &mut buf), Some(32));
            }
            let _ = m.take_events();
        }
    }

    ktest! {
        /// A child added by name keeps the name while detached, so it can
        /// be attached by it again, and what its driver added elsewhere in
        /// the tree goes and comes back with it, once.
        fn devctl_detached_named_child_keeps_its_name() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            let served = || {
                m.wait_idle(&s);
                m.snapshot(&s).iter().filter(|n| n.2.starts_with("ktserved")).count()
            };
            let nodes = || m.snapshot(&s).len();
            let before = nodes();
            let id = m.add_child(&s, m.root(), bus::Ident::Nexus("ktserving"), None, alloc::vec![], &[]);
            assert_eq!(served(), 1);
            assert_eq!(nodes(), before + 2);
            for _ in 0..2 {
                assert_eq!(ask(DEV_DETACH, "ktserving7"), Ok(()));
                assert_eq!(served(), 0);
                assert_eq!(nodes(), before + 1, "what it added is gone");
                assert_eq!(ask(DEV_DETACH, "ktserving7"), Err(Errno::ENXIO));
                assert_eq!(m.lookup("ktserving7", &s), Some(id));
                assert_eq!(m.lookup("ktserving0", &s), None);
                assert_eq!(ask(DEV_ATTACH, "ktserving7"), Ok(()));
                assert_eq!(served(), 1);
            }
            m.delete_child(id, bus::DetachReason::Gone, &s);
            assert_eq!(nodes(), before);
            assert_eq!(ask(DEV_ATTACH, "ktserving7"), Err(Errno::ENOENT));
            let _ = m.take_events();
        }
    }

    ktest! {
        /// Children added by name whose units were only the lowest free
        /// keep them too: each comes back as itself, in any order.
        fn devctl_detached_named_children_keep_their_units() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str| d2.ioctl(&s, req, &mut devreq(name, 0));
            let add = || {
                let id = m.add_child(&s, m.root(), bus::Ident::Nexus("ktserved"), None, alloc::vec![], &[]);
                m.wait_idle(&s);
                (id, m.nameunit(id, &s).unwrap())
            };
            let (a, b) = (add(), add());
            assert_ne!(a.1, b.1);
            for _ in 0..2 {
                for (_, name) in [&a, &b] {
                    assert_eq!(ask(DEV_DETACH, name), Ok(()));
                }
                for (id, name) in [&b, &a] {
                    assert_eq!(m.lookup(name, &s), Some(*id));
                    assert_eq!(ask(DEV_ATTACH, name), Ok(()));
                    assert_eq!(m.nameunit(*id, &s).as_ref(), Some(name));
                }
            }
            for (id, _) in [&a, &b] {
                m.delete_child(*id, bus::DetachReason::Gone, &s);
            }
            assert_eq!(ask(DEV_ATTACH, &a.1), Err(Errno::ENOENT));
            let _ = m.take_events();
        }
    }

    ktest! {
        /// An attach of the NVMe controller that fails after the
        /// controller was enabled leaves it unable to master the bus before
        /// the queues it was given are freed, whether the driver turned it
        /// off (FreeBSD's `nvme_ctrlr_fail` and `nvme_ctrlr_disable`) or
        /// forgot to, and the next attach works.
        fn nvme_failed_attach_turns_the_controller_off() {
            let s = cx();
            let m = bus::manager();
            let d2 = open(&s, b"devctl2").unwrap();
            let ask = |req: u32, name: &str, flags: i32| d2.ioctl(&s, req, &mut devreq(name, flags));
            let Some((_, nvme0)) = crate::devices::find_named(m, &s, crate::devices::nexus(), "nvme0")
            else {
                kprintln!("ktest: no nvme0 on this machine");
                return;
            };
            let selector = match m.ident(nvme0, &s) {
                Some(bus::Ident::Pci(_, a, _)) => format!("pci{}:{}:{}:{}", a.domain, a.bus, a.slot, a.function),
                other => panic!("nvme0 is {other:?}"),
            };
            if ask(DEV_DETACH, "nvme0", 0).is_err() {
                kprintln!("ktest: nvme0 is in use and does not detach");
                return;
            }
            assert_eq!(m.state(nvme0, &s), Some(bus::NodeState::NotPresent));
            let command = || {
                let (_, list) = pci::user::snapshot();
                let e = list.iter().find(|e| e.id == nvme0).expect("a PCI function");
                pci::user::read_config(&e.child, 4, pci::config::Width::Word)
            };
            let quarantined = vm::dma::quarantined_bytes();
            for how in [nvme::fault::FailAttach::TurnedOff, nvme::fault::FailAttach::LeftOn] {
                nvme::fault::fail_next_attach(how);
                let _ = ask(DEV_ATTACH, &selector, 0);
                m.wait_idle(&s);
                assert_ne!(m.state(nvme0, &s), Some(bus::NodeState::Attached));
                let off = nvme::fault::gave_up().is_some_and(|cc| cc & 1 == 0);
                assert_eq!(off, how == nvme::fault::FailAttach::TurnedOff, "{how:?}");
                let c = command();
                assert_eq!(c & 4, 0, "{how:?}: the function can still master the bus: command {c:#x}");
            }
            assert_eq!(vm::dma::quarantined_bytes(), quarantined);
            // And again, without the fault.
            let _ = ask(DEV_ATTACH, &selector, 0);
            m.wait_idle(&s);
            assert_eq!(m.state(nvme0, &s), Some(bus::NodeState::Attached));
            assert!(crate::devices::find_named(m, &s, crate::devices::nexus(), "nvme0").is_some());
            let _ = m.take_events();
        }
    }
}
