// SPDX-License-Identifier: BSD-2-Clause
//! SD memory cards: `mmcN`, the bus a card controller adds for a card in
//! its slot, and `mmcsdN` on it, the card as the disk `/dev/mmcsdN`.
//!
//! - The controller's driver implements [`Host`]. It adds an `mmc` child
//!   ([`add_bus`]) when a card is in the slot, and deletes it when the card
//!   goes.
//! - `mmc` identifies the card once the boot's devices have attached, and
//!   before root is mounted ([`card::discover`]).
//! - `mmcsd` runs one request at a time in a thread of its own, as
//!   FreeBSD's `mmcsd` does. A card in no slot fails its requests with
//!   `ENXIO`.
//! - A transfer that fails is tried again, after the card has been brought
//!   back from it. FreeBSD does neither (docs/overview/deviations.md, with
//!   what else is left out: MMC and eMMC devices, SDIO cards, the UHS bus
//!   speeds, and the card command ioctls).
//!
//! [`host`] is the controller's side, [`proto`] the card's registers, and
//! [`card`] what is done with a card. None of them needs the kernel.
//!
//! Behavior reference: sys/dev/mmc/mmc.c, mmc_subr.c, mmcsd.c.

#![no_std]
// The tests make a `Sleepable` for the host; the crate has no unsafe code.
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::fmt::Arguments;
use core::sync::atomic::{AtomicBool, Ordering};

use bus::{
    Announce, AttachCx, AttachError, DetachReason, DeviceId, Driver, DriverDecl, Ident, Ids,
    StartCx, StopCx, StopReason,
};
use sched::{Sleepable, Thread, WaitQueue};
use storage::{Bio, BioError, BioOp, Bioq, Disk, DiskInfo, DiskQueues, Rest};
use sync::SpinLock;

pub mod card;
pub mod host;
pub mod proto;
#[cfg(any(test, feature = "sim"))]
pub mod sim;

pub use card::{Card, Eraser, discover};
pub use host::{Direction, Host, HostCaps, Ios, MmcError, Request, Response};

/// The largest transfer per request.
const MAX_TRANSFER: usize = 128 * 1024;
/// Error lines a second; the rest are not printed (`LOG_PPS`).
const LOG_PPS: u32 = 5;

/// What a controller's driver gives its `mmc` child.
pub struct Slot(pub Arc<dyn Host>);

impl core::fmt::Debug for Slot {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Slot").finish_non_exhaustive()
    }
}

/// Adds the `mmc` bus for the card in `host`'s slot, under the
/// controller's node.
pub fn add_bus(s: &Sleepable, controller: DeviceId, host: Arc<dyn Host>) -> DeviceId {
    bus::manager().add_child(
        s,
        controller,
        Ident::Child {
            class: "mmc",
            desc: "MMC/SD bus",
        },
        Some(Arc::new(Slot(host))),
        Vec::new(),
        &[],
    )
}

/// Whether the card is being identified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scan {
    Pending,
    Running,
    /// Done, with the card's node if there is one.
    Done(Option<DeviceId>),
    /// The bus stopped before it began.
    Stopped,
}

/// `mmcN`.
struct Bus {
    host: Arc<dyn Host>,
    unit: u32,
    node: DeviceId,
    scan: SpinLock<Scan>,
    /// Woken when the scan is done.
    done: WaitQueue,
}

impl Bus {
    /// `mmc_delayed_attach`: the scan, unless the bus has stopped.
    fn scan(&self, s: &Sleepable) {
        {
            let mut scan = self.scan.lock();
            if *scan != Scan::Pending {
                return;
            }
            *scan = Scan::Running;
        }
        let child = self.find(s);
        *self.scan.lock() = Scan::Done(child);
        self.done.wake_all();
    }

    /// No scan begins after this; one running is waited for. The card's
    /// node, if one was added.
    fn stop(&self, s: &Sleepable) -> Option<DeviceId> {
        let mut child = None;
        self.done.wait_until(s, || {
            let mut scan = self.scan.lock();
            match *scan {
                Scan::Running => return false,
                Scan::Done(c) => child = c,
                Scan::Pending | Scan::Stopped => {}
            }
            *scan = Scan::Stopped;
            true
        });
        child
    }

    /// `mmc_scan`: identifies the card and adds it.
    fn find(&self, s: &Sleepable) -> Option<DeviceId> {
        let log = |a: Arguments<'_>| bus::manager().log(format_args!("mmc{}: {a}", self.unit));
        let card = card::discover(&*self.host, s, &log)?;
        if bus::bootverbose() {
            log(format_args!(
                "Card at relative address 0x{:04x} added:",
                card.rca
            ));
            log(format_args!(" card: {}", card.describe()));
            log(format_args!(" bus: {}", card.bus()));
            log(format_args!(
                " memory: {} blocks, erase sector {} blocks{}",
                card.sectors,
                card.erase_sectors,
                if card.read_only { ", read-only" } else { "" }
            ));
        }
        Some(bus::manager().add_child(
            s,
            self.node,
            Ident::Child {
                class: "mmcsd",
                desc: "MMC/SD Memory Card",
            },
            Some(Arc::new(Inserted {
                host: Arc::clone(&self.host),
                bus: self.unit,
                card,
            })),
            Vec::new(),
            &[],
        ))
    }
}

/// `mmcN`'s driver.
pub struct Mmc {
    host: Arc<dyn Host>,
    unit: u32,
    bus: SpinLock<Option<Arc<Bus>>>,
}

impl core::fmt::Debug for Mmc {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mmc")
            .field("unit", &self.unit)
            .finish_non_exhaustive()
    }
}

impl Driver for Mmc {
    const NAME: &'static str = "mmc";
    const IDS: Ids = Ids::Nexus(&["mmc"]);

    fn describe(_: &Ident) -> String {
        "MMC/SD bus".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let slot = cx.bus_data::<Slot>().ok_or(AttachError::Decline)?;
        Ok(Self {
            host: Arc::clone(&slot.0),
            unit: cx.unit(),
            bus: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let bus = Arc::new(Bus {
            host: Arc::clone(&self.host),
            unit: self.unit,
            node: cx.node(),
            scan: SpinLock::new(Scan::Pending),
            done: WaitQueue::new(),
        });
        let scan = Arc::downgrade(&bus);
        *self.bus.lock() = Some(bus);
        bus::config_intrhook_oneshot(cx.sleepable(), &format!("mmc{}", self.unit), move |s| {
            if let Some(b) = Weak::upgrade(&scan) {
                b.scan(s);
            }
        });
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        let bus = self.bus.lock().take();
        if let Some(c) = bus.and_then(|b| b.stop(s)) {
            // Detached with the other children, unless it was added since.
            bus::manager().delete_child(c, DetachReason::Parent, s);
        }
        // `mmc_power_down`.
        self.host.set_ios(s, &Ios::OFF);
    }
}

/// A card, as `mmc` gives it to its driver.
struct Inserted {
    host: Arc<dyn Host>,
    bus: u32,
    card: Card,
}

/// Error lines printed in the last second (`ppsratecheck`).
#[derive(Default)]
struct Errors {
    since: u64,
    lines: u32,
}

impl Errors {
    fn may_log(&mut self, now: u64) -> bool {
        if self.lines == 0 || now.saturating_sub(self.since) >= 1_000_000_000 {
            (self.since, self.lines) = (now, 0);
        }
        self.lines = self.lines.saturating_add(1);
        self.lines <= LOG_PPS
    }
}

/// What the disk and its thread share.
struct Inner {
    host: Arc<dyn Host>,
    card: Card,
    unit: u32,
    /// What waits, in the order `mmcsd_strategy` keeps it (`bioq_disksort`).
    queue: SpinLock<Bioq>,
    wq: WaitQueue,
    stop: AtomicBool,
}

impl Inner {
    fn worker(&self, s: &Sleepable) {
        let mut eraser = Eraser::new(self.card.erase_sectors);
        let mut errors = Errors::default();
        loop {
            let mut next = None;
            self.wq.wait_until(s, || {
                next = self.queue.lock().pop_front();
                next.is_some() || self.stop.load(Ordering::Acquire)
            });
            let Some(mut bio) = next else {
                return;
            };
            if self.stop.load(Ordering::Acquire) {
                bio.complete(Err(BioError::Gone));
                continue;
            }
            let r = self.run(s, &mut eraser, &mut bio);
            let r = r.map_err(|(what, e)| {
                if e != MmcError::Gone && errors.may_log(sched::now_ns()) {
                    bus::manager().log(format_args!("mmcsd{}: {what}", self.unit));
                }
                if e == MmcError::Gone {
                    BioError::Gone
                } else if e == MmcError::Invalid {
                    BioError::Invalid
                } else {
                    BioError::Io
                }
            });
            bio.complete(r);
        }
    }

    /// Runs one request; an error comes with FreeBSD's message.
    fn run(
        &self,
        s: &Sleepable,
        eraser: &mut Eraser,
        bio: &mut Bio,
    ) -> Result<(), (String, MmcError)> {
        const SECTOR: u64 = proto::SECTOR as u64;
        let len = u64::try_from(bio.len()).unwrap_or(u64::MAX);
        let (from, to) = (bio.offset / SECTOR, bio.offset.saturating_add(len) / SECTOR);
        let direction = match bio.op {
            // The card has no volatile cache.
            BioOp::Flush => return Ok(()),
            BioOp::Read => Direction::Read,
            BioOp::Write => Direction::Write,
            BioOp::Delete(_) => {
                return eraser.delete(from, to, |start, stop| {
                    self.card
                        .erase(&*self.host, s, start, stop)
                        .map_err(|(what, e)| (format!("{what} failed {}", e.name()), e))
                });
            }
        };
        eraser.touched(from, to);
        let buf = core::mem::take(&mut bio.buf);
        let (buf, r) = self.card.transfer(&*self.host, s, direction, from, buf);
        bio.buf = buf;
        r.map_err(|e| (format!("Error indicated: {} {}", e.code(), e.name()), e))
    }
}

impl DiskQueues for Inner {
    fn queues(&self) -> usize {
        1
    }

    fn submit(&self, _: &Sleepable, _: usize, bios: &mut Bioq) -> Rest {
        let mut queue = self.queue.lock();
        for bio in bios.drain() {
            queue.disksort(bio);
        }
        drop(queue);
        self.wq.wake_all();
        Rest::Resumed
    }
}

/// `mmcsdN`.
pub struct Mmcsd {
    inner: Arc<Inner>,
    bus: u32,
    disk: SpinLock<Option<Arc<Disk>>>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl core::fmt::Debug for Mmcsd {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mmcsd")
            .field("unit", &self.inner.unit)
            .field("card", &self.inner.card)
            .finish_non_exhaustive()
    }
}

impl Driver for Mmcsd {
    const NAME: &'static str = "mmcsd";
    const IDS: Ids = Ids::Nexus(&["mmcsd"]);
    /// The disk's line says it all.
    const ANNOUNCE: Announce = Announce::Quiet;

    fn describe(_: &Ident) -> String {
        "MMC/SD Memory Card".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let c = cx.bus_data::<Inserted>().ok_or(AttachError::Decline)?;
        Ok(Self {
            inner: Arc::new(Inner {
                host: Arc::clone(&c.host),
                card: c.card.clone(),
                unit: cx.unit(),
                queue: SpinLock::new(Bioq::new()),
                wq: WaitQueue::new(),
                stop: AtomicBool::new(false),
            }),
            bus: c.bus,
            disk: SpinLock::new(None),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let (unit, card) = (self.inner.unit, &self.inner.card);
        let inner = Arc::clone(&self.inner);
        let t = sched::Builder::new(&format!("mmcsd{unit}: mmc/sd card"))
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| inner.worker(s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(t);
        let sector = proto::SECTOR as u64;
        bus::manager().log(format_args!(
            "mmcsd{unit}: {} <{}>{} at mmc{} {}/{}-block",
            proto::pretty_size(card.sectors * sector),
            card.describe(),
            if card.read_only { " (read-only)" } else { "" },
            self.bus,
            card.bus(),
            self.inner.host.caps().max_blocks,
        ));
        let erase = u64::from(card.erase_sectors) * sector;
        let disk = storage::publish_announced(
            cx.sleepable(),
            DiskInfo {
                name: "mmcsd",
                unit,
                sector_size: 512,
                sectors: card.sectors,
                max_transfer: MAX_TRANSFER,
                read_only: card.read_only,
                delete_max: erase,
                can_flush: false,
            },
            Arc::clone(&self.inner) as _,
        );
        disk.describe(storage::Description {
            descr: card.describe(),
            ident: card.cid.serial_string(),
            rotation: storage::Rotation::NonRotating,
            stripesize: erase,
            ..storage::Description::default()
        });
        *self.disk.lock() = Some(disk);
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        // Each taken in its own statement: no spinlock held meanwhile.
        let disk = self.disk.lock().take();
        if let Some(d) = disk {
            storage::withdraw(s, &d);
        }
        self.inner.stop.store(true, Ordering::Release);
        self.inner.wq.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(s);
        }
    }
}

/// The bus's declaration for the build's driver table.
pub const MMC: DriverDecl = DriverDecl::of::<Mmc>();
/// The card's.
pub const MMCSD: DriverDecl = DriverDecl::of::<Mmcsd>();

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;
