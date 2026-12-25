// SPDX-License-Identifier: BSD-2-Clause
//! What the module needs of the kernel that no `sys/` crate has.

use alloc::sync::Arc;

use abi::errno::Errno;
use fusefs_engine::wire::Who;
use sched::{Sleepable, WaitQueue};
use security::Cred;
use sysctl::Tree;

// SAFETY: the kernel defines these with these signatures (kernel/src/exports.rs and
// kernel/src/fs/kfile.rs), and both are of one build. Those declared safe are sound for any
// caller: they touch what they are lent, and return what the caller then owns.
unsafe extern "Rust" {
    safe fn abyss_current_cred() -> *const Cred;
    safe fn abyss_getpid() -> i32;
    safe fn abyss_umask() -> u16;
    safe fn abyss_console_write(text: &[u8]);
    safe fn abyss_with_sysctls(s: &Sleepable, f: &mut dyn FnMut(&mut Tree));
    safe fn abyss_sleep(
        s: &Sleepable,
        message: &'static str,
        q: &WaitQueue,
        done: &mut dyn FnMut() -> bool,
        ns: Option<u64>,
    ) -> Result<bool, Errno>;
    safe fn abyss_sleep_deferring(
        s: &Sleepable,
        message: &'static str,
        q: &WaitQueue,
        done: &mut dyn FnMut() -> bool,
        ns: Option<u64>,
        killed_only: bool,
    ) -> Result<bool, Errno>;
    safe fn abyss_file_get(s: &Sleepable, fd: i32) -> Option<*const ()>;
    fn abyss_file_device(file: *const ()) -> usize;
    fn abyss_file_close(file: *const ());
}

/// The calling thread's credential.
pub(crate) fn cred() -> Arc<Cred> {
    // SAFETY: the kernel gives an `Arc`'s pointer with a count for the caller, which this is.
    unsafe { Arc::from_raw(abyss_current_cred()) }
}

/// Who asks: `cred`'s effective user and group, and the calling process.
pub(crate) fn who(cred: &Cred) -> Who {
    Who {
        uid: cred.uid,
        gid: cred.gid,
        pid: abyss_getpid().cast_unsigned(),
    }
}

pub(crate) fn pid() -> u32 {
    abyss_getpid().cast_unsigned()
}

/// Whether the caller is a thread of the kernel's own, which no signal reaches.
pub(crate) fn is_kernel_thread() -> bool {
    abyss_getpid() == 0
}

/// The calling process's file creation mask.
pub(crate) fn umask() -> u32 {
    u32::from(abyss_umask())
}

pub(crate) fn console(text: &[u8]) {
    abyss_console_write(text);
}

pub(crate) fn with_sysctls(s: &Sleepable, f: &mut dyn FnMut(&mut Tree)) {
    abyss_with_sysctls(s, f);
}

/// Sleeps until `done` holds, or a signal is to be handled.
pub(crate) fn sleep(
    s: &Sleepable,
    message: &'static str,
    q: &WaitQueue,
    done: &mut dyn FnMut() -> bool,
) -> Result<(), Errno> {
    abyss_sleep(s, message, q, done, None).map(|_| ())
}

/// Sleeps until `done` holds, `seconds` pass (0: no limit), or a signal comes, with
/// `killed_only` none but `SIGKILL`; whether `done` held. Stops wait until the way out.
pub(crate) fn sleep_deferring(
    s: &Sleepable,
    message: &'static str,
    q: &WaitQueue,
    done: &mut dyn FnMut() -> bool,
    seconds: u32,
    killed_only: bool,
) -> Result<bool, Errno> {
    let ns = (seconds != 0).then(|| u64::from(seconds) * 1_000_000_000);
    abyss_sleep_deferring(s, message, q, done, ns, killed_only)
}

/// `f` of what names the open device behind the caller's descriptor `fd`
/// ([`vfs::CharDevice::identity`]; 0 for a file that is no device), which stays open meanwhile.
///
/// # Errors
/// `EBADF` if there is no such descriptor.
pub(crate) fn with_device<R>(
    s: &Sleepable,
    fd: i32,
    f: impl FnOnce(usize) -> R,
) -> Result<R, Errno> {
    let file = abyss_file_get(s, fd).ok_or(Errno::EBADF)?;
    // SAFETY: the handle is ours from `abyss_file_get`, not closed yet.
    let r = f(unsafe { abyss_file_device(file) });
    // SAFETY: as above; it is closed once, here, and not used after.
    unsafe { abyss_file_close(file) };
    Ok(r)
}
