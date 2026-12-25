// SPDX-License-Identifier: BSD-2-Clause
//! A device node a driver publishes (docs/drivers/modules.md §7.2).
//!
//! An open file holds its device for as long as it is open, which may be past the driver's
//! detach, and past the unload of the module the driver came in. So what devfs and files hold is
//! the framework's own object, in the kernel: each call enters the binding's [`Gate`] and reaches
//! the driver's device through it, and detach revokes the gate and drops the driver's device
//! before the driver stops. Files left open then answer `ENXIO`, as for a device destroyed under
//! them.
//!
//! Reads, writes, and `ioctl` are passed on, and a per-open device (`devfs_set_cdevpriv`): the
//! file holds the framework's [`Opened`] in its place, which reaches the driver's through the
//! same gate, so that detach takes every open's device back. `mmap` and event filters are not:
//! they would hand the file an object of the driver's, which the gate could not take back.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use abi::errno::Errno;
use sched::Sleepable;
use sync::SpinLock;
use vfs::{CharDevice, Uio};

use crate::gate::Gate;

/// A driver's device, until the gate takes it back.
type Held = SpinLock<Option<Arc<dyn CharDevice>>>;

/// What a node and the files open on it share.
struct Shared {
    gate: Box<Gate>,
    /// The per-open devices of the files now open.
    opens: SpinLock<Vec<Arc<Held>>>,
}

/// Runs `f` on the device `held` holds, inside the gate.
fn call<R>(
    gate: &Gate,
    held: &Held,
    f: impl FnOnce(&dyn CharDevice) -> Result<R, Errno>,
) -> Result<R, Errno> {
    let _inside = gate.enter().map_err(|_| Errno::ENXIO)?;
    // Dropped before the guard: no reference is left once the gate has drained.
    let dev = held.lock().clone().ok_or(Errno::ENXIO)?;
    f(&*dev)
}

/// The framework's object: the gate and, until it is revoked, the driver's device.
struct Gated {
    shared: Arc<Shared>,
    dev: Held,
}

/// One open file's per-open device.
struct Opened {
    shared: Arc<Shared>,
    held: Arc<Held>,
}

impl CharDevice for Gated {
    fn instance_open(
        &self,
        s: &Sleepable,
        nonblock: bool,
        read: bool,
        write: bool,
    ) -> Result<Option<Arc<dyn CharDevice>>, Errno> {
        call(&self.shared.gate, &self.dev, |d| {
            let Some(dev) = d.instance_open(s, nonblock, read, write)? else {
                return Ok(None);
            };
            let held = Arc::new(SpinLock::new(Some(dev)));
            self.shared.opens.lock().push(Arc::clone(&held));
            Ok(Some(Arc::new(Opened {
                shared: Arc::clone(&self.shared),
                held,
            }) as Arc<dyn CharDevice>))
        })
    }

    fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.dev, |d| {
            d.read(s, uio, offset, nonblock)
        })
    }

    fn write(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.dev, |d| {
            d.write(s, uio, offset, nonblock)
        })
    }

    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        fflag: u32,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.dev, |d| {
            d.ioctl_file(s, req, arg, fflag)
        })
    }
}

impl CharDevice for Opened {
    fn identity(&self) -> usize {
        self.held.lock().as_ref().map_or(0, |d| d.identity())
    }

    fn read(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.held, |d| {
            d.read(s, uio, offset, nonblock)
        })
    }

    fn write(
        &self,
        s: &Sleepable,
        uio: &mut dyn Uio,
        offset: u64,
        nonblock: bool,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.held, |d| {
            d.write(s, uio, offset, nonblock)
        })
    }

    fn ioctl_file(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
        fflag: u32,
    ) -> Result<usize, Errno> {
        call(&self.shared.gate, &self.held, |d| {
            d.ioctl_file(s, req, arg, fflag)
        })
    }
}

impl Drop for Opened {
    /// The last close: the driver's per-open device goes, unless the gate has taken it, or is
    /// about to.
    fn drop(&mut self) {
        let Ok(_inside) = self.shared.gate.enter() else {
            return;
        };
        let dev = self.held.lock().take();
        self.shared
            .opens
            .lock()
            .retain(|h| !Arc::ptr_eq(h, &self.held));
        drop(dev);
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
            shared: Arc::new(Shared {
                gate: Gate::boxed(),
                opens: SpinLock::new(Vec::new()),
            }),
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
        self.gated.shared.gate.revoke(s);
        let opens = core::mem::take(&mut *self.gated.shared.opens.lock());
        for held in opens {
            let dev = held.lock().take();
            drop(dev);
        }
        let dev = self.gated.dev.lock().take();
        drop(dev);
        drop(ManuallyDrop::into_inner(self.gated));
    }
}
