// SPDX-License-Identifier: BSD-2-Clause
//! The core of the Direct Rendering Manager: `/dev/dri/card<N>`,
//! its open files, handles to graphics execution manager (GEM) buffers,
//! dumb buffers, events, and the ioctl dispatcher.
//!
//! The user interface is the Direct Rendering Manager's, as FreeBSD's
//! ports see it (`docs/graphics/overview.md` §2): FreeBSD's request encoding,
//! the Direct Rendering Manager's structure rules, Linux driver names. A driver implements [`DrmDriver`] and calls
//! [`register`]; the core does the rest. Display objects (the kernel
//! mode setting core) arrive in `kms`; fences, syncobj and dma-buf with M-G.2.
//!
//! Behavior reference: `sys/dev/drm2` and `drm-kmod`'s device interface,
//! as userland (libdrm) uses them; the MIT Direct Rendering Manager uapi headers.

#![no_std]
#![deny(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod atomic;
mod build;
pub mod card;
mod commit;
mod cursor;
pub mod dmabuf;
pub mod driver;
pub mod fence;
pub mod firmware;
pub mod gem;
mod ioctl;
pub mod kms;
mod kms_ioctl;
pub mod later;
mod live;
pub mod resv;
mod sw_sync;
pub mod sync_file;
pub mod syncobj;
#[cfg(test)]
mod tests;
mod vblank;

pub use build::{KmsBuilder, in_formats_blob};
pub use card::{
    Card, Open, cards, console_returned, panic_restore, register, retire_firmware_cards,
};
pub use dmabuf::DmaBuf;
pub use driver::{DriverInfo, DrmDriver, DumbLimits, IoctlCx};
pub use live::{Quiesce, quiesce, retired_cards};
pub use sync_file::SyncFile;
pub use syncobj::{Done, Fence, Signal, SyncObj};

use abi::errno::Errno;
use sync::Once;
use vm::object::PageOps;

/// The caller's memory, as the kernel's `copyin` and `copyout` reach it,
/// for the requests that carry pointers (`VERSION`).
pub trait UserMemory: Sync {
    /// Copies `dst.len()` bytes from user address `src`.
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno>;
    /// Copies `src` to user address `dst`.
    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno>;
    /// Maps `len` bytes of `object` from its page `page` into the caller's address space, shared,
    /// for reading and writing. The address.
    fn map(
        &self,
        s: &sched::Sleepable,
        object: alloc::sync::Arc<vm::object::Object>,
        page: u64,
        len: u64,
    ) -> Result<u64, Errno>;
}

/// A one-shot timer whose handler runs in thread context (the kernel's
/// softclock): the core times frames with it when a display controller
/// has no vertical blanking interrupt.
pub trait Ticker: Send + Sync {
    /// Runs `f(arg)` in `delay_ns` nanoseconds, replacing any arming not
    /// yet run.
    fn arm(&self, delay_ns: u64, f: fn(&sched::Sleepable, usize), arg: usize);
    /// Disarms it.
    fn cancel(&self);
}

/// Who made a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    pub pid: i32,
    /// Whether it holds the driver privilege (`PRIV_DRIVER`).
    pub superuser: bool,
}

/// [`Env::wait_timeout`].
pub type WaitTimeout =
    fn(&sched::Sleepable, &sched::WaitQueue, &mut dyn FnMut() -> bool, u64) -> bool;

/// [`Env::wait_interruptible`].
pub type WaitInterruptible = fn(
    &sched::Sleepable,
    &sched::WaitQueue,
    &mut dyn FnMut() -> bool,
    u64,
) -> Result<bool, sched::Interrupted>;

/// Sleeps on `q` until `cond` holds, `ns` nanoseconds have passed, or the thread gets a signal;
/// whether it holds. For drivers' requests.
///
/// # Errors
///
/// [`sched::Interrupted`] for the signal.
pub fn wait_interruptible(
    s: &sched::Sleepable,
    q: &sched::WaitQueue,
    cond: &mut dyn FnMut() -> bool,
    ns: u64,
) -> Result<bool, sched::Interrupted> {
    match env() {
        Some(env) => (env.wait_interruptible)(s, q, cond, ns),
        None => Ok(cond()),
    }
}

/// What the kernel gives the core, once.
#[allow(
    missing_debug_implementations,
    reason = "it holds trait objects and a fn"
)]
pub struct Env {
    pub user: &'static dyn UserMemory,
    /// The calling process.
    pub caller: fn() -> Caller,
    /// Where buffer pages come from.
    pub pages: &'static dyn PageOps,
    /// Where the core says what it refused (`kprintln!`).
    pub log: fn(core::fmt::Arguments<'_>),
    /// Nanoseconds of uptime, on the clock programs read as
    /// `CLOCK_MONOTONIC`: event time stamps and absolute timeouts use it.
    pub now_ns: fn() -> u64,
    /// Sleeps on the queue until the condition holds, or that many nanoseconds have passed;
    /// whether it holds.
    pub wait_timeout: WaitTimeout,
    /// The same, ended by a signal too.
    pub wait_interruptible: WaitInterruptible,
    /// A new timer.
    pub ticker: fn() -> alloc::boxed::Box<dyn Ticker>,
    /// Gives the calling process a descriptor for a dma-buf: close on
    /// exec if the flag is set, open for writing if the other is.
    pub export_dmabuf:
        fn(&sched::Sleepable, alloc::sync::Arc<DmaBuf>, bool, bool) -> Result<i32, Errno>,
    /// The dma-buf the calling process's descriptor names: `EBADF` for
    /// no such descriptor, `EINVAL` for one that is not a dma-buf.
    pub import_dmabuf: fn(&sched::Sleepable, i32) -> Result<alloc::sync::Arc<DmaBuf>, Errno>,
    /// Gives the calling process a descriptor for a sync file: close on
    /// exec if the flag is set.
    pub export_syncfile:
        fn(&sched::Sleepable, alloc::sync::Arc<SyncFile>, bool) -> Result<i32, Errno>,
    /// The sync file the calling process's descriptor names: `EBADF` for
    /// no such descriptor, `EINVAL` for one that is not a sync file.
    pub import_syncfile: fn(&sched::Sleepable, i32) -> Result<alloc::sync::Arc<SyncFile>, Errno>,
    /// Gives the calling process a descriptor for a synchronisation object:
    /// close on exec if the flag is set.
    pub export_syncobj:
        fn(&sched::Sleepable, alloc::sync::Arc<SyncObj>, bool) -> Result<i32, Errno>,
    /// The synchronisation object the calling process's descriptor names:
    /// `EBADF` for no such descriptor, `EINVAL` for one that is not one.
    pub import_syncobj: fn(&sched::Sleepable, i32) -> Result<alloc::sync::Arc<SyncObj>, Errno>,
    /// The eventfd the calling process's descriptor names, as something to
    /// signal: `EBADF` for no such descriptor, `EINVAL` for one that is not
    /// an eventfd.
    pub import_eventfd: ImportEventfd,
    /// Runs `f` on the sysctl tree, under its lock.
    pub sysctl: WithSysctls,
    /// The whole firmware file at `path`, read from the root file system by
    /// the calling thread.
    pub firmware: fn(&sched::Sleepable, &str) -> Result<alloc::vec::Vec<u8>, Errno>,
    /// The system's memory, in bytes.
    pub memory: fn() -> u64,
    /// The integer value of a loader tunable, if it is set.
    pub tunable: fn(&str) -> Option<i32>,
    /// A run of at least so many consecutive frames of system memory, all below the physical
    /// address given, zeroed, and write-combined in every mapping; its first frame. Asked on a
    /// thread that may wait for the other CPUs.
    pub run: fn(&sched::Sleepable, u64, u64) -> Option<vm::Pfn>,
    /// Takes back the run of [`Env::run`] with that first frame, which nothing maps any more.
    /// False, and nothing done, for no such run, or where the kernel cannot take it now.
    pub run_free: fn(&sched::Sleepable, vm::Pfn) -> bool,
}

/// See [`Env::sysctl`].
pub type WithSysctls = fn(&sched::Sleepable, &mut dyn FnMut(&mut sysctl::Tree));

/// See [`Env::import_eventfd`].
pub type ImportEventfd = fn(&sched::Sleepable, i32) -> Result<alloc::sync::Arc<dyn Signal>, Errno>;

static ENV: Once<Env> = Once::new();

/// Installs the environment, before any card registers.
pub fn init(env: Env) {
    let _ = ENV.set(env);
}

/// Nanoseconds of uptime, on the clock programs read as `CLOCK_MONOTONIC`: what a driver
/// measures a request's absolute timeout against. 0 before the core has its environment.
#[must_use]
pub fn uptime_ns() -> u64 {
    env().map_or(0, |env| (env.now_ns)())
}

pub(crate) fn env() -> Option<&'static Env> {
    ENV.get()
}

/// Reads the firmware image `name` for a graphics driver (`amdgpu/dcn_3_1_5_dmcub.bin`, as
/// `request_firmware` names it), found as FreeBSD finds it ([`firmware`]): from a firmware
/// module (`gpu-firmware-*` packages) or a file in `/boot/firmware`. Read from a thread that
/// may sleep.
///
/// # Errors
///
/// The error number of whatever failed (`ENOENT` when no image of that name is anywhere, `EIO`,
/// `EFBIG`); `ENXIO` before the kernel's environment is set.
pub fn read_firmware(s: &sched::Sleepable, name: &str) -> Result<alloc::vec::Vec<u8>, Errno> {
    (env().ok_or(Errno::ENXIO)?.firmware)(s, name)
}

/// The loader tunable `name` (`TUNABLE_INT_FETCH`), if it is set.
#[must_use]
pub fn tunable(name: &str) -> Option<i32> {
    (env()?.tunable)(name)
}

/// A shared object of one page of system memory holding `bytes` (the rest zero), for
/// [`DrmDriver::mmap_special`].
///
/// # Errors
///
/// `ENXIO` before the kernel's environment is set, `EINVAL` for more than a page, `ENOMEM`.
pub fn page_object(
    bytes: &[u8],
) -> Result<alloc::sync::Arc<vm::object::Object>, abi::errno::Errno> {
    use abi::errno::Errno;
    let env = env().ok_or(Errno::ENXIO)?;
    if bytes.len() as u64 > addr::PAGE_SIZE {
        return Err(Errno::EINVAL);
    }
    let object = vm::object::Object::anonymous(env.pages);
    object.set_shared();
    let pfn = object.page_for_write(0).map_err(|_| Errno::ENOMEM)?;
    object.access(pfn, &mut |page| page.write(bytes));
    Ok(object)
}

/// What modules import from this crate that only it can name (docs/drivers/modules.md §5.3).
pub fn exports() {
    export::keep!(
        core::ptr::drop_in_place::<alloc::sync::Arc<dyn crate::syncobj::Fence>>,
        crate::gem::Gem::held_pages,
    );
}
