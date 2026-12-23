// SPDX-License-Identifier: BSD-2-Clause
//! What loading and unloading `pf.ko` does (`pf_load`, `pf_unload`), and its
//! control device.
//!
//! Behavior reference: sys/netpfil/pf/pf_ioctl.c.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use bus::DevNode;
use net::Vnet;
use net::genl::{self, Registration};
use pf_engine::{Host, MAX_COUNT, Stacks, User};
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use sysctl::{Number, Tree, Value};
use vfs::{CharDevice, Uio};

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs), and both are
// of one build. Those declared safe are sound for any caller: they touch what they are lent,
// return what the caller then owns, or lend the sysctl tree under its lock.
unsafe extern "Rust" {
    safe fn abyss_random_fill(to: &mut [u8]) -> bool;
    safe fn abyss_curvnet() -> Arc<Vnet>;
    safe fn abyss_securelevel_gt(level: i32) -> bool;
    safe fn abyss_getenv(name: &[u8]) -> Option<Vec<u8>>;
    safe fn abyss_with_sysctls(s: &Sleepable, f: &mut dyn FnMut(&mut Tree));
    fn abyss_copyin(from: u64, to: *mut u8, len: usize) -> bool;
    fn abyss_copyout(from: *const u8, to: u64, len: usize) -> bool;
}

fn random() -> u32 {
    let mut b = [0; 4];
    // Before the generator is seeded, 0: `set hostid` can name one.
    let _ = abyss_random_fill(&mut b);
    u32::from_ne_bytes(b)
}

/// What a load made, for the unload.
struct Loaded {
    stacks: Arc<Stacks>,
    family: Registration,
    node: DevNode,
}

/// The purge thread: that it is to end, that it has, and where it sleeps.
static STOP: AtomicBool = AtomicBool::new(false);
static ENDED: AtomicBool = AtomicBool::new(true);
static IDLE: WaitQueue = WaitQueue::new();

/// That there are answers to send.
static ANSWERS: AtomicBool = AtomicBool::new(false);

/// A filter has something to send. From the packet path: it only wakes.
fn kick() {
    if !ANSWERS.swap(true, Ordering::AcqRel) {
        IDLE.wake_all();
    }
}

/// Where those wait who want to change rules or tables, of any stack, while
/// another does.
static TURNS: WaitQueue = WaitQueue::new();

fn wait(done: &mut dyn FnMut() -> bool) {
    // SAFETY: only requests wait, in threads that may sleep, holding no spin lock and in no
    // epoch: those of `/dev/pf` in its ioctl, and a netlink socket's in its write, read or poll
    // (kernel/src/net/netlink.rs, `Nl::run`), of a system call or of a thread that does
    // asynchronous transfers. The purge thread takes a turn only if it is free.
    let s = unsafe { Sleepable::assume() };
    sched::wait_for(&s, &TURNS, done, None, false);
}

/// The uptime in milliseconds.
fn clock() -> u64 {
    sched::now_ns() / 1_000_000
}

fn wake() {
    TURNS.wake_all();
}

/// `pf_purge_thread` and `pf_intr`: sends the filters' answers, and forgets
/// what has expired, a part of the tables every tenth of a second.
fn purge(s: &Sleepable, stacks: &Stacks) {
    const TENTH: u64 = 100_000_000;
    let mut next = sched::now_ns() + TENTH;
    while !STOP.load(Ordering::Acquire) {
        let mut due = || STOP.load(Ordering::Acquire) || ANSWERS.load(Ordering::Acquire);
        let wait = next.saturating_sub(sched::now_ns());
        if wait != 0 {
            sched::wait_for(s, &IDLE, &mut due, Some(wait), false);
        }
        if ANSWERS.swap(false, Ordering::AcqRel) {
            stacks.answer();
        }
        if sched::now_ns() >= next {
            stacks.purge();
            next = sched::now_ns() + TENTH;
        }
    }
}

/// `net.pf.request_maxcount`, first as the loader has it.
fn add_settings(s: &Sleepable) {
    // Relaxed: a setting by itself.
    let set = |n: u64| MAX_COUNT.store(usize::try_from(n).unwrap_or(usize::MAX), Ordering::Relaxed);
    let told = abyss_getenv(b"net.pf.request_maxcount");
    if let Some(n) = told.and_then(|v| core::str::from_utf8(&v).ok()?.trim().parse().ok()) {
        set(n);
    }
    abyss_with_sysctls(s, &mut |t| {
        let Some(net) = t.child(t.root(), "net") else {
            return;
        };
        if let Ok(pf) = t.add_node(net, Number::Auto, "pf", "pf(4)") {
            let _ = t.add_writable(
                pf,
                Number::Auto,
                "request_maxcount",
                "Maximum number of tables, addresses, ... in a single ioctl() call",
                0,
                Value::Ulong(Box::new(|| MAX_COUNT.load(Ordering::Relaxed) as u64)),
                Arc::new(move |b: &[u8]| {
                    let b = b.first_chunk::<8>().ok_or(Errno::EINVAL)?;
                    set(u64::from_ne_bytes(*b));
                    Ok(())
                }),
            );
        }
    });
}

fn remove_settings(s: &Sleepable) {
    abyss_with_sysctls(s, &mut |t| {
        let net = t.child(t.root(), "net");
        if let Some(pf) = net.and_then(|n| t.child(n, "pf")) {
            t.remove(pf);
        }
    });
}

static LOADED: SpinLock<Option<Loaded>> = SpinLock::new(None);

pub(crate) fn load(s: &Sleepable) -> Result<(), Errno> {
    let stacks = Arc::new(Stacks::new(Host {
        random,
        kick,
        wait,
        wake,
        clock,
    }));
    let control = Arc::new(Control(Arc::clone(&stacks)));
    // `UID_ROOT`, `GID_WHEEL`, 0600.
    let node = DevNode::publish("pf", 0o600, 0, 0, control).ok_or(Errno::EEXIST)?;
    STOP.store(false, Ordering::Release);
    ENDED.store(false, Ordering::Release);
    let table = Arc::clone(&stacks);
    let thread = sched::spawn("pf purge", sched::Priority::KERNEL, move |s| {
        purge(s, &table);
        drop(table);
        ENDED.store(true, Ordering::Release);
    });
    if thread.is_err() {
        ENDED.store(true, Ordering::Release);
        node.revoke(s);
        return Err(Errno::ENOMEM);
    }
    let family = match genl::register(Arc::clone(&stacks) as Arc<dyn genl::Family>) {
        Ok(f) => f,
        Err(e) => {
            end_purge();
            node.revoke(s);
            return Err(e);
        }
    };
    add_settings(s);
    *LOADED.lock() = Some(Loaded {
        stacks,
        family,
        node,
    });
    Ok(())
}

/// Ends the purge thread and waits for it; the unload then waits until it is
/// off the module's code.
fn end_purge() {
    STOP.store(true, Ordering::Release);
    while !ENDED.load(Ordering::Acquire) {
        IDLE.wake_all();
        sched::yield_now();
    }
}

/// Nobody can ask for anything first, then the packets are let go by, then
/// nothing is left. It never refuses, as FreeBSD's does not.
pub(crate) fn unload(s: &Sleepable) -> Result<(), Errno> {
    let Some(l) = LOADED.lock().take() else {
        return Ok(());
    };
    remove_settings(s);
    let pause = &mut || sched::yield_now();
    l.node.revoke(s);
    l.family.withdraw(pause);
    end_purge();
    l.stacks.shut(pause);
    Ok(())
}

/// `/dev/pf`.
struct Control(Arc<Stacks>);

impl CharDevice for Control {
    fn ioctl_file(
        &self,
        _s: &Sleepable,
        request: u32,
        argument: &mut [u8],
        flags: u32,
    ) -> Result<usize, Errno> {
        let secure = abyss_securelevel_gt(2);
        self.0
            .ioctl(
                &abyss_curvnet(),
                request,
                argument,
                (flags, secure),
                &Caller,
            )
            .map(|()| 0)
    }

    fn read(
        &self,
        _s: &Sleepable,
        _uio: &mut dyn Uio,
        _offset: u64,
        _nonblock: bool,
    ) -> Result<usize, Errno> {
        Err(Errno::ENODEV)
    }
}

/// The calling process's memory.
struct Caller;

impl User for Caller {
    fn copy_in(&self, from: u64, to: &mut [u8]) -> Result<(), Errno> {
        // SAFETY: `to` is writable for its length and lent to this call alone; the kernel
        // checks the address.
        if unsafe { abyss_copyin(from, to.as_mut_ptr(), to.len()) } {
            Ok(())
        } else {
            Err(Errno::EFAULT)
        }
    }

    fn copy_out(&self, from: &[u8], to: u64) -> Result<(), Errno> {
        // SAFETY: `from` is readable for its length; the kernel checks the address.
        if unsafe { abyss_copyout(from.as_ptr(), to, from.len()) } {
            Ok(())
        } else {
            Err(Errno::EFAULT)
        }
    }
}
