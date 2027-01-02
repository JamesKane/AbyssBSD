// SPDX-License-Identifier: BSD-2-Clause
//! The kernel's side of the Direct Rendering Manager core (`sys/drm`): the caller's memory
//! for requests that carry pointers, the page pool buffers draw on, and
//! the console for what the core refuses.

use alloc::sync::Arc;

use abi::errno::Errno;

/// User memory, for `VERSION`'s name buffers.
struct UserCopies;

impl drm::UserMemory for UserCopies {
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno> {
        crate::uaccess::copy_in(dst, src).map_err(|_| Errno::EFAULT)
    }

    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno> {
        crate::uaccess::copy_out(dst, src).map_err(|_| Errno::EFAULT)
    }

    fn map(
        &self,
        s: &sched::Sleepable,
        object: alloc::sync::Arc<vm::object::Object>,
        page: u64,
        len: u64,
    ) -> Result<u64, Errno> {
        crate::syscall::mem::map_shared(s, object, page, len)
    }
}

/// A frame timer: a softclock callout, so its handler runs in thread
/// context and may take sleeping locks.
struct FrameTimer(core::pin::Pin<alloc::boxed::Box<crate::softclock::Callout>>);

impl drm::Ticker for FrameTimer {
    fn arm(&self, delay_ns: u64, f: fn(&sched::Sleepable, usize), arg: usize) {
        self.0.as_ref().reset(delay_ns, f, arg);
    }

    fn cancel(&self) {
        self.0.stop();
    }
}

/// Gives the core its environment; before a display driver registers.
pub(crate) fn init() {
    drm::init(drm::Env {
        user: &UserCopies,
        caller: || drm::Caller {
            pid: crate::proc::Process::with_current(|p| p.pid()).unwrap_or(0),
            superuser: crate::fs::priv_check(crate::cred::Priv::Driver).is_ok(),
        },
        pages: crate::mm::space::page_ops(),
        log: |args| kprintln!("{args}"),
        // `clock_gettime(CLOCK_MONOTONIC)`'s clock: event stamps and the
        // absolute timeouts programs pass are read against it.
        now_ns: crate::timers::now,
        wait_timeout: |s, q, cond, ns| crate::time::wait_timeout(s, q, cond, ns),
        wait_interruptible: |s, q, cond, ns| match crate::time::wait_interruptible(
            s,
            q,
            cond,
            Some(ns),
        ) {
            crate::time::Wait::Done => Ok(true),
            crate::time::Wait::TimedOut => Ok(false),
            crate::time::Wait::Interrupted => Err(sched::Interrupted),
        },
        ticker: || alloc::boxed::Box::new(FrameTimer(crate::softclock::Callout::new())),
        export_dmabuf: crate::syscall::dmabuf::export,
        import_dmabuf: crate::syscall::dmabuf::import,
        export_syncfile: crate::syscall::dmabuf::export_syncfile,
        import_syncfile: crate::syscall::dmabuf::import_syncfile,
        export_syncobj: crate::syscall::dmabuf::export_syncobj,
        import_syncobj: crate::syscall::dmabuf::import_syncobj,
        import_eventfd: crate::syscall::dmabuf::import_eventfd,
        sysctl: |s, f| crate::sysctl::with(s, |t| f(t)),
        firmware: crate::firmware_files::read,
        memory: || crate::vmmeter::pages().0 * 4096,
        tunable: |name| crate::boot::value(name).and_then(|v| v.parse().ok()),
        run: |_, pages, below| crate::mm::run::take(pages, below),
        run_free: |_, first| crate::mm::run::give(first),
    });
}

impl v4l2::UserMemory for UserCopies {
    fn copy_in(&self, dst: &mut [u8], src: u64) -> Result<(), Errno> {
        crate::uaccess::copy_in(dst, src).map_err(|_| Errno::EFAULT)
    }

    fn copy_out(&self, dst: u64, src: &[u8]) -> Result<(), Errno> {
        crate::uaccess::copy_out(dst, src).map_err(|_| Errno::EFAULT)
    }
}

/// Gives the video device core (`sys/v4l2`) its environment; before a codec registers.
pub(crate) fn init_video() {
    v4l2::init(v4l2::Env {
        user: &UserCopies,
        pages: crate::mm::space::page_ops(),
        now_ns: crate::timers::now,
        export: video_export,
        import: video_import,
    });
}

/// A descriptor for a video buffer's pages, as a buffer the cards share.
fn video_export(
    s: &sched::Sleepable,
    object: &Arc<vm::object::Object>,
    first_page: u64,
    pages: u64,
    cloexec: bool,
    rdwr: bool,
) -> Result<i32, Errno> {
    let gem = drm::gem::Gem::over(Arc::clone(object), first_page, pages)?;
    crate::syscall::dmabuf::export(s, drm::DmaBuf::new(gem), cloexec, rdwr)
}

/// The system memory a descriptor's buffer is in, for a video device.
fn video_import(s: &sched::Sleepable, fd: i32) -> Result<v4l2::Imported, Errno> {
    let buf = crate::syscall::dmabuf::import(s, fd)?;
    let gem = Arc::clone(buf.gem());
    // A card's own memory is not for another device.
    if !gem.in_system_memory() {
        return Err(Errno::EINVAL);
    }
    let mut ranges: alloc::vec::Vec<(u64, u64)> = alloc::vec::Vec::new();
    for at in gem.frames()?.into_iter().map(|p| p.addr().get()) {
        match ranges.last_mut() {
            Some(last) if last.0 + last.1 == at => last.1 += addr::PAGE_SIZE,
            _ => ranges.push((at, addr::PAGE_SIZE)),
        }
    }
    Ok(v4l2::Imported {
        ranges,
        bytes: gem.size(),
        identity: Arc::as_ptr(&gem).addr(),
        keep: gem,
    })
}
