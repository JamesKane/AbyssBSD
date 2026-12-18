// SPDX-License-Identifier: BSD-2-Clause
//! `/dev/zfs`, the control device: FreeBSD's `_IOWR('Z', n, zfs_iocparm_t)`, whose argument
//! says where the caller's `zfs_cmd_t` is. Each open has its own state (a minor number, an
//! on-exit list, an event cursor), and the handlers are OpenZFS's.
//!
//! Behavior reference: OpenZFS's module/os/freebsd/zfs/kmod_core.c.

use alloc::sync::Arc;
use core::ffi::{c_int, c_uint, c_void};

use abi::errno::Errno;
use bus::DevNode;
use sched::Sleepable;
use sync::SpinLock;
use vfs::{CharDevice, Uio};

use super::{cred, user};

const OPERATOR: u32 = 5;
/// The bytes of `zfs_iocparm_t`: the interface's version, then the command's address and size.
const PARAMETERS: usize = 24;

// SAFETY: modules/zfs/c/os_layer.c and zfs_ioctl.c define these with these signatures.
unsafe extern "C" {
    safe static zfs_abyss_cmd_size: usize;
    #[cfg(debug_assertions)]
    safe fn zfs_abyss_reader_locks_held() -> c_int;
    fn zfs_abyss_state_init(private: *mut c_void) -> c_int;
    fn zfsdev_state_destroy(state: *mut c_void);
    fn zfsdev_ioctl_common(vector: c_uint, command: *mut c_void, flags: c_int) -> isize;
}

// SAFETY: the kernel defines it with this signature (kernel/src/exports.rs), and both are of
// one build.
unsafe extern "Rust" {
    safe fn abyss_page_counts() -> (u64, u64);
}

static NODE: SpinLock<Option<DevNode>> = SpinLock::new(None);

/// Every open's address and state, for [`state_of`].
static OPENS: SpinLock<alloc::vec::Vec<(usize, usize)>> = SpinLock::new(alloc::vec::Vec::new());

/// The state of the open whose driver object is at `at`, or null.
pub(super) fn state_of(at: usize) -> *mut c_void {
    let opens = OPENS.lock();
    opens
        .iter()
        .find(|(open, _)| *open == at)
        .map_or(core::ptr::null_mut(), |(_, state)| {
            core::ptr::with_exposed_provenance_mut(*state)
        })
}

/// The node, whose every open has a state of its own.
struct Control;

/// One open: its `zfsdev_state_t`.
struct Open(*mut c_void);

// SAFETY: the state is OpenZFS's, which shares it between the threads that use one open file
// under its own rules.
unsafe impl Send for Open {}
// SAFETY: as `Send`.
unsafe impl Sync for Open {}

/// The error an ioctl of ZFS's answered with.
fn error_of(n: isize) -> Errno {
    let n = i32::try_from(n).unwrap_or(0);
    if n == Errno::ERESTART.get() {
        return Errno::ERESTART;
    }
    Errno::from_raw(n).unwrap_or_else(|| {
        sched::lock::report(format_args!(
            "zfs: an ioctl answered {n}, which names no error"
        ));
        Errno::EIO
    })
}

impl CharDevice for Control {
    fn instance(&self, _s: &Sleepable) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        let mut state: *mut c_void = core::ptr::null_mut();
        // SAFETY: ZFS is up while the node is there, and `zfsdev_private_set_state` writes
        // the state to the place it is given.
        let error = unsafe { zfs_abyss_state_init((&raw mut state).cast()) };
        if error != 0 {
            return Err(error_of(error as isize));
        }
        let open = Arc::new(Open(state));
        OPENS
            .lock()
            .push((Arc::as_ptr(&open) as usize, state.expose_provenance()));
        Ok(Some(open))
    }
}

impl CharDevice for Open {
    fn ioctl_file(
        &self,
        _s: &Sleepable,
        request: u32,
        argument: &mut [u8],
        _fflag: u32,
    ) -> Result<usize, Errno> {
        if argument.len() != PARAMETERS {
            return Err(Errno::EINVAL);
        }
        let address = u64::from_ne_bytes(argument[8..16].try_into().map_err(|_| Errno::EINVAL)?);
        let vector = request & 0xff;
        let size = zfs_abyss_cmd_size;
        // SAFETY: a thread in a system call may sleep.
        let command = unsafe { zfs_spl::allocate(size) };
        let address = usize::try_from(address).map_err(|_| Errno::EFAULT)?;
        let from = core::ptr::without_provenance::<c_void>(address);
        // SAFETY: `command` has room for `size` bytes, just allocated.
        let result = if unsafe { user::copyin(from, command.cast(), size) } == 0 {
            let error = cred::with_current(|| {
                super::stack::measure(super::stack::Path::Ioctl(vector), || {
                    // SAFETY: a `zfs_cmd_t` filled from the caller, which the handler
                    // checks.
                    unsafe { zfsdev_ioctl_common(vector, command.cast(), 0) }
                })
            });
            // What `kmod_core` asserts after each call.
            #[cfg(debug_assertions)]
            assert_eq!(
                zfs_abyss_reader_locks_held(),
                0,
                "ioctl {vector:#x} left a read lock"
            );
            // Copied out even when the call failed: `ENOMEM` comes with the size wanted.
            // SAFETY: `command` is `size` bytes.
            let copied = unsafe { user::copyout(command.cast(), from.cast_mut(), size) };
            match (error, copied) {
                (0, 0) => Ok(0),
                (0, _) => Err(Errno::EFAULT),
                (error, _) => Err(error_of(error)),
            }
        } else {
            Err(Errno::EFAULT)
        };
        // SAFETY: allocated above with this size, and not used again.
        unsafe { zfs_spl::release(command, size) };
        result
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

impl Drop for Open {
    /// The last close, or the node's removal.
    fn drop(&mut self) {
        let at = core::ptr::from_ref(self) as usize;
        OPENS.lock().retain(|(open, _)| *open != at);
        // SAFETY: the state `instance` made, which nothing else destroys.
        unsafe { zfsdev_state_destroy(self.0) };
    }
}

/// `devfs_set_cdevpriv`: the state of the open that is being made.
///
/// # Safety
/// `private` is the place `instance` passed.
#[unsafe(no_mangle)]
unsafe extern "C" fn zfsdev_private_set_state(private: *mut c_void, state: *mut c_void) {
    // SAFETY: the caller's contract.
    unsafe { private.cast::<*mut c_void>().write(state) };
}

/// What `zfsdev_state_destroy` is given is the state itself.
#[unsafe(no_mangle)]
extern "C" fn zfsdev_private_get_state(private: *mut c_void) -> *mut c_void {
    private
}

#[unsafe(no_mangle)]
extern "C" fn zfsdev_attach() -> c_int {
    cred::start();
    match DevNode::publish("zfs", 0o666, 0, OPERATOR, Arc::new(Control)) {
        Some(node) => {
            *NODE.lock() = Some(node);
            0
        }
        None => {
            cred::stop();
            Errno::EEXIST.get()
        }
    }
}

/// Takes `/dev/zfs` away and waits for the calls inside it; the files left open answer
/// `ENXIO`.
#[unsafe(no_mangle)]
extern "C" fn zfsdev_detach() {
    let node = NODE.lock().take();
    if let Some(node) = node {
        // SAFETY: `zfs_kmod_fini` runs on a thread that may sleep.
        node.revoke(&unsafe { Sleepable::assume() });
        cred::stop();
    }
}

/// The most a caller's name and value list may be: FreeBSD's quarter of what may be wired.
#[unsafe(no_mangle)]
extern "C" fn zfs_max_nvlist_src_size_os() -> u64 {
    // SAFETY: the C's parameter, a word it writes only through sysctl.
    let set = unsafe { zfs_abyss_max_nvlist_src_size() };
    if set != 0 {
        return set;
    }
    // Wired memory may be four fifths of memory.
    abyss_page_counts().1 * 4 / 5 * 4096 / 4
}

// SAFETY: modules/zfs/c/os_layer.c defines it.
unsafe extern "C" {
    fn zfs_abyss_max_nvlist_src_size() -> u64;
}
