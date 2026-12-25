// SPDX-License-Identifier: BSD-2-Clause
//! `if_wg`: the threads that seal, open and shake hands for `wg(4)`, and the
//! requests of `wg(8)`. The interface is in the [`wg`] crate.
//!
//! Behavior reference: sys/dev/wg/if_wg.c (`wg_ioctl`, `wgc_set`,
//! `wgc_get`, `wg_module_event_handler`).

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::net::{IFNAMSIZ, sio};
use net::Vnet;
use net::clone::Ctx;
use nv::NvList;
use sched::Sleepable;
use wg::device::Device;

use crate::cred::Priv;
use crate::fs::priv_check;
use crate::uaccess;

/// The most a request may say at once (FreeBSD takes up to 2 GiB, as far as
/// it has the memory).
const MAX_REQUEST: u64 = 64 << 20;
/// The timers are looked at no more often than this.
const TIMER_REST: u64 = 50_000_000;

static WORK: sched::WaitQueue = sched::WaitQueue::new();
static TIMER: sched::WaitQueue = sched::WaitQueue::new();
static TIMER_KICKED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

fn kick() {
    WORK.wake_one();
}

fn timer_kick() {
    TIMER_KICKED.store(true, Ordering::Release);
    TIMER.wake_one();
}

fn random(b: &mut [u8]) {
    // Keys come from here. `make` saw that there is a seed, and one stays.
    if crate::random::fill(b).is_err() {
        unreachable!("the random source is seeded");
    }
}

fn threads() -> usize {
    sched::online_cpus()
}

/// The threads, once.
fn start() {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    wg::work::set_hooks(wg::work::Hooks {
        now: crate::time::now_ns,
        realtime: super::realtime_ns,
        random,
        kick,
        timer_kick,
        threads,
    });
    net::clone::set_leaving(wg::conf::leaving);
    for _ in 0..threads() {
        let _ = sched::spawn("wg_tqg", sched::Priority::KERNEL, |s| {
            loop {
                WORK.wait_until(s, wg::work::is_work);
                while wg::work::work() {}
            }
        });
    }
    let _ = sched::spawn("wg_timer", sched::Priority::KERNEL, |s| {
        loop {
            let next = wg::timers::next();
            let now = crate::time::now_ns();
            if next > now {
                let wait = (next - now).min(60_000_000_000);
                let kicked = || TIMER_KICKED.swap(false, Ordering::Acquire);
                crate::time::wait_timeout(s, &TIMER, kicked, wait);
                continue;
            }
            wg::timers::run();
            crate::time::sleep_ns(s, TIMER_REST);
        }
    });
}

/// `wg_clone_create`, by the current thread.
fn make(vnet: &Arc<Vnet>, unit: i32, ctx: &Ctx) -> Result<String, Errno> {
    crate::random::fill(&mut [0; 1]).map_err(|_| Errno::EAGAIN)?;
    wg::conf::create(vnet, unit, ctx, crate::fs::inet::cred())
}

/// Whether `if_wg` is loaded.
pub(crate) fn loaded() -> bool {
    net::clone::is_wg_attached()
}

/// `wg_module_event_handler`: loads `if_wg`, or unloads it, and its
/// interfaces go. Returns whether it was loaded.
pub(crate) fn set_loaded(_: &Sleepable, on: bool) -> bool {
    if on {
        start();
        return net::clone::attach_wg(make);
    }
    let was = net::clone::detach_wg();
    for v in Vnet::all() {
        let names: alloc::vec::Vec<String> = {
            let n = v.net.lock();
            let of = n.ifaces.iter().filter(|i| i.dname == net::clone::WG);
            of.map(|i| i.name.clone()).collect()
        };
        for name in names {
            let _ = net::clone::destroy(&v, name.as_bytes());
        }
    }
    was
}

/// The device of the interface that request `arg` names.
fn device(arg: &[u8]) -> Result<Arc<Device>, Errno> {
    let vn = super::curvnet();
    let n = vn.net.lock();
    wg::conf::of(super::ioctl::ifp(&n, arg)?).ok_or(Errno::EINVAL)
}

fn long(arg: &[u8], at: usize) -> Result<u64, Errno> {
    let b = arg.get(at..at + 8).and_then(|b| b.try_into().ok());
    b.map(u64::from_ne_bytes).ok_or(Errno::EINVAL)
}

/// `wg_ioctl`'s own requests.
pub(crate) fn ioctl(req: u32, arg: &mut [u8]) -> Result<usize, Errno> {
    let d = device(arg)?;
    // `struct wg_data_io`: a name, a pointer and a size.
    const DATA: usize = IFNAMSIZ;
    const SIZE: usize = IFNAMSIZ + 8;
    match req {
        sio::SIOCSWG => {
            priv_check(Priv::NetWg)?;
            let (from, len) = (long(arg, DATA)?, long(arg, SIZE)?);
            if from == 0 || len == 0 {
                return Err(Errno::EFAULT);
            }
            if len > MAX_REQUEST {
                return Err(Errno::E2BIG);
            }
            let mut b = alloc::vec![0u8; usize::try_from(len).map_err(|_| Errno::E2BIG)?];
            let l = uaccess::copy_in(&mut b, from)
                .map_err(Errno::from)
                .and_then(|()| NvList::unpack(&b).map_err(|_| Errno::EBADMSG));
            // There may be keys in it.
            crypto::wipe(&mut b);
            d.set(&l?)?;
        }
        sio::SIOCGWG => {
            let mut b = d.get(priv_check(Priv::NetWg).is_ok()).pack();
            let (to, room) = (long(arg, DATA)?, long(arg, SIZE)?);
            let len = b.len() as u64;
            let r = if room == 0 {
                Ok(())
            } else if room < len {
                Err(Errno::ENOSPC)
            } else {
                uaccess::copy_out(to, &b).map_err(Errno::from)
            };
            crypto::wipe(&mut b);
            r?;
            arg[SIZE..SIZE + 8].copy_from_slice(&len.to_ne_bytes());
        }
        sio::SIOCGTUNFIB => arg[DATA..DATA + 4].copy_from_slice(&d.tunnel_fib().to_ne_bytes()),
        sio::SIOCSTUNFIB => {
            priv_check(Priv::NetWg)?;
            priv_check(Priv::NetSetiffib)?;
            let fib = arg.get(DATA..DATA + 4).and_then(|b| b.try_into().ok());
            d.set_tunnel_fib(u32::from_ne_bytes(fib.ok_or(Errno::EINVAL)?))?;
        }
        _ => return Err(Errno::ENOTTY),
    }
    Ok(0)
}
