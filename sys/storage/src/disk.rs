// SPDX-License-Identifier: BSD-2-Clause
//! Disks: what drivers publish, and the GPT partitions found on them.
//!
//! A driver publishes a [`DiskInfo`] and its [`DiskQueues`]. Requests to
//! the disk are checked against its size and sector alignment, then
//! started on the hardware queue for the submitting CPU; whatever does
//! not fit waits on that queue's deferred list until the
//! driver reports room ([`Disk::resume`]): in arrival order, or for a disk that
//! spins in the order its head meets them ([`Disk::set_sorted`], [`Bioq`]). One stopped by a lack of memory
//! may have nothing on the hardware whose completion would report that, so a
//! thread tries those lists again ([`retry_starved`]). Withdrawing the disk revokes
//! its gate (waiting for calls inside the driver), fails what is still
//! deferred with [`BioError::Gone`], and removes the disk and its
//! partitions.
//!
//! On publication the disk is tasted for a GPT (GEOM's PART class:
//! [`geom::table`]); each partition becomes a disk of its own
//! (`vtbd0p1`), forwarding to its parent at its offset. As GEOM does, a
//! disk's partitions go when it is first opened for writing ([`spoil`]),
//! and it is tasted again when the last writer closes it ([`retaste`]):
//! what was written there is the table now. A control request (`gpart`)
//! changes the table in memory ([`set_table`]); the partitions then
//! follow it: new ones are published, deleted ones withdrawn, and
//! modified ones changed in place (a resize grows a partition that is in
//! use).
//!
//! Behavior reference: sys/geom/geom_disk.c, sys/geom/part/g_part.c
//! (`g_part_taste`, `g_part_new_provider`), sys/geom/part/g_part_gpt.c
//! (`g_part_gpt_read`), sys/geom/geom_subr.c (`g_access`'s spoiling and
//! retasting, `g_resize_provider`).

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::hold::{Hold, Named, Who};
use abi::errno::Errno;
use bus::Gate;
use sched::lock::{LockClass, Mutex};
use sched::{Sleepable, WaitQueue};
use sync::{PreemptLock, SpinLock};

use vm::object::IoBuf;

use crate::bio::{Bio, BioError, BioOp, Waiter};
use crate::bioq::Bioq;
use crate::devstat::{self, Stat};

/// What becomes of the requests [`DiskQueues::submit`] left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Rest {
    /// None is left, or the driver calls [`Disk::resume`] once it can take more.
    Resumed,
    /// There was no memory to map the first of them for the device
    /// ([`vm::dma::DmaError::NoMemory`]): the class submits them again shortly
    /// (`bus_dmamap_load`'s `EINPROGRESS`, whose callback comes once there is some).
    NoMemory,
}

/// What a disk driver implements: hardware queues that take batches.
pub trait DiskQueues: Send + Sync {
    /// Hardware queues; a CPU submits on queue `cpu % queues`.
    fn queues(&self) -> usize;

    /// Starts as many of `bios` as fit on hardware queue `q`, in order,
    /// removing them from the queue. The rest stay, and the class
    /// submits them again as the answer says. A request that can never be
    /// started is completed with an error, not left.
    fn submit(&self, s: &Sleepable, q: usize, bios: &mut Bioq) -> Rest;

    /// A request GEOM's DISK class leaves to the driver (`d_ioctl`):
    /// `None` if it has no such request (`ENOTTY`).
    fn ioctl(&self, s: &Sleepable, req: u32, arg: &mut [u8]) -> Option<Result<(), Errno>> {
        let _ = (s, req, arg);
        None
    }

    /// Whether the disk, or a partition of it, is held changed: the first hold was taken
    /// (`s` is `Some`, and an error refuses it) or the last was given up (`s` is `None`: from
    /// wherever the hold was dropped, so it may not sleep). A driver that opens something
    /// for as long as it is held (a volume's objset) asks [`Disk::in_use`] for the state: calls
    /// from two threads may arrive in either order.
    fn holds_changed(&self, s: Option<&Sleepable>) -> Result<(), Errno> {
        let _ = s;
        Ok(())
    }

    /// A way to write the disk in a panic (docs/kernel/dumps.md §5), made now, in a thread that may
    /// sleep: `None` if the driver has none (`ENODEV` for `dumpon`).
    fn dump_target(&self, s: &Sleepable) -> Option<Box<dyn crate::dump::DumpTarget>> {
        let _ = s;
        None
    }
}

/// A disk as its driver describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskInfo {
    /// FreeBSD's disk name: `vtbd`, `nda`, `ada`.
    pub name: &'static str,
    /// Its unit number.
    pub unit: u32,
    /// Logical sector size in bytes.
    pub sector_size: u32,
    /// Size in sectors.
    pub sectors: u64,
    /// The largest transfer one request may make, in bytes.
    pub max_transfer: usize,
    /// Writes are refused.
    pub read_only: bool,
    /// The most one [`BioOp::Delete`] may carry, in bytes; 0 if the disk cannot delete
    /// (`d_delmaxsize`, `DISKFLAG_CANDELETE`).
    pub delete_max: u64,
    /// Whether a [`BioOp::Flush`] reaches the device (`DISKFLAG_CANFLUSHCACHE`); a disk with no
    /// volatile write cache answers it `NotSupported` (`EOPNOTSUPP`) without going to it, as
    /// GEOM's `g_disk_start` does.
    pub can_flush: bool,
}

/// Above the binding serializer, below drivers' own queue locks.
static DEFERRED: LockClass = LockClass::new("disk deferred", 450);

enum Target {
    Device {
        /// The driver's queues, dropped at withdrawal (once the gate has
        /// drained) so a disk that outlives its driver holds none of the
        /// driver's grants.
        queues: PreemptLock<Option<Arc<dyn DiskQueues>>>,
        gate: alloc::boxed::Box<Gate>,
        deferred: Vec<Mutex<Bioq>>,
        /// Whether what waits is kept in the order the head meets it ([`Disk::set_sorted`]).
        sorted: AtomicBool,
        /// Which of the lists wait for memory ([`Rest::NoMemory`]).
        starved: Vec<AtomicBool>,
        /// Requests of the path that frees memory that may wait on any one list at once
        /// ([`Disk::reserve_room`]): each list keeps room for them.
        room: AtomicUsize,
    },
    Partition {
        parent: Arc<Disk>,
        /// Byte offset on the parent.
        first: u64,
        /// Its entry and names, which a control request may change (boxed:
        /// the entry is large).
        state: Box<SpinLock<PartitionState>>,
        /// When it was made, with the others made then (a serial, ordered
        /// with disks'): GEOM's tastes of the new providers follow.
        batch: u64,
    },
}

/// What may change of a published partition.
#[derive(Clone, Debug)]
struct PartitionState {
    entry: PartitionEntry,
    /// Its LABEL class names (`gpt/…`, `gptid/…`), as last tasted.
    labels: Vec<String>,
    /// When they were tasted (a serial).
    labeled: u64,
}

/// What a partition's GPT entry says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartitionEntry {
    /// Its index in the table (`p1` is index 0).
    pub index: u32,
    /// Its type.
    pub type_guid: gpt::Guid,
    /// Its own GUID.
    pub unique_guid: gpt::Guid,
    /// Its first sector on the parent.
    pub first_lba: u64,
    /// Its last sector on the parent.
    pub last_lba: u64,
    /// Its attribute bits (`bootme`, ...).
    pub attributes: u64,
    /// The PART class's entry: its scheme and raw fields.
    pub raw: geom::table::Entry,
    /// Its name as stored: UTF-16 code units, NUL-padded.
    pub name: [u16; gpt::NAME_UNITS],
    /// Its name.
    pub label: String,
}

impl PartitionEntry {
    /// The entry of table entry `e`.
    #[must_use]
    pub fn of(e: &geom::table::Entry) -> Self {
        Self {
            index: e.index - 1,
            type_guid: e.ent.type_guid,
            unique_guid: e.ent.uuid,
            first_lba: e.start,
            last_lba: e.end,
            attributes: e.ent.attr,
            raw: e.clone(),
            name: e.ent.name,
            label: geom::label::utf16_name(&e.ent.name),
        }
    }

    /// The type's `gpart` name (`efi`, `freebsd-ufs`, …), or `!` and its
    /// GUID.
    #[must_use]
    pub fn type_name(&self) -> String {
        self.raw.type_name()
    }

    /// The raw type (`rawtype`): GPT's GUID in lower case, MBR's or
    /// BSD's number.
    #[must_use]
    pub fn raw_type(&self) -> String {
        self.raw.raw_type()
    }

    /// Its own GUID, in lower case (`rawuuid`).
    #[must_use]
    pub fn raw_uuid(&self) -> String {
        format!("{}", self.unique_guid).to_ascii_lowercase()
    }

    /// The LABEL class's names for it, in the order it makes them: `gpt/`
    /// and its name (mangled to a file name, `data%20disk`) when it has a
    /// usable one, and `gptid/` and its GUID.
    #[must_use]
    pub fn label_names(&self) -> Vec<String> {
        // `g_label_gpt` tastes GPT's partitions only.
        if self.raw.scheme != geom::table::Scheme::Gpt {
            return Vec::new();
        }
        geom::label::gpt(&self.name)
            .into_iter()
            .chain(geom::label::gptid(&self.raw_uuid()))
            .collect()
    }

    /// Its other names under `/dev`, as FreeBSD's `glabel` gives them:
    /// `gptid/<guid>` (lower case), and `gpt/<label>` when it has a label
    /// that makes a file name.
    #[must_use]
    pub fn aliases(&self) -> Vec<String> {
        let mut out = self.label_names();
        out.reverse();
        out
    }
}

/// A disk's partition table, as GEOM's PART class holds it.
#[derive(Clone, Debug)]
pub struct Table {
    /// The class's table: entries, their marks, and the scheme's on-disk
    /// form.
    pub part: geom::table::Table,
    /// When its geom was made (a serial, ordered with disks').
    pub born: u64,
    /// Found by the taste when the disk was published, not later (the
    /// disk was written, or `gpart create` made it).
    pub at_publication: bool,
}

/// `kern.geom.part.check_integrity`: a table that does not fit its disk,
/// or with overlapping entries, is refused (else kept, `CORRUPT`).
pub static CHECK_INTEGRITY: AtomicBool = AtomicBool::new(true);

fn check_integrity() -> bool {
    // A setting; nothing is ordered after it.
    CHECK_INTEGRITY.load(Ordering::Relaxed)
}

/// How fast a disk spins (`d_rotation_rate`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    /// The disk does not say.
    #[default]
    Unknown,
    /// It does not spin.
    NonRotating,
    /// This many revolutions per minute.
    Rpm(u16),
}

/// What a driver knows of its disk beyond its size: what GEOM's DISK
/// class shows (`d_descr`, `d_ident`, ...).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Description {
    /// The model (`descr`).
    pub descr: String,
    /// The serial number (`ident`).
    pub ident: String,
    /// A world-wide name, if it has one (`lunid`).
    pub lunid: Option<String>,
    /// How fast it spins.
    pub rotation: Rotation,
    /// Firmware geometry: heads (0 for none).
    pub fwheads: u32,
    /// Firmware geometry: sectors per track (0 for none).
    pub fwsectors: u32,
    /// The physical sector, when larger than the logical one.
    pub stripesize: u64,
    /// Where the first physical sector starts.
    pub stripeoffset: u64,
}

/// A published disk or partition.
pub struct Disk {
    name: String,
    /// Which disk this is, of all published since boot.
    serial: u64,
    sector_size: u32,
    /// Its size in sectors, which a partition's resize changes.
    sectors: AtomicU64,
    max_transfer: usize,
    delete_max: u64,
    can_flush: bool,
    read_only: bool,
    /// A disk's partition table, while its partitions are published.
    table: SpinLock<Option<Arc<Table>>>,
    description: SpinLock<Description>,
    /// Its GEOM provider's statistics (`gstat`).
    provider_stat: Option<Arc<Stat>>,
    /// A disk's entry in the device list (`iostat`): `geom_disk`'s
    /// `d_devstat`, or its driver's.
    device_stat: Option<Arc<Stat>>,
    target: Target,
    /// [`FREE`], or what a [`MountClaim`] holds it for: [`MOUNTED`] or [`SWAP`].
    claimed: core::sync::atomic::AtomicU8,
    /// A partition withdrawn from its table (spoiled, deleted): GEOM withers its provider,
    /// and its consumers get `ENXIO`.
    withered: core::sync::atomic::AtomicBool,
    /// No partition table is looked for on it (a volume of volmode `dev`).
    untasted: bool,
}

/// [`Disk`]'s `claimed`: no claim.
const FREE: u8 = 0;
/// A file system has it mounted.
const MOUNTED: u8 = 1;
/// It is a swap device.
const SWAP: u8 = 2;

/// What holds a disk for itself: see [`Named::claim_for_mount`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// A mounted file system (`g_vfs_open`), which writes if it is read-write.
    Mount { writes: bool },
    /// A swap device (`swapongeom`).
    Swap,
}

/// A disk held for one mounted file system or swap device, until it is dropped.
/// Two mounts of one disk would each cache and rewrite the same blocks and undo each other's
/// changes, so a second claim is refused, for reading too, as `ffs_mountfs`, `mountmsdosfs`
/// and `iso_mountfs` claim the device's `si_mountpt` and fail with `EBUSY`
/// (sys/fs/msdosfs/msdosfs_vfsops.c).
#[derive(Debug)]
pub struct MountClaim {
    disk: Arc<Disk>,
    hold: Option<Hold>,
}

/// A mounted file system's access counts (`g_vfs_open`).
fn mount_access(writes: bool) -> geom::Access {
    let w = u32::from(writes);
    geom::Access::new(1, w, w)
}

impl MountClaim {
    /// Takes or gives up the writing of a mounted disk (`ffs_mount`'s update): `EPERM` if
    /// another holder refuses it. After giving it up the disk is tasted again.
    pub fn set_writable(&self, s: &Sleepable, writes: bool) -> Result<(), Errno> {
        let Some(hold) = &self.hold else {
            return Ok(());
        };
        hold.change(s, mount_access(writes))?;
        if !writes {
            rewritten(s, &self.disk);
        }
        Ok(())
    }

    /// Gives the disk up, and has it tasted again if this wrote it.
    pub fn release(mut self, s: &Sleepable) {
        let wrote = self.disk.is_written();
        self.hold = None;
        if wrote {
            rewritten(s, &self.disk);
        }
    }
}

impl Drop for MountClaim {
    fn drop(&mut self) {
        self.hold = None;
        self.disk
            .claimed
            .store(FREE, core::sync::atomic::Ordering::Release);
    }
}

/// Claims the disk for a mount or a swap device: `EBUSY` if it has one, `EPERM` if another
/// holder refuses its access counts ([`Named::access`]).
pub(crate) fn claim_for_mount(on: &Named, s: &Sleepable, by: Use) -> Result<MountClaim, Errno> {
    use core::sync::atomic::Ordering;
    let state = match by {
        Use::Mount { .. } => MOUNTED,
        Use::Swap => SWAP,
    };
    on.claimed
        .compare_exchange(FREE, state, Ordering::AcqRel, Ordering::Relaxed)
        .map_err(|_| Errno::EBUSY)?;
    // Dropped on a failure, which gives the flag back.
    let mut claim = MountClaim {
        disk: Arc::clone(on),
        hold: None,
    };
    // No file system over bytes a kernel dump may write (docs/kernel/dumps.md §7). Asked with the
    // claim taken, as a dump device is configured first and then asks for claims, so one of
    // two at once sees the other. Swap may share the device: a dump is written when no page
    // will be read back, and FreeBSD's `rc` makes one partition both.
    if state == MOUNTED && crate::dump::overlaps(on) {
        return Err(Errno::EBUSY);
    }
    claim.hold = match by {
        Use::Mount { writes } => Some(on.access(s, Who::Mount, mount_access(writes))?),
        Use::Swap => Some(on.access(s, Who::Swap, geom::Access::new(1, 1, 0))?),
    };
    Ok(claim)
}

/// What the last writer's close of `disk` brings: a taste of its table, and of its names.
fn rewritten(s: &Sleepable, disk: &Arc<Disk>) {
    if disk.is_written() {
        return;
    }
    retaste(s, disk);
    if disk.partition_index().is_some() {
        relabel(s, disk);
    }
}

/// The serial number of the next disk or partition made.
static SERIAL: AtomicU64 = AtomicU64::new(1);

fn next_serial() -> u64 {
    // Only uniqueness matters.
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

impl core::fmt::Debug for Disk {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Disk")
            .field("name", &self.name)
            .field("sectors", &self.sectors())
            .finish_non_exhaustive()
    }
}

/// The published disks and partitions.
static DISKS: SpinLock<Vec<Arc<Disk>>> = SpinLock::new(Vec::new());

/// Some disk's list waits for memory: set after the list's own flag.
static STARVED: AtomicBool = AtomicBool::new(false);
static STARVED_WAKE: WaitQueue = WaitQueue::new();

/// How long a list waits for memory before it is submitted again.
const RETRY_MS: u64 = 10;

/// Has the list `starved` belongs to tried again, if `rest` says that memory was short.
fn note_rest(rest: Rest, starved: &AtomicBool) {
    if rest == Rest::NoMemory {
        starved.store(true, Ordering::Relaxed);
        // Release: whoever sees this sees the list's flag.
        STARVED.store(true, Ordering::Release);
        STARVED_WAKE.wake_all();
    }
}

/// Starts the thread that runs [`retry_starved`], when the first disk is published: at the
/// time it is needed there is no memory to start it with.
fn start_retrying() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !STARTED.swap(true, Ordering::Relaxed)
        && sched::spawn("disk retry", sched::Priority::KERNEL, retry_starved).is_err()
    {
        // The next disk published tries again.
        STARTED.store(false, Ordering::Relaxed);
    }
}

/// Submits what waits for memory again, every [`RETRY_MS`] until none does. It allocates
/// nothing itself.
fn retry_starved(s: &Sleepable) {
    loop {
        STARVED_WAKE.wait_until(s, || STARVED.load(Ordering::Acquire));
        bus::manager().sleep_ms(s, RETRY_MS);
        // Before the lists are looked at: one that starves meanwhile sets it again.
        STARVED.swap(false, Ordering::AcqRel);
        // By serial number, as the list may change between two steps.
        let mut last = 0;
        while let Some(disk) = disk_after(last) {
            last = disk.serial;
            if let Target::Device { starved, .. } = &disk.target {
                for (q, starved) in starved.iter().enumerate() {
                    if starved.swap(false, Ordering::Relaxed) {
                        disk.resume(s, q);
                    }
                }
            }
        }
    }
}

/// The disk with the lowest serial number above `serial`.
fn disk_after(serial: u64) -> Option<Arc<Disk>> {
    let disks = DISKS.lock();
    let after = disks.iter().filter(|d| d.serial > serial);
    after.min_by_key(|d| d.serial).cloned()
}

/// Units handed out by [`alloc_unit`]: (name, unit).
static UNITS: SpinLock<Vec<(&'static str, u32)>> = SpinLock::new(Vec::new());

/// The lowest free unit for disks named `name` (`nda`, `ada`), for disks
/// whose unit is not their driver's (as CAM numbers its peripherals).
/// Freed when the disk is withdrawn.
#[must_use]
pub fn alloc_unit(name: &'static str) -> u32 {
    let mut units = UNITS.lock();
    let unit = (0..)
        .find(|u| !units.iter().any(|&(n, v)| n == name && v == *u))
        .unwrap_or(0);
    units.push((name, unit));
    unit
}

/// The lowest free CAM bus number (`scbusN`): CAM numbers each bus as it
/// registers (an AHCI channel, a USB disk), lowest free first. Held until
/// [`free_bus`].
#[must_use]
pub fn alloc_bus() -> u32 {
    alloc_unit("scbus")
}

/// Frees a bus number from [`alloc_bus`].
pub fn free_bus(bus: u32) {
    UNITS.lock().retain(|&(n, u)| !(n == "scbus" && u == bus));
}

/// Takes unit `unit` for disks named `name`, if it is free (a unit the
/// user chose, as `mdconfig -u` does). Freed when the disk is withdrawn.
#[must_use]
pub fn reserve_unit(name: &'static str, unit: u32) -> bool {
    let mut units = UNITS.lock();
    if units.iter().any(|&(n, v)| n == name && v == unit) {
        return false;
    }
    units.push((name, unit));
    true
}

impl Disk {
    /// Its name (`vtbd0`, `vtbd0p1`).
    #[must_use]
    #[inline]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Logical sector size in bytes.
    #[must_use]
    #[inline]
    pub fn sector_size(&self) -> u32 {
        self.sector_size
    }

    /// Size in sectors.
    #[must_use]
    pub fn sectors(&self) -> u64 {
        // Only its value matters; a resize orders nothing else.
        self.sectors.load(Ordering::Relaxed)
    }

    /// Whether it (or the disk it is a partition of) was withdrawn: its
    /// I/O fails with [`BioError::Gone`].
    #[must_use]
    pub fn is_gone(&self) -> bool {
        match &self.target {
            Target::Device { queues, .. } => queues.lock().is_none(),
            Target::Partition { parent, .. } => self.is_withered() || parent.is_gone(),
        }
    }

    fn is_withered(&self) -> bool {
        // Only its value matters: a request already past it completes on the disk.
        self.withered.load(Ordering::Relaxed)
    }

    /// Whether writes to it are refused.
    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Size in bytes.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.sectors() * u64::from(self.sector_size)
    }

    /// The largest transfer one request may make, in bytes.
    #[must_use]
    #[inline]
    pub fn max_transfer(&self) -> usize {
        self.max_transfer
    }

    /// Which disk or partition this is, of all published since boot (a
    /// new one, if the same disk comes back).
    #[must_use]
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// A disk's partition table, while its partitions are published.
    #[must_use]
    pub fn table(&self) -> Option<Arc<Table>> {
        self.table.lock().clone()
    }

    /// What its driver says of it ([`Self::describe`]); a partition's
    /// disk's.
    #[must_use]
    pub fn description(&self) -> Description {
        match &self.target {
            Target::Partition { parent, .. } => parent.description(),
            Target::Device { .. } => self.description.lock().clone(),
        }
    }

    /// Records what its driver knows of it.
    pub fn describe(&self, d: Description) {
        *self.description.lock() = d;
    }

    /// Whether requests that wait for the driver are kept in the order the disk's head
    /// meets them, not the order they came in. A driver says so for a disk that spins or
    /// may: CAM's `ada` and `da` sort unless the disk reports that it does not rotate
    /// (`cam_iosched_set_sort_queue` in `adaregister` and `dadone_probebdc`), and `nda` and
    /// `vtblk` never do. `kern.cam.sort_io_queues` set to 0 turns it off for all. A
    /// partition has no queue of its own.
    pub fn set_sorted(&self, on: bool) {
        if let Target::Device { sorted, .. } = &self.target {
            sorted.store(on, Ordering::Relaxed);
        }
    }

    /// What its entry in the device list says of it, for a driver whose
    /// FreeBSD counterpart makes its own (CAM's `nda`, `ada`, `da`)
    /// rather than `geom_disk`'s.
    pub fn set_devstat(&self, kind: devstat::Kind) {
        if let Some(s) = &self.device_stat {
            s.set_kind(kind);
        }
    }

    /// For a partition: its parent and GPT entry.
    #[must_use]
    pub fn partition(&self) -> Option<(&Arc<Disk>, PartitionEntry)> {
        match &self.target {
            Target::Partition { parent, state, .. } => Some((parent, state.lock().entry.clone())),
            Target::Device { .. } => None,
        }
    }

    /// For a partition: its parent, and its index in the table (`p1` is
    /// 0), without copying its entry.
    #[must_use]
    pub fn partition_index(&self) -> Option<(&Arc<Disk>, u32)> {
        match &self.target {
            Target::Partition { parent, state, .. } => Some((parent, state.lock().entry.index)),
            Target::Device { .. } => None,
        }
    }

    /// For a partition: when it was published (with the others of its
    /// batch), and when its LABEL names were tasted.
    #[must_use]
    pub fn partition_times(&self) -> Option<(u64, u64)> {
        match &self.target {
            Target::Partition { batch, state, .. } => Some((*batch, state.lock().labeled)),
            Target::Device { .. } => None,
        }
    }

    /// A partition's LABEL class names, in the order the class makes them
    /// (`gpt/…`, then `gptid/…`), as last tasted; none for a disk.
    #[must_use]
    pub fn label_names(&self) -> Vec<String> {
        match &self.target {
            Target::Partition { state, .. } => state.lock().labels.clone(),
            Target::Device { .. } => Vec::new(),
        }
    }

    /// Its other names under `/dev`, as FreeBSD's `glabel` gives them:
    /// `gptid/<guid>`, and `gpt/<label>` when it has a label that makes a
    /// file name.
    #[must_use]
    pub fn aliases(&self) -> Vec<String> {
        let mut out = self.label_names();
        out.reverse();
        out
    }

    fn check(&self, bio: &Bio) -> Result<(), BioError> {
        if bio.op == BioOp::Flush {
            return if self.can_flush {
                Ok(())
            } else {
                Err(BioError::NotSupported)
            };
        }
        if matches!(bio.op, BioOp::Write | BioOp::Delete(_)) && self.read_only {
            return Err(BioError::ReadOnly);
        }
        if matches!(bio.op, BioOp::Delete(_)) && self.delete_max == 0 {
            return Err(BioError::NotSupported);
        }
        let ss = u64::from(self.sector_size);
        let len = bio.len() as u64;
        let fits = bio
            .offset
            .checked_add(len)
            .is_some_and(|end| end <= self.bytes());
        if !fits || !bio.offset.is_multiple_of(ss) || !len.is_multiple_of(ss) || len == 0 {
            return Err(BioError::Invalid);
        }
        let most = match bio.op {
            BioOp::Delete(_) => self.delete_max,
            _ => self.max_transfer as u64,
        };
        if len > most {
            return Err(BioError::Invalid);
        }
        Ok(())
    }

    /// Sends `bio` to the disk (FreeBSD's `g_io_request`), counting it
    /// on the way (its provider's statistics, then the disk's).
    pub fn strategy(&self, s: &Sleepable, mut bio: Bio) {
        if let Err(e) = self.check(&bio) {
            bio.complete(Err(e));
            return;
        }
        if let Some(st) = &self.provider_stat {
            let now = bio.trail.started().unwrap_or_else(devstat::now);
            bio.trail.start(st, now);
        }
        match &self.target {
            Target::Partition { parent, first, .. } => {
                if self.is_withered() {
                    bio.complete(Err(BioError::Gone));
                    return;
                }
                bio.offset += first;
                parent.strategy(s, bio);
            }
            Target::Device {
                queues,
                gate,
                deferred,
                sorted,
                starved,
                room,
            } => {
                let Ok(_inside) = gate.enter() else {
                    bio.complete(Err(BioError::Gone));
                    return;
                };
                // Inside the gate the queues are there: withdrawal drops
                // them only after draining it. (Cloned in its own
                // statement: no spinlock across `submit`.)
                let queues = queues.lock().clone();
                let Some(queues) = queues else {
                    bio.complete(Err(BioError::Gone));
                    return;
                };
                if let Some(st) = &self.device_stat {
                    let now = bio.trail.started().unwrap_or_else(devstat::now);
                    bio.trail.start(st, now);
                }
                let q = sched::this_cpu().id().index() % deferred.len();
                let mut waiting = deferred[q].lock(s);
                // Whoever may allocate grows the list past what is kept for those that may
                // not, so theirs never does.
                if !bio.is_reserved() {
                    // Only its value matters.
                    let more = 1 + room.load(Ordering::Relaxed);
                    waiting.reserve(more);
                }
                // Behind anything already waiting, to keep order, or where the head meets it.
                // Only its value matters.
                waiting.push(
                    bio,
                    sorted.load(Ordering::Relaxed) && crate::bioq::cam_sorts(),
                );
                if waiting.len() == 1 {
                    let rest = queues.submit(s, q, &mut waiting);
                    note_rest(rest, &starved[q]);
                }
            }
        }
    }

    /// A request for the disk's driver (`d_ioctl`, which GEOM's DISK
    /// class calls for what it does not answer itself): `None` if it has
    /// none, as for a partition.
    pub fn driver_ioctl(
        &self,
        s: &Sleepable,
        req: u32,
        arg: &mut [u8],
    ) -> Option<Result<(), Errno>> {
        let Target::Device { queues, gate, .. } = &self.target else {
            return None;
        };
        let Ok(_inside) = gate.enter() else {
            return Some(Err(Errno::ENXIO));
        };
        // Cloned in its own statement: no spinlock across the call.
        let queues = queues.lock().clone();
        queues?.ioctl(s, req, arg)
    }

    /// The disk its driver serves.
    pub(crate) fn root(self: &Arc<Self>) -> Arc<Disk> {
        match &self.target {
            Target::Device { .. } => Arc::clone(self),
            Target::Partition { parent, .. } => parent.root(),
        }
    }

    /// Tells its driver that whether the disk is held changed ([`DiskQueues::holds_changed`]).
    pub(crate) fn holds_changed(&self, s: Option<&Sleepable>) -> Result<(), Errno> {
        let Target::Device { queues, gate, .. } = &self.target else {
            return Ok(());
        };
        let Ok(_inside) = gate.enter() else {
            return Ok(());
        };
        // Cloned in its own statement: no spinlock across the call.
        let queues = queues.lock().clone();
        match queues {
            Some(q) => q.holds_changed(s),
            None => Ok(()),
        }
    }

    /// The disk its driver serves, and where this one starts on it, in bytes.
    pub(crate) fn dump_root(self: &Arc<Self>) -> (Arc<Disk>, u64) {
        match &self.target {
            Target::Device { .. } => (Arc::clone(self), 0),
            Target::Partition { parent, first, .. } => {
                let (root, at) = parent.dump_root();
                (root, at + first)
            }
        }
    }

    /// Whether a file system holds it.
    pub(crate) fn is_mounted(&self) -> bool {
        self.claimed.load(Ordering::Acquire) == MOUNTED
    }

    /// Where a dump to this disk starts on the disk its driver serves: its partitions' offsets
    /// added, 0 for a whole disk; `None` if it is not served by a driver.
    pub(crate) fn dump_first(&self) -> Option<u64> {
        match &self.target {
            Target::Device { .. } => Some(0),
            Target::Partition { parent, first, .. } => Some(parent.dump_first()? + first),
        }
    }

    /// The driver's way to write this disk in a panic (see [`DiskQueues::dump_target`]).
    pub(crate) fn dump_target(&self, s: &Sleepable) -> Option<Box<dyn crate::dump::DumpTarget>> {
        match &self.target {
            Target::Partition { parent, .. } => parent.dump_target(s),
            Target::Device { queues, gate, .. } => {
                let _inside = gate.enter().ok()?;
                let queues = queues.lock().clone();
                queues?.dump_target(s)
            }
        }
    }

    /// Makes room on the disk's lists for `n` more requests of a caller that must not
    /// allocate to send them ([`Bio::shared`]), until [`Self::unreserve_room`].
    pub fn reserve_room(&self, s: &Sleepable, n: usize) {
        match &self.target {
            Target::Partition { parent, .. } => parent.reserve_room(s, n),
            Target::Device { deferred, room, .. } => {
                let all = room.fetch_add(n, Ordering::Relaxed) + n;
                for list in deferred {
                    list.lock(s).reserve(all);
                }
            }
        }
    }

    /// Gives back room [`Self::reserve_room`] made.
    pub fn unreserve_room(&self, n: usize) {
        match &self.target {
            Target::Partition { parent, .. } => parent.unreserve_room(n),
            Target::Device { room, .. } => {
                room.fetch_sub(n, Ordering::Relaxed);
            }
        }
    }

    /// Resubmits what waits on queue `q`. The driver calls it when a
    /// completion has made room, with none of its own locks held.
    pub fn resume(&self, s: &Sleepable, q: usize) {
        let Target::Device {
            queues,
            gate,
            deferred,
            starved,
            ..
        } = &self.target
        else {
            return;
        };
        let Ok(_inside) = gate.enter() else { return };
        let Some(list) = deferred.get(q) else { return };
        // Cloned in its own statement: the spinlock must not be held
        // across `submit`, which sleeps on the driver's lock.
        let queues = queues.lock().clone();
        let Some(queues) = queues else { return };
        let mut waiting = list.lock(s);
        if !waiting.is_empty() {
            let rest = queues.submit(s, q, &mut waiting);
            note_rest(rest, &starved[q]);
        }
    }

    fn sync(
        &self,
        s: &Sleepable,
        op: BioOp,
        offset: u64,
        buf: Vec<u8>,
    ) -> (Vec<u8>, Result<(), BioError>) {
        let hook = WAIT_HOOK.get();
        let start = hook.map_or(0, |h| (h.now)());
        let (bio, waiter) = Waiter::bio(op, offset, buf);
        self.strategy(s, bio);
        let r = waiter.wait(s);
        if let Some(h) = hook {
            (h.waited)((h.now)().saturating_sub(start));
        }
        r
    }

    /// Reads `len` bytes at `offset`, in requests of at most the disk's
    /// largest transfer, all sent before any is waited for.
    pub fn read(&self, s: &Sleepable, offset: u64, len: usize) -> Result<Vec<u8>, BioError> {
        Ok(self
            .read_parts(s, &[(offset, len)])?
            .pop()
            .unwrap_or_default())
    }

    /// Reads each of `parts` (offset and length), every request sent
    /// before the first is waited for, so the disk works on them together
    /// (as FreeBSD's clustered reads are in flight at once). Returns each
    /// part's bytes.
    pub fn read_parts(
        &self,
        s: &Sleepable,
        parts: &[(u64, usize)],
    ) -> Result<Vec<Vec<u8>>, BioError> {
        let pending = self.start_read_parts(s, parts);
        self.finish_reads(s, pending)
    }

    /// Sends the reads of [`Self::read_parts`] and returns without waiting:
    /// [`Self::finish_reads`] waits (read-ahead goes on meanwhile).
    pub fn start_read_parts(&self, s: &Sleepable, parts: &[(u64, usize)]) -> PendingReads {
        let chunk = self.max_transfer.max(self.sector_size as usize);
        let started = self.start_hooked(|| {
            let mut waiters = Vec::new();
            for &(offset, len) in parts {
                let mut done = 0;
                while done < len {
                    let n = chunk.min(len - done);
                    let at = offset + done as u64;
                    let (bio, w) = Waiter::bio(BioOp::Read, at, alloc::vec![0; n]);
                    self.strategy(s, bio);
                    waiters.push(w);
                    done += n;
                }
            }
            waiters
        });
        PendingReads {
            started,
            lens: parts.iter().map(|&(_, len)| len).collect(),
        }
    }

    /// Sends reads of each of `parts` (offset, and the buffer it is read
    /// into: lent pages) and returns without waiting;
    /// [`Self::finish_reads_into`] waits. Each request lets its part of
    /// the buffer go as it completes.
    pub fn start_reads_into(&self, s: &Sleepable, parts: Vec<(u64, IoBuf)>) -> PendingFills {
        let chunk = self
            .max_transfer
            .max(usize::try_from(self.sector_size).unwrap_or(0));
        let n = parts.iter().map(|(_, b)| b.len().div_ceil(chunk)).sum();
        let state = Arc::new(Fills {
            left: SpinLock::new((n, Ok(()))),
            done: WaitQueue::new(),
        });
        let ((), begun) = self.start_hooked(|| {
            for (offset, buf) in parts {
                let mut from = 0;
                while from < buf.len() {
                    let len = chunk.min(buf.len() - from);
                    let at = offset + u64::try_from(from).unwrap_or(u64::MAX);
                    let back = Arc::clone(&state);
                    let bio = Bio::new(BioOp::Read, at, buf.slice(from, len), move |buf, r| {
                        drop(buf);
                        let mut left = back.left.lock();
                        left.0 -= 1;
                        if let Err(e) = r {
                            left.1 = left.1.and(Err(e));
                        }
                        drop(left);
                        back.done.wake_all();
                    });
                    self.strategy(s, bio);
                    from += len;
                }
            }
        });
        PendingFills { state, begun }
    }

    /// Waits for reads [`Self::start_reads_into`] sent: the first failure,
    /// if any.
    pub fn finish_reads_into(&self, s: &Sleepable, pending: PendingFills) -> Result<(), BioError> {
        let PendingFills { state, begun } = pending;
        state.done.wait_until(s, || state.left.lock().0 == 0);
        if let Some(h) = WAIT_HOOK.get() {
            (h.waited)((h.now)().saturating_sub(begun));
        }
        state.left.lock().1
    }

    /// Waits for reads [`Self::start_read_parts`] sent: each part's bytes.
    pub fn finish_reads(
        &self,
        s: &Sleepable,
        pending: PendingReads,
    ) -> Result<Vec<Vec<u8>>, BioError> {
        let PendingReads { started, lens } = pending;
        let mut out = Vec::with_capacity(lens.len());
        let mut results = self.wait_all(s, started).into_iter();
        let mut failed = None;
        for len in lens {
            let mut part = Vec::with_capacity(len);
            while part.len() < len {
                let Some((buf, r)) = results.next() else {
                    break;
                };
                if let Err(e) = r {
                    failed.get_or_insert(e);
                }
                if part.is_empty() && buf.len() == len {
                    part = buf;
                } else {
                    part.extend_from_slice(&buf);
                }
            }
            out.push(part);
        }
        failed.map_or(Ok(out), Err)
    }

    /// Writes `data` at `offset`, in requests of at most the disk's largest
    /// transfer, all sent before any is waited for.
    pub fn write(&self, s: &Sleepable, offset: u64, data: &[u8]) -> Result<(), BioError> {
        self.write_parts(s, &[(offset, data)])
    }

    /// Sends `piece` at `at` from a copy of it. Short of a block of memory
    /// that size (the heap needs pages in a row), it goes in halves, down
    /// to a sector's worth, instead of failing the machine.
    fn send_copy(&self, s: &Sleepable, at: u64, piece: &[u8], waiters: &mut Vec<Arc<Waiter>>) {
        let mut copy = Vec::new();
        let small = piece.len() <= usize::try_from(self.sector_size).unwrap_or(512).max(4096);
        if small || copy.try_reserve_exact(piece.len()).is_ok() {
            copy.extend_from_slice(piece);
            let (bio, w) = Waiter::bio(BioOp::Write, at, copy);
            self.strategy(s, bio);
            waiters.push(w);
            return;
        }
        // A multiple of the sector size, so both halves start on a sector.
        let sector = usize::try_from(self.sector_size).unwrap_or(512).max(1);
        let half = (piece.len() / 2).div_ceil(sector) * sector;
        let (a, b) = piece.split_at(half.min(piece.len()));
        self.send_copy(s, at, a, waiters);
        if !b.is_empty() {
            self.send_copy(s, at + a.len() as u64, b, waiters);
        }
    }

    /// Writes each of `parts` (offset and bytes), every request sent
    /// before the first is waited for.
    pub fn write_parts(&self, s: &Sleepable, parts: &[(u64, &[u8])]) -> Result<(), BioError> {
        let chunk = self.max_transfer.max(self.sector_size as usize);
        let waiters = self.start_hooked(|| {
            let mut waiters = Vec::new();
            for &(offset, data) in parts {
                for (i, piece) in data.chunks(chunk).enumerate() {
                    let at = offset + (i * chunk) as u64;
                    self.send_copy(s, at, piece, &mut waiters);
                }
            }
            waiters
        });
        self.wait_all(s, waiters)
            .into_iter()
            .find_map(|(_, r)| r.err())
            .map_or(Ok(()), Err)
    }

    /// Writes `data` (owned, or a file's pages lent) at `offset` without
    /// waiting (FreeBSD's `bawrite`):
    /// `done` runs once every request is done, with the first failure if
    /// any, in whatever context completes the last (a driver's interrupt
    /// thread, or here if the disk refuses at once). It must not sleep.
    pub fn start_write(
        &self,
        s: &Sleepable,
        offset: u64,
        data: IoBuf,
        done: impl FnOnce(Result<(), BioError>) + Send + 'static,
    ) {
        let chunk = self
            .max_transfer
            .max(usize::try_from(self.sector_size).unwrap_or(0));
        if data.len() <= chunk {
            self.strategy(
                s,
                Bio::new(BioOp::Write, offset, data, move |buf, r| {
                    // The bytes (maybe a file's pages, lent) go first.
                    drop(buf);
                    done(r);
                }),
            );
            return;
        }
        // Several requests: the last to finish reports.
        type Done = Box<dyn FnOnce(Result<(), BioError>) + Send>;
        type Left = (usize, Result<(), BioError>, Option<Done>);
        let left: Arc<SpinLock<Left>> = Arc::new(SpinLock::new((
            data.len().div_ceil(chunk),
            Ok(()),
            Some(Box::new(done)),
        )));
        for i in 0..data.len().div_ceil(chunk) {
            let from = i * chunk;
            let at = offset + u64::try_from(from).unwrap_or(u64::MAX);
            // A lent run's pieces stay lent.
            let piece = data.slice(from, chunk.min(data.len() - from));
            let left = Arc::clone(&left);
            let bio = Bio::new(BioOp::Write, at, piece, move |buf, r| {
                drop(buf);
                let finish = {
                    let mut l = left.lock();
                    l.0 -= 1;
                    if let Err(e) = r {
                        l.1 = l.1.and(Err(e));
                    }
                    if l.0 == 0 {
                        l.2.take().map(|f| (f, l.1))
                    } else {
                        None
                    }
                };
                if let Some((f, r)) = finish {
                    f(r);
                }
            });
            self.strategy(s, bio);
        }
    }

    /// Runs `start`, which sends requests, noting when for the wait hook
    /// (which [`Self::wait_all`] then tells).
    fn start_hooked<T>(&self, start: impl FnOnce() -> T) -> (T, u64) {
        let begun = WAIT_HOOK.get().map_or(0, |h| (h.now)());
        (start(), begun)
    }

    /// Waits for every request sent, in order.
    fn wait_all(
        &self,
        s: &Sleepable,
        (waiters, begun): (Vec<Arc<Waiter>>, u64),
    ) -> Vec<(Vec<u8>, Result<(), BioError>)> {
        let out = waiters.iter().map(|w| w.wait(s)).collect();
        if let Some(h) = WAIT_HOOK.get() {
            (h.waited)((h.now)().saturating_sub(begun));
        }
        out
    }

    /// The most one delete request may carry, 0 if the disk cannot delete
    /// (`GEOM::candelete`).
    #[must_use]
    pub fn delete_max(&self) -> u64 {
        self.delete_max
    }

    /// Deletes (trims) `len` bytes at `offset`, both whole sectors, in requests of at most
    /// [`Self::delete_max`].
    pub fn delete(&self, s: &Sleepable, offset: u64, len: u64) -> Result<(), BioError> {
        if self.delete_max == 0 {
            return Err(BioError::NotSupported);
        }
        let mut done = 0;
        while done < len {
            let n = (len - done).min(self.delete_max);
            self.sync(s, BioOp::Delete(n), offset + done, Vec::new())
                .1?;
            done += n;
        }
        Ok(())
    }

    /// Makes earlier writes durable.
    pub fn flush(&self, s: &Sleepable) -> Result<(), BioError> {
        self.sync(s, BioOp::Flush, 0, Vec::new()).1
    }
}

/// Reads sent and not yet waited for ([`Disk::start_read_parts`]).
/// Dropping them is safe: each request keeps its own buffer until done.
pub struct PendingReads {
    started: (Vec<Arc<Waiter>>, u64),
    lens: Vec<usize>,
}

/// Reads into lent buffers sent and not yet waited for
/// ([`Disk::start_reads_into`]). Dropping them is safe: each request
/// keeps its part of the buffer until done.
pub struct PendingFills {
    state: Arc<Fills>,
    begun: u64,
}

/// What reads into lent buffers share: requests left, and the first
/// failure.
struct Fills {
    left: SpinLock<(usize, Result<(), BioError>)>,
    done: WaitQueue,
}

impl core::fmt::Debug for PendingFills {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PendingFills({} left)", self.state.left.lock().0)
    }
}

impl core::fmt::Debug for PendingReads {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PendingReads({} requests)", self.started.0.len())
    }
}

/// Told of each synchronous request's wait, for profiling.
#[derive(Clone, Copy, Debug)]
pub struct WaitHook {
    /// Nanoseconds since some start.
    pub now: fn() -> u64,
    /// A synchronous request took this many nanoseconds, its waiter's
    /// call chain still on the stack.
    pub waited: fn(u64),
}

static WAIT_HOOK: sync::Once<WaitHook> = sync::Once::new();

/// Has every synchronous request report its wait to `hook` from now on.
pub fn set_wait_hook(hook: WaitHook) {
    let _ = WAIT_HOOK.set(hook);
}

/// FreeBSD's announcement size: MB under 10 GB, else GB.
fn size_text(bytes: u64) -> String {
    let mb = bytes >> 20;
    if mb >= 10 * 1024 {
        format!("{}GB", mb >> 10)
    } else {
        format!("{mb}MB")
    }
}

/// A disk's provider, as the PART class reads and writes it.
struct DiskIo<'a> {
    s: &'a Sleepable,
    disk: &'a Disk,
}

/// A failed request's error number.
#[must_use]
pub fn bio_errno(e: BioError) -> abi::errno::Errno {
    use abi::errno::Errno;
    match e {
        BioError::Io => Errno::EIO,
        BioError::Gone => Errno::ENXIO,
        BioError::Invalid => Errno::EINVAL,
        BioError::ReadOnly => Errno::EROFS,
        BioError::NotSupported => Errno::EOPNOTSUPP,
    }
}

impl geom::table::Io for DiskIo<'_> {
    fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, abi::errno::Errno> {
        self.disk.read(self.s, offset, len).map_err(bio_errno)
    }

    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), abi::errno::Errno> {
        self.disk.write(self.s, offset, data).map_err(bio_errno)
    }

    fn log(&mut self, line: &str) {
        bus::manager().log(format_args!("{line}"));
    }
}

impl Disk {
    /// Its size and geometry, as the PART class sees its provider.
    #[must_use]
    pub fn media(&self) -> geom::table::Media {
        let d = self.description();
        let (fwheads, fwsectors) = self.firmware();
        geom::table::Media {
            mediasize: self.bytes(),
            sectorsize: self.sector_size,
            stripesize: d.stripesize,
            stripeoffset: d.stripeoffset,
            fwheads,
            fwsectors,
        }
    }

    /// What its provider answers for `GEOM::fwheads` and
    /// `GEOM::fwsectors`: a disk's driver's geometry, a partition's
    /// table's (`g_part_start`), which is its disk's when that has one.
    #[must_use]
    pub fn firmware(&self) -> (u32, u32) {
        let mut fw = {
            let d = self.description();
            (d.fwheads, d.fwsectors)
        };
        // From the disk down: each table's geometry is its provider's
        // when that reports one, else its own (a loop, not a recursion).
        let mut chain = Vec::new();
        let mut cur = self;
        while let Target::Partition { parent, .. } = &cur.target {
            chain.push(Arc::clone(parent));
            cur = parent;
        }
        for t in chain.iter().rev().filter_map(|p| p.table()) {
            if fw.0 == 0 || fw.1 == 0 {
                fw = (t.part.heads, t.part.sectors);
            }
        }
        fw
    }

    /// Reads and writes it for the PART class.
    pub fn io<'a>(&'a self, s: &'a Sleepable) -> impl geom::table::Io + 'a {
        DiskIo { s, disk: self }
    }
}

/// A partition of `disk` for table entry `e`, made in `batch`.
fn new_partition(disk: &Arc<Disk>, e: &geom::table::Entry, batch: u64) -> Arc<Disk> {
    let entry = PartitionEntry::of(e);
    let serial = next_serial();
    Arc::new(Disk {
        name: format!("{}{}", disk.name, e.name()),
        serial,
        sector_size: disk.sector_size,
        sectors: AtomicU64::new(e.end - e.start + 1),
        max_transfer: disk.max_transfer,
        delete_max: disk.delete_max,
        can_flush: disk.can_flush,
        read_only: disk.read_only,
        table: SpinLock::new(None),
        description: SpinLock::new(Description::default()),
        provider_stat: devstat::for_provider(serial),
        device_stat: None,
        claimed: core::sync::atomic::AtomicU8::new(FREE),
        withered: core::sync::atomic::AtomicBool::new(false),
        untasted: false,
        target: Target::Partition {
            parent: Arc::clone(disk),
            first: e.start * u64::from(disk.sector_size),
            state: Box::new(SpinLock::new(PartitionState {
                labels: entry.label_names(),
                entry,
                labeled: batch,
            })),
            batch,
        },
    })
}

/// Where `disk` nests (`PART::depth`, `PART::scheme`): 0 and none for
/// a disk; `None` for a partition nothing may nest in (`PART::isleaf`).
fn nesting(disk: &Disk) -> Option<(u32, Option<geom::table::Scheme>)> {
    match &disk.target {
        Target::Device { .. } => Some((0, None)),
        Target::Partition { parent, .. } => {
            let t = parent.table()?;
            let depth = t.part.depth + 1;
            (!t.part.isleaf && depth < MAX_DEPTH).then_some((depth, Some(t.part.scheme)))
        }
    }
}

/// How deep tables nest at most. The schemes' own rules stop sooner (GPT
/// only on a disk, MBR never in MBR, nothing in a BSD partition: three
/// levels); this bound holds whatever a disk says.
const MAX_DEPTH: u32 = 4;

/// Publishes the partitions a taste of `disk` finds, if it has a table
/// (`g_part_taste`), and tastes them in turn, oldest first, as GEOM's
/// event queue does (a loop: what a disk holds decides how many).
fn publish_table(s: &Sleepable, disk: &Arc<Disk>, retasted: bool) {
    let mut queue = VecDeque::new();
    queue.push_back((Arc::clone(disk), retasted));
    while let Some((d, retasted)) = queue.pop_front() {
        let Some((table, parts)) = taste_one(s, &d, retasted) else {
            continue;
        };
        // Read with no lock held; kept only if the disk is still as it was read.
        let _list = LIST.lock(s);
        if d.table().is_some() || d.is_written() || !is_listed(&d) {
            continue;
        }
        *d.table.lock() = Some(table);
        DISKS.lock().extend(parts.iter().cloned());
        for p in parts {
            tell(s, Event::Published(&p));
            queue.push_back((p, false));
        }
    }
}

fn is_listed(disk: &Arc<Disk>) -> bool {
    DISKS.lock().iter().any(|d| Arc::ptr_eq(d, disk))
}

/// Tastes `disk` once: the table found and its partitions. Its own function, and the
/// announcing not in it: reading a table takes a frame of some 3 KiB, which
/// would otherwise stay on a 16 KiB kernel stack under every subscriber's
/// handler (devfs's, with its tree insert) and overflow it in a release build.
#[inline(never)]
fn taste_one(
    s: &Sleepable,
    disk: &Arc<Disk>,
    retasted: bool,
) -> Option<(Arc<Table>, Vec<Arc<Disk>>)> {
    let (depth, parent) = nesting(disk)?;
    let media = disk.media();
    let part = geom::table::taste(
        &media,
        &disk.name,
        &mut disk.io(s),
        check_integrity(),
        depth,
        parent,
    )?;
    let born = next_serial();
    let parts: Vec<Arc<Disk>> = part
        .providers()
        .map(|e| new_partition(disk, e, born))
        .collect();
    let table = Arc::new(Table {
        part,
        born,
        at_publication: !retasted,
    });
    Some((table, parts))
}

/// Removes `disk`'s partitions, and theirs, from the published disks.
fn take_descendants(disk: &Arc<Disk>) -> Vec<Arc<Disk>> {
    let mut disks = DISKS.lock();
    let mut gone: Vec<Arc<Disk>> = Vec::new();
    loop {
        let before = gone.len();
        disks.retain(|d| {
            let child = matches!(&d.target, Target::Partition { parent, .. }
                if Arc::ptr_eq(parent, disk) || gone.iter().any(|g| Arc::ptr_eq(parent, g)));
            if child {
                gone.push(Arc::clone(d));
            }
            !child
        });
        if gone.len() == before {
            for d in &gone {
                d.withered.store(true, Ordering::Relaxed);
            }
            return gone;
        }
    }
}

/// Gives a whole disk a new size (`g_resize_provider`, for a memory
/// disk's `mdconfig -r`): requests are held to it from here on. A table
/// on it is not read again; its partitions keep their places, and one
/// that now ends past the disk fails its requests there.
pub fn resize(s: &Sleepable, disk: &Arc<Disk>, sectors: u64) {
    // Only its value matters, as for `sectors()`.
    if disk.sectors.swap(sectors, Ordering::Relaxed) == sectors {
        return;
    }
    // A dump window was fixed at configuration.
    crate::dump::forget(disk, "resized");
    for p in partitions(disk) {
        crate::dump::forget(&p, "its disk was resized");
    }
    crate::hold::tell_resized(s, disk);
}

/// Gives `disk` table `t` (a control request's work on it), or none
/// (its geom withers), and has its partitions follow: those of entries
/// gone are withdrawn, those of new entries published
/// (`g_part_new_provider`), and the others changed in place: their
/// entries, and their sizes (`g_resize_provider`).
pub fn set_table(s: &Sleepable, disk: &Arc<Disk>, t: Option<geom::table::Table>) {
    let list = LIST.lock(s);
    {
        let mut table = disk.table.lock();
        match (t, table.as_mut()) {
            (None, _) => *table = None,
            (Some(t), Some(cur)) => Arc::make_mut(cur).part = t,
            (Some(t), None) => {
                *table = Some(Arc::new(Table {
                    part: t,
                    born: next_serial(),
                    at_publication: false,
                }));
            }
        }
    }
    let new = sync(s, disk);
    drop(list);
    for p in &new {
        publish_table(s, p, false);
    }
    // Uncommitted edits hold the disk (`g_part_ctl`): committing or undoing them lets go.
    // A close cannot be refused.
    let _ = disk.root().holds_changed(None);
}

/// Makes `disk`'s partitions those of its table's entries in use, and returns the new ones.
/// The caller holds the list.
fn sync(s: &Sleepable, disk: &Arc<Disk>) -> Vec<Arc<Disk>> {
    let live: Vec<geom::table::Entry> = disk
        .table()
        .map(|t| t.part.providers().cloned().collect())
        .unwrap_or_default();
    let ss = u64::from(disk.sector_size);
    let mut gone = Vec::new();
    let mut kept = Vec::new();
    for p in partitions(disk) {
        let Target::Partition { first, state, .. } = &p.target else {
            continue;
        };
        let index = state.lock().entry.index + 1;
        match live.iter().find(|e| e.index == index) {
            Some(e) if e.start * ss == *first => {
                state.lock().entry = PartitionEntry::of(e);
                // Only its value matters, as for `sectors()`.
                if p.sectors.swap(e.end - e.start + 1, Ordering::Relaxed) != e.end - e.start + 1 {
                    crate::dump::forget(&p, "resized");
                    crate::hold::tell_resized(s, &p);
                }
                kept.push(index);
            }
            _ => gone.push(p),
        }
    }
    if !gone.is_empty() {
        DISKS
            .lock()
            .retain(|d| !gone.iter().any(|g| Arc::ptr_eq(d, g)));
        let mut under = Vec::new();
        for d in &gone {
            d.withered.store(true, Ordering::Relaxed);
            under.extend(take_descendants(d));
        }
        for d in under.iter().chain(&gone) {
            tell(s, Event::Withdrawn(d));
        }
    }
    let batch = next_serial();
    let new: Vec<Arc<Disk>> = live
        .iter()
        .filter(|e| !kept.contains(&e.index))
        .map(|e| new_partition(disk, e, batch))
        .collect();
    DISKS.lock().extend(new.iter().cloned());
    for p in &new {
        tell(s, Event::Published(p));
    }
    new
}

/// Tastes partition `part`'s names again (GEOM's LABEL class, after
/// `g_media_changed` or the last write close): if its entry now gives
/// others, they replace the old.
pub fn relabel(s: &Sleepable, part: &Arc<Disk>) {
    let Target::Partition { state, .. } = &part.target else {
        return;
    };
    let _list = LIST.lock(s);
    if !is_listed(part) {
        return;
    }
    let old = {
        let mut st = state.lock();
        let names = st.entry.label_names();
        if names == st.labels {
            return;
        }
        st.labeled = next_serial();
        core::mem::replace(&mut st.labels, names)
    };
    tell(s, Event::Relabeled { disk: part, old });
}

static LIST_CLASS: LockClass = LockClass::new_untracked("disk list");

/// Held while the list of disks and partitions changes and its listener is told, which GEOM
/// does on its one event thread: here claimers, openers, drivers and the event thread all do.
/// Never held over a disk's input or output.
static LIST: Mutex<()> = Mutex::new(&LIST_CLASS, ());

/// Withdraws `disk`'s partitions, as GEOM withers its partition table
/// when another opens the disk for writing (`g_part_spoiled`): the table
/// may be rewritten. [`Disk::access`] does it for a first writer.
pub(crate) fn spoil(s: &Sleepable, disk: &Arc<Disk>) {
    let _list = LIST.lock(s);
    let gone = take_descendants(disk);
    *disk.table.lock() = None;
    for d in &gone {
        tell(s, Event::Withdrawn(d));
    }
}

/// Tastes `disk` again once its last writer has closed it (GEOM's retaste
/// on the last write close): a table written there is published. Nothing
/// happens while its partitions are still there, while a writer holds it,
/// or once it is withdrawn.
pub fn retaste(s: &Sleepable, disk: &Arc<Disk>) {
    if disk.is_gone() || disk.untasted || disk.table().is_some() || disk.is_written() {
        return;
    }
    // Read through a hold, as GEOM's taste opens the provider: a driver that opens something
    // for as long as the disk is held (a volume's objset) is asked to in this thread, which
    // may hold what its open needs (a pool's namespace).
    let who = crate::hold::Who::Node;
    let Ok(hold) =
        crate::hold::Named::from(Arc::clone(disk)).access(s, who, geom::Access::new(1, 0, 0))
    else {
        return;
    };
    publish_table(s, disk, true);
    drop(hold);
}

/// What happened to a disk or partition, for whoever names them in `/dev`.
#[derive(Debug)]
pub enum Event<'a> {
    Published(&'a Arc<Disk>),
    Withdrawn(&'a Arc<Disk>),
    /// A partition's LABEL names changed; these were its old ones.
    Relabeled {
        disk: &'a Arc<Disk>,
        old: Vec<String>,
    },
}

static LISTENER: sync::Once<fn(&Sleepable, Event<'_>)> = sync::Once::new();

/// Sets the function told of every disk and partition published or
/// withdrawn from now on (devfs's). Disks published before are in
/// [`all`].
pub fn set_listener(f: fn(&Sleepable, Event<'_>)) {
    let _ = LISTENER.set(f);
}

fn tell(s: &Sleepable, e: Event<'_>) {
    // A dumper goes with its disk, before the driver lets go of the hardware.
    if let Event::Withdrawn(d) = &e {
        crate::dump::forget(d, "withdrawn");
    }
    if let Some(f) = LISTENER.get() {
        f(s, e);
    }
}

/// Every published disk and partition.
#[must_use]
pub fn all() -> Vec<Arc<Disk>> {
    DISKS.lock().clone()
}

/// Publishes a disk, announces it as FreeBSD does, and publishes its GPT
/// partitions. Call from the driver's `start`, ready for I/O.
pub fn publish(s: &Sleepable, info: DiskInfo, queues: Arc<dyn DiskQueues>) -> Arc<Disk> {
    announce(&format!("{}{}", info.name, info.unit), &info);
    publish_announced(s, info, queues)
}

/// The line `da` and its like print for a disk.
fn announce(name: &str, info: &DiskInfo) {
    let bytes = info.sectors.saturating_mul(u64::from(info.sector_size));
    bus::manager().log(format_args!(
        "{name}: {} ({} {} byte sectors)",
        size_text(bytes),
        info.sectors,
        info.sector_size
    ));
}

/// [`publish`] for a disk whose driver has announced it in words of its own (`mmcsd`).
pub fn publish_announced(s: &Sleepable, info: DiskInfo, queues: Arc<dyn DiskQueues>) -> Arc<Disk> {
    let name = format!("{}{}", info.name, info.unit);
    let device_stat = Stat::device(
        info.name,
        info.unit,
        info.sector_size,
        devstat::Kind::GEOM_DISK,
    );
    publish_as(s, name, device_stat, true, false, info, queues)
}

/// Publishes a provider of a name of its own (`zvol/POOL/NAME`, which has no unit), with no
/// entry in the device list. It is not tasted here, where its driver may not be ready to read it:
/// with `tables` the caller does it ([`retaste`]); without, no partition table is looked for on
/// it, ever.
pub fn publish_provider(
    s: &Sleepable,
    name: &str,
    info: DiskInfo,
    queues: Arc<dyn DiskQueues>,
    tables: bool,
) -> Arc<Disk> {
    announce(name, &info);
    publish_as(s, String::from(name), None, false, !tables, info, queues)
}

fn publish_as(
    s: &Sleepable,
    name: String,
    device_stat: Option<Arc<Stat>>,
    taste: bool,
    untasted: bool,
    info: DiskInfo,
    queues: Arc<dyn DiskQueues>,
) -> Arc<Disk> {
    start_retrying();
    let sector = info.sector_size.max(1);
    let ss = usize::try_from(sector).unwrap_or(usize::MAX);
    let n = queues.queues().max(1);
    let queues = PreemptLock::new(Some(queues));
    let serial = next_serial();
    let disk = Arc::new(Disk {
        name,
        serial,
        sector_size: info.sector_size,
        sectors: AtomicU64::new(info.sectors),
        // Whole sectors, so that every piece a request is split into passes `check`: a
        // driver's limit need not be a multiple of the sector (`vtblk` counts discards in
        // 512-byte units on a 4 KiB disk; `md` takes sectors of 3 KiB, or larger than its
        // transfer). A transfer is at least one sector; less than a sector cannot delete.
        max_transfer: (info.max_transfer / ss * ss).max(ss),
        delete_max: info.delete_max / u64::from(sector) * u64::from(sector),
        can_flush: info.can_flush,
        read_only: info.read_only,
        table: SpinLock::new(None),
        description: SpinLock::new(Description::default()),
        provider_stat: devstat::for_provider(serial),
        claimed: core::sync::atomic::AtomicU8::new(FREE),
        withered: core::sync::atomic::AtomicBool::new(false),
        device_stat,
        untasted,
        target: Target::Device {
            queues,
            gate: Gate::boxed(),
            deferred: (0..n).map(|_| Mutex::new(&DEFERRED, Bioq::new())).collect(),
            sorted: AtomicBool::new(false),
            starved: (0..n).map(|_| AtomicBool::new(false)).collect(),
            room: AtomicUsize::new(0),
        },
    });
    {
        let _list = LIST.lock(s);
        DISKS.lock().push(Arc::clone(&disk));
        tell(s, Event::Published(&disk));
    }
    if taste {
        publish_table(s, &disk, false);
    }
    disk
}

/// Withdraws a disk and its partitions: new requests fail with
/// [`BioError::Gone`], calls inside the driver finish first, and deferred
/// requests are failed. Call from the driver's `stop`, before it resets
/// the hardware (which must then fail what the hardware still holds).
pub fn withdraw(s: &Sleepable, disk: &Arc<Disk>) {
    if !disk.name.contains('/')
        && let Some(i) = disk.name.find(|c: char| c.is_ascii_digit())
        && let Ok(unit) = disk.name[i..].parse::<u32>()
    {
        let base = &disk.name[..i];
        UNITS.lock().retain(|&(n, u)| !(n == base && u == unit));
    }
    let list = LIST.lock(s);
    let mut gone = take_descendants(disk);
    DISKS.lock().retain(|d| !Arc::ptr_eq(d, disk));
    gone.push(Arc::clone(disk));
    for d in &gone {
        tell(s, Event::Withdrawn(d));
    }
    drop(list);
    // Out of the device list now; the entry goes with the last request
    // that counts in it.
    if let Some(st) = &disk.device_stat {
        devstat::unlist(st);
    }
    if let Target::Device {
        gate,
        deferred,
        queues,
        ..
    } = &disk.target
    {
        gate.revoke(s);
        for list in deferred {
            let mut left = core::mem::take(&mut *list.lock(s));
            for bio in left.drain() {
                bio.complete(Err(BioError::Gone));
            }
        }
        // Nothing can reach the driver now; let go of its state.
        queues.lock().take();
    }
    for d in &gone {
        crate::hold::tell_withdrawn(s, d);
    }
}

/// The partitions found on `disk`, in table order.
#[must_use]
pub fn partitions(disk: &Arc<Disk>) -> Vec<Arc<Disk>> {
    let mut out: Vec<Arc<Disk>> = DISKS
        .lock()
        .iter()
        .filter(|d| {
            d.partition_index()
                .is_some_and(|(p, _)| Arc::ptr_eq(p, disk))
        })
        .cloned()
        .collect();
    // By index, which is cheap to read (no entry copied per comparison).
    out.sort_unstable_by_key(|d| d.partition_index().map(|(_, i)| i));
    out
}

/// The disk or partition named `name`: its own name (`vtbd0p2`) or one
/// of its [`PartitionEntry::aliases`] (`gpt/rootfs0`, `gptid/…`).
#[must_use]
pub fn find(name: &str) -> Option<Arc<Disk>> {
    let disks = DISKS.lock();
    let by_name = disks.iter().find(|d| d.name == name);
    by_name
        .or_else(|| {
            let lower = name.to_ascii_lowercase();
            let name = if name.starts_with("gptid/") {
                lower.as_str()
            } else {
                name
            };
            disks
                .iter()
                .find(|d| d.label_names().iter().any(|a| a == name))
        })
        .cloned()
}

/// As [`find`], keeping the name it was found by: a mount through a label holds the label.
#[must_use]
pub fn find_named(name: &str) -> Option<Named> {
    find(name).map(|d| Named::new(d, name))
}

/// Every published disk and partition, by name.
#[must_use]
pub fn disks() -> Vec<String> {
    DISKS.lock().iter().map(|d| d.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(label: &str) -> PartitionEntry {
        let mut name = [0u16; gpt::NAME_UNITS];
        for (n, u) in name.iter_mut().zip(label.encode_utf16()) {
            *n = u;
        }
        PartitionEntry::of(&geom::table::Entry {
            index: 2,
            start: 2048,
            end: 4095,
            created: false,
            modified: false,
            deleted: false,
            internal: false,
            scheme: geom::table::Scheme::Gpt,
            ent: geom::table::Ent {
                type_guid: gpt::types::FREEBSD_UFS,
                uuid: gpt::Guid::must_parse("8B5D3C2A-11E4-4F0B-9C1D-0123456789AB"),
                lba_start: 2048,
                lba_end: 4095,
                attr: 0,
                name,
            },
            dos: geom::table::mbr::Dos::default(),
            bsd: geom::table::bsd::Part::default(),
        })
    }

    #[test]
    fn partitions_are_also_named_by_guid_and_label() {
        assert_eq!(
            entry("rootfs0").aliases(),
            ["gptid/8b5d3c2a-11e4-4f0b-9c1d-0123456789ab", "gpt/rootfs0"]
        );
        assert_eq!(entry("rootfs0").type_name(), "freebsd-ufs");
        // As glabel mangles them.
        assert_eq!(entry("data disk").aliases()[1], "gpt/data%20disk");
        assert_eq!(entry("tab\there").aliases()[1], "gpt/tab%09here");
        // Labels that make no file name give no `gpt/` name.
        for bad in ["", "  ", "../x", "a/.."] {
            assert_eq!(entry(bad).aliases().len(), 1, "{bad:?}");
        }
    }
}
