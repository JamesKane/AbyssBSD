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
//! same gate, so that detach takes every open's device back. So does an event filter
//! ([`Watched`]), and `poll`, whose waiters are the kernel's own objects. `mmap` is not passed on:
//! it would hand the file an object of the driver's, which the gate could not take back.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use abi::errno::Errno;
use abi::event::{EV_EOF, Kevent};
use sched::Sleepable;
use sync::SpinLock;
use vfs::event::{Filter, Knote, Note, Wake};
use vfs::{CharDevice, Uio};

use crate::gate::Gate;

/// A driver's device, until the gate takes it back.
type Held = SpinLock<Option<Arc<dyn CharDevice>>>;

/// The same for a filter of its own.
type HeldFilter = SpinLock<Option<Arc<dyn Filter>>>;

/// What a node and the files open on it share.
struct Shared {
    gate: Box<Gate>,
    /// The per-open devices of the files now open.
    opens: SpinLock<Vec<Arc<Held>>>,
    /// The filters of the knotes on them.
    filters: SpinLock<Vec<Arc<HeldFilter>>>,
}

/// `kqfilter` of the device `held` holds, its filter kept where detach finds it.
fn watch(shared: &Arc<Shared>, held: &Held, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
    call(&shared.gate, held, |d| {
        let f: Arc<dyn Filter> = Arc::from(d.kqfilter(kev)?);
        let level = f.level();
        let held = Arc::new(SpinLock::new(Some(f)));
        shared.filters.lock().push(Arc::clone(&held));
        Ok(Box::new(Watched {
            shared: Arc::clone(shared),
            held,
            level,
        }) as Box<dyn Filter>)
    })
}

/// A knote's filter: the driver's, until detach takes it back; then the end is what it reports,
/// as for a device destroyed under its knotes (`destroy_devl`'s `knlist_clear`). Filters that
/// handle registration or processing themselves ([`Filter::touches`]) are not passed on as such.
struct Watched {
    shared: Arc<Shared>,
    held: Arc<HeldFilter>,
    level: bool,
}

impl Watched {
    fn with<R>(&self, f: impl FnOnce(&dyn Filter) -> R) -> Option<R> {
        let _inside = self.shared.gate.enter().ok()?;
        // Dropped before the guard, as in `call`.
        let filter = self.held.lock().clone()?;
        Some(f(&*filter))
    }
}

impl Filter for Watched {
    fn attach(&self, kn: &Arc<Knote>) -> Result<(), Errno> {
        self.with(|f| f.attach(kn)).unwrap_or(Err(Errno::ENXIO))
    }

    fn detach(&self, kn: &Knote) {
        self.with(|f| f.detach(kn));
    }

    fn event(&self, kn: &Knote, note: &mut Note, hint: u64) -> bool {
        self.with(|f| f.event(kn, note, hint)).unwrap_or_else(|| {
            note.kev.flags |= EV_EOF;
            true
        })
    }

    fn level(&self) -> bool {
        self.level
    }
}

impl Drop for Watched {
    /// As [`Opened`]'s.
    fn drop(&mut self) {
        let Ok(_inside) = self.shared.gate.enter() else {
            return;
        };
        let filter = self.held.lock().take();
        self.shared
            .filters
            .lock()
            .retain(|h| !Arc::ptr_eq(h, &self.held));
        drop(filter);
    }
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

/// `poll` of the device `held` holds; once it went, what a dead device answers (`dead_poll`).
fn poll(gate: &Gate, held: &Held, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
    use abi::event::{POLLHUP, POLLIN, POLLRDNORM};
    call(gate, held, |d| Ok(d.poll(events, w))).unwrap_or(POLLHUP | events & (POLLIN | POLLRDNORM))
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
    fn identity(&self) -> usize {
        self.dev.lock().as_ref().map_or(0, |d| d.identity())
    }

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

    fn poll(&self, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
        poll(&self.shared.gate, &self.dev, events, w)
    }

    fn kqfilter(&self, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
        watch(&self.shared, &self.dev, kev)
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

    fn poll(&self, events: i16, w: Option<&Arc<dyn Wake>>) -> i16 {
        poll(&self.shared.gate, &self.held, events, w)
    }

    fn kqfilter(&self, kev: &Kevent) -> Result<Box<dyn Filter>, Errno> {
        watch(&self.shared, &self.held, kev)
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
                filters: SpinLock::new(Vec::new()),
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
        let filters = core::mem::take(&mut *self.gated.shared.filters.lock());
        for held in filters {
            let filter = held.lock().take();
            drop(filter);
        }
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
