// SPDX-License-Identifier: BSD-2-Clause
//! A device node a driver publishes (docs/MODULES.md §7.2).
//!
//! An open file holds its device for as long as it is open, which may be past the driver's
//! detach, and past the unload of the module the driver came in. So what devfs and files hold is
//! the framework's own object, in the kernel: each call enters the binding's [`Gate`] and reaches
//! the driver's device through it, and detach revokes the gate and drops the driver's device
//! before the driver stops. Files left open then answer `ENXIO`, as for a device destroyed under
//! them.
//!
//! Only reads, writes, and `ioctl` are passed on. A per-open device, `mmap`, and event filters
//! would hand the file an object of the driver's, which the gate could not take back.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use abi::errno::Errno;
use sched::Sleepable;
use sync::SpinLock;
use vfs::{CharDevice, Uio};

use crate::gate::Gate;

/// The framework's object: the gate and, while it is open, the driver's device.
struct Gated {
    gate: Box<Gate>,
    dev: SpinLock<Option<Arc<dyn CharDevice>>>,
}

impl Gated {
    /// Runs `f` on the driver's device, inside the gate.
    fn call<R>(&self, f: impl FnOnce(&dyn CharDevice) -> Result<R, Errno>) -> Result<R, Errno> {
        let _inside = self.gate.enter().map_err(|_| Errno::ENXIO)?;
        // Dropped before the guard: no reference is left once the gate has drained.
        let dev = self.dev.lock().clone().ok_or(Errno::ENXIO)?;
        f(&*dev)
    }
}

impl CharDevice for Gated {
    fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        self.call(|d| d.read(s, uio, offset, nonblock))
    }

    fn write(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        self.call(|d| d.write(s, uio, offset, nonblock))
    }

    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        fflag: u32,
    ) -> Result<usize, Errno> {
        self.call(|d| d.ioctl_file(s, req, arg, fflag))
    }
}

/// A published node, which its binding holds.
pub struct DevNode {
    path: Vec<u8>,
    /// Released by [`Self::revoke`] alone, so that dropping a `DevNode` takes no drop glue of
    /// `Gated`'s into a module; one dropped otherwise keeps its device.
    gated: ManuallyDrop<Arc<Gated>>,
}

impl core::fmt::Debug for DevNode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DevNode").finish_non_exhaustive()
    }
}

impl DevNode {
    /// Makes `/dev/<path>` for `dev`; `None` if the name is taken or there is no devfs.
    #[inline(never)]
    pub fn publish(
        path: &str,
        mode: u16,
        uid: u32,
        gid: u32,
        dev: Arc<dyn CharDevice>,
    ) -> Option<Self> {
        let gated = Arc::new(Gated {
            gate: Gate::boxed(),
            dev: SpinLock::new(Some(dev)),
        });
        let path = path.as_bytes().to_vec();
        vfs::devices::make_dev(
            &path,
            mode,
            uid,
            gid,
            Arc::clone(&gated) as Arc<dyn CharDevice>,
        )?;
        Some(Self {
            path,
            gated: ManuallyDrop::new(gated),
        })
    }

    /// Takes the node away, waits for the calls inside it, and drops the driver's device.
    #[inline(never)]
    pub fn revoke(self, s: &Sleepable) {
        vfs::devices::destroy_dev(s, &self.path);
        self.gated.gate.revoke(s);
        let dev = self.gated.dev.lock().take();
        drop(dev);
        drop(ManuallyDrop::into_inner(self.gated));
    }
}
