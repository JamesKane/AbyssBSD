// SPDX-License-Identifier: BSD-2-Clause
//! Who holds a disk, and how: GEOM's access counts (`g_access`).
//!
//! Each holder is a consumer of a disk or partition with counts of readers, writers and
//! exclusive holders. Nothing is refused to a reader. A writer is refused while another holds
//! the provider exclusively, and an exclusive holder while another writes it. A partition table
//! is one consumer of its disk, which passes its partitions' counts down with an exclusive count
//! added for every writer (`g_part_access`): so two partitions do not hold each other off,
//! and a disk and its partitions do. A label is likewise one consumer of its partition, with
//! an exclusive count added while anything holds it (`g_slice_access`): what is mounted through
//! a label can be read through it, and under another of the partition's names only if that
//! takes no exclusive count.
//!
//! | Holder | r | w | e |
//! |---|---|---|---|
//! | An open disk node (`g_dev_open`) | 1 | written | 0 |
//! | A mounted file system (`g_vfs_open`) | 1 | read-write | read-write |
//! | A swap device (`swapongeom`) | 1 | 1 | 0 |
//! | ZFS's claim (`vdev_geom_open`) | 1 | a pool that writes | 1 |
//! | A partition table with uncommitted edits (`g_part_ctl`) | 1 | 1 | 1 |
//!
//! Behavior reference: sys/geom/geom_subr.c (`g_access`), sys/geom/part/g_part.c
//! (`g_part_access`), sys/geom/geom_slice.c (`g_slice_access`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::errno::Errno;
use geom::Access;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;

use crate::disk::{Disk, MountClaim, Use};

/// Which consumer a hold is. Holds of one consumer do not hold each other off.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Who {
    /// The opens of the node (its DEV geom).
    Node,
    /// What holds the disk through a label name (its LABEL geom).
    Label(Arc<str>),
    /// A mounted file system: each is a consumer of its own.
    Mount,
    /// A swap device, likewise.
    Swap,
    /// An owner's claims: two pools share a spare disk.
    Claim(&'static str),
    /// The disk's partition table.
    Table,
}

impl Who {
    /// Whether a hold by `other` on the same provider is the same consumer's.
    fn is(&self, other: &Self) -> bool {
        !matches!(self, Self::Mount | Self::Swap) && self == other
    }
}

/// A disk or partition by one of its names: its own, or a label's, which is a provider on the
/// partition's (a LABEL geom's).
#[derive(Clone, Debug)]
pub struct Named {
    disk: Arc<Disk>,
    /// Shared: it is copied with a spin lock held.
    label: Option<Arc<str>>,
}

impl From<Arc<Disk>> for Named {
    #[inline]
    fn from(disk: Arc<Disk>) -> Self {
        Self { disk, label: None }
    }
}

impl core::ops::Deref for Named {
    type Target = Arc<Disk>;

    #[inline]
    fn deref(&self) -> &Arc<Disk> {
        &self.disk
    }
}

impl Named {
    /// `disk` by `name`, one of its labels (a `gptid/` one in either case) or its own.
    #[must_use]
    pub fn new(disk: Arc<Disk>, name: &str) -> Self {
        let label = disk
            .label_names()
            .into_iter()
            .find(|l| l == name || l.starts_with("gptid/") && l.eq_ignore_ascii_case(name))
            .map(Arc::from);
        Self { disk, label }
    }

    /// The disk or partition itself.
    #[inline]
    #[must_use]
    pub fn into_disk(self) -> Arc<Disk> {
        self.disk
    }

    /// The provider's name: the label, or the disk's.
    #[must_use]
    pub fn provider(&self) -> &str {
        self.label.as_deref().unwrap_or(self.disk.name())
    }
}

/// A disk, partition or label, as the counting sees it.
trait Provider: Clone {
    /// The provider it is made from, and the consumer of that one its counts go through.
    fn parent(&self) -> Option<(Self, Who)>;
    fn same(&self, other: &Self) -> bool;
}

impl Provider for Named {
    fn parent(&self) -> Option<(Self, Who)> {
        if let Some(l) = &self.label {
            return Some((
                Self::from(Arc::clone(&self.disk)),
                Who::Label(Arc::clone(l)),
            ));
        }
        // By the index, which is read without copying the entry: a spin lock is held here.
        self.partition_index()
            .map(|(p, _)| (Self::from(Arc::clone(p)), Who::Table))
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.disk, &other.disk) && self.label == other.label
    }
}

/// The counts consumer `through` (a label or a table) has of its provider for `mode` on what it
/// makes.
fn passed(through: &Who, mode: Access) -> Access {
    let e = match through {
        // `g_slice_access`: one more while it is held at all.
        Who::Label(_) => u32::from(!mode.is_none()),
        // `g_part_access`: one more for each writer.
        _ => mode.w,
    };
    Access::new(mode.r, mode.w, mode.e + e)
}

/// The consumer of `at` that a hold by `who` of `on` with `mode` comes through, and the counts it
/// brings there, if `on` is `at` or made from it.
fn brings<P: Provider>(on: &P, who: &Who, mode: Access, at: &P) -> Option<(Who, Access)> {
    let (mut on, mut who, mut mode) = (on.clone(), who.clone(), mode);
    while !on.same(at) {
        (on, who) = on.parent()?;
        mode = passed(&who, mode);
    }
    Some((who, mode))
}

/// Whether `below` is `above` or in it.
fn within(below: &Arc<Disk>, above: &Arc<Disk>) -> bool {
    let mut at = below;
    loop {
        if Arc::ptr_eq(at, above) {
            return true;
        }
        match at.partition_index() {
            Some((p, _)) => at = p,
            None => return false,
        }
    }
}

/// Whether `g_access` refuses consumer `who` of `target` the counts `more`, given `holds`
/// (leaving out the asking hold's own, for one that asks for more). `anyway` is
/// `kern.geom.debugflags` 0x10, which lets a whole disk be written under an exclusive holder.
fn refuses<'a, P: Provider + 'a>(
    holds: impl Iterator<Item = (&'a P, &'a Who, Access)> + Clone,
    target: &P,
    who: &Who,
    more: Access,
    anyway: bool,
) -> bool {
    let (mut at, mut who, mut more) = (target.clone(), who.clone(), more);
    loop {
        // The other consumers' writers and exclusive holders of `at`.
        let (mut w, mut e) = (0, 0);
        for (on, by, m) in holds.clone() {
            if let Some((by, m)) = brings(on, by, m, &at)
                && !who.is(&by)
            {
                w += m.w;
                e += m.e;
            }
        }
        let parent = at.parent();
        let shot = anyway && parent.is_none();
        if !shot && ((more.e > 0 && w > 0) || (more.w > 0 && e > 0)) {
            return true;
        }
        let Some(parent) = parent else {
            return false;
        };
        (at, who) = parent;
        more = passed(&who, more);
    }
}

/// Told what happens to a claimed disk.
pub trait Watcher: Send + Sync {
    /// The disk has gone: its requests fail from now on. Called once, from the thread
    /// withdrawing it, which may sleep; it must not give the claim up there.
    fn withdrawn(&self, s: &Sleepable);

    /// The disk has a new size (`g_resize_provider`). The same rules as for [`Self::withdrawn`].
    fn resized(&self, s: &Sleepable);
}

static WATCH: LockClass = LockClass::new_untracked("disk claim watch");

/// A claim's watcher, taken away when the claim is given up.
type Watch = Arc<Mutex<Option<Arc<dyn Watcher>>>>;

struct Entry {
    id: u64,
    on: Named,
    who: Who,
    mode: Access,
    watch: Option<Watch>,
}

/// `kern.geom.debugflags` 0x10 (`G_F_FOOTSHOOTING`).
static FOOT_SHOOTING: AtomicBool = AtomicBool::new(false);

/// Lets a whole disk be written under an exclusive holder, or stops it (the kernel's
/// `kern.geom.debugflags` 0x10).
pub fn set_foot_shooting(on: bool) {
    // A setting; nothing is ordered after it.
    FOOT_SHOOTING.store(on, Ordering::Relaxed);
}

fn foot_shooting() -> bool {
    FOOT_SHOOTING.load(Ordering::Relaxed)
}

static HOLDS: SpinLock<Vec<Entry>> = SpinLock::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

/// The partition tables with uncommitted edits on `disk`'s whole disk and in it: each holds
/// its disk `r1w1e1`. Read before the holds are locked: the list of disks has its own.
fn edited(disk: &Arc<Disk>) -> Vec<Named> {
    let root = |mut d: Arc<Disk>| {
        while let Some(p) = d.partition_index().map(|(p, _)| Arc::clone(p)) {
            d = p;
        }
        d
    };
    let mine = root(Arc::clone(disk));
    crate::disk::all()
        .into_iter()
        .filter(|d| {
            d.table().is_some_and(|t| t.part.opened) && Arc::ptr_eq(&root(Arc::clone(d)), &mine)
        })
        .map(Named::from)
        .collect()
}

const TABLE_EDIT: Access = Access::new(1, 1, 1);

/// The holds and the edited tables, as [`refuses`] takes them, leaving out hold `skip`.
fn all<'a>(
    holds: &'a [Entry],
    edited: &'a [Named],
    skip: u64,
) -> impl Iterator<Item = (&'a Named, &'a Who, Access)> + Clone {
    holds
        .iter()
        .filter(move |e| e.id != skip)
        .map(|e| (&e.on, &e.who, e.mode))
        .chain(edited.iter().map(|d| (d, &Who::Table, TABLE_EDIT)))
}

/// A hold on a disk, given up when dropped. One with a watcher is given up by
/// [`Hold::release`], which waits for a call in it.
pub struct Hold {
    id: u64,
    watch: Option<Watch>,
}

impl core::fmt::Debug for Hold {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Hold").field("id", &self.id).finish()
    }
}

impl Hold {
    /// Gives the hold up once no call of its watcher is running: none runs afterwards.
    pub fn release(self, s: &Sleepable) {
        if let Some(watch) = &self.watch {
            let old = watch.lock(s).take();
            drop(old);
        }
    }
}

impl Drop for Hold {
    #[inline]
    fn drop(&mut self) {
        self.leave();
    }
}

impl Hold {
    /// Takes the hold's entry away, if it is still there. What dropping one does, by a name
    /// a module can be given: a destructor has none.
    #[inline(never)]
    pub fn leave(&mut self) {
        let (gone, closes) = {
            let mut holds = HOLDS.lock();
            let at = holds.iter().position(|e| e.id == self.id);
            let gone = at.map(|i| holds.swap_remove(i));
            let closes = gone.as_ref().and_then(|e| {
                let root = e.on.root();
                (!holds.iter().any(|h| within(&h.on, &root))).then_some(root)
            });
            (gone, closes)
        };
        // Outside the lock: it may be the disk's last reference.
        drop(gone);
        if let Some(root) = closes {
            // A close cannot be refused.
            let _ = root.holds_changed(None);
        }
    }

    /// Changes the counts of hold `self` (a mount going read-write or back, `ffs_mount`'s
    /// update): refused as a new hold's would be. A first writer spoils the partition table.
    pub fn change(&self, s: &Sleepable, mode: Access) -> Result<(), Errno> {
        let Some(on) = HOLDS
            .lock()
            .iter()
            .find(|e| e.id == self.id)
            .map(|e| e.on.clone())
        else {
            return Err(Errno::ENXIO);
        };
        let edited = edited(&on);
        let spoils = {
            let mut holds = HOLDS.lock();
            let Some(i) = holds.iter().position(|e| e.id == self.id) else {
                return Err(Errno::ENXIO);
            };
            let old = holds[i].mode;
            let more = Access::new(
                mode.r.saturating_sub(old.r),
                mode.w.saturating_sub(old.w),
                mode.e.saturating_sub(old.e),
            );
            if !more.is_none() && on.is_gone() {
                return Err(Errno::ENXIO);
            }
            let anyway = foot_shooting();
            if refuses(
                all(&holds, &edited, self.id),
                &on,
                &holds[i].who,
                more,
                anyway,
            ) {
                return Err(Errno::EPERM);
            }
            let first = more.w > 0 && !written(&holds, &on, None);
            holds[i].mode = mode;
            first
        };
        if spoils {
            crate::disk::spoil(s, &on);
        }
        Ok(())
    }
}

/// Whether a hold writes `disk` or a partition of it, leaving out consumer `but`'s of `disk`.
fn written(holds: &[Entry], disk: &Arc<Disk>, but: Option<&Who>) -> bool {
    holds.iter().any(|e| {
        e.mode.w > 0
            && within(&e.on, disk)
            && !but.is_some_and(|b| Arc::ptr_eq(&e.on, disk) && e.who == *b)
    })
}

impl Named {
    /// Holds the provider as consumer `who` with counts `mode` (`g_access`): `EPERM` if another
    /// holder refuses it, `ENXIO` once it has gone. A first writer spoils the partition table,
    /// whose partitions go (`g_spoil`).
    pub fn access(&self, s: &Sleepable, who: Who, mode: Access) -> Result<Hold, Errno> {
        self.hold(s, who, mode, None)
    }

    fn hold(
        &self,
        s: &Sleepable,
        who: Who,
        mode: Access,
        watch: Option<Watch>,
    ) -> Result<Hold, Errno> {
        // Both made before the lock: they allocate.
        let edited = edited(self);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = self.disk.root();
        let (spoils, opens) = {
            let mut holds = HOLDS.lock();
            if self.is_gone() {
                return Err(Errno::ENXIO);
            }
            if refuses(all(&holds, &edited, 0), self, &who, mode, foot_shooting()) {
                return Err(Errno::EPERM);
            }
            let opens = !holds.iter().any(|e| within(&e.on, &root));
            let first = mode.w > 0 && who != Who::Table && !written(&holds, self, None);
            holds.push(Entry {
                id,
                on: self.clone(),
                who,
                mode,
                watch: watch.clone(),
            });
            (first, opens)
        };
        // The driver may refuse the first hold (a volume that cannot be opened).
        if opens && let Err(e) = root.holds_changed(Some(s)) {
            let mut hold = Hold { id, watch };
            hold.leave();
            return Err(e);
        }
        if spoils {
            crate::disk::spoil(s, self);
        }
        Ok(Hold { id, watch })
    }

    /// Claims the disk for `owner`, with `r1e1` and `w1` if it `writes`, as FreeBSD's ZFS
    /// does: `EPERM` while another holder refuses it, `EROFS` to write a read-only one,
    /// `ENXIO` once it has gone. `watcher` is told if the disk is withdrawn while claimed.
    pub fn claim(
        &self,
        s: &Sleepable,
        owner: &'static str,
        writes: bool,
        watcher: Option<Arc<dyn Watcher>>,
    ) -> Result<Hold, Errno> {
        if writes && self.is_read_only() {
            return Err(Errno::EROFS);
        }
        if crate::dump::overlaps(self) {
            return Err(Errno::EPERM);
        }
        let watch = watcher.map(|w| Arc::new(Mutex::new(&WATCH, Some(w))));
        let mode = Access::new(1, u32::from(writes), 1);
        self.hold(s, Who::Claim(owner), mode, watch)
    }

    /// Claims the disk for a GEOM class layered on it (ELI), as [`Self::claim`] does, except
    /// that the dump device may lie under it: a dump writes beneath GEOM, as over a swap
    /// device, and FreeBSD's `dumpdev=AUTO` names the partition under encrypted swap
    /// (`rc.d/dumpon` runs before `swapon` attaches it).
    pub fn claim_layer(
        &self,
        s: &Sleepable,
        owner: &'static str,
        writes: bool,
    ) -> Result<Hold, Errno> {
        if writes && self.is_read_only() {
            return Err(Errno::EROFS);
        }
        let mode = Access::new(1, u32::from(writes), 1);
        self.hold(s, Who::Claim(owner), mode, None)
    }

    /// Claims the disk for a mount or a swap device: `EBUSY` if it has one, `EPERM` if another
    /// holder refuses its access counts ([`Named::access`]).
    pub fn claim_for_mount(&self, s: &Sleepable, by: Use) -> Result<MountClaim, Errno> {
        crate::disk::claim_for_mount(self, s, by)
    }
}

impl Disk {
    /// Whether consumer `who` could be given counts `mode` now, without taking them: what a
    /// partition table's edit asks first (`g_part_ctl`'s `g_access(cp, 1, 1, 1)`).
    pub fn may_access(self: &Arc<Self>, who: &Who, mode: Access) -> Result<(), Errno> {
        let edited = edited(self);
        let on = Named::from(Arc::clone(self));
        let holds = HOLDS.lock();
        if refuses(all(&holds, &edited, 0), &on, who, mode, foot_shooting()) {
            return Err(Errno::EPERM);
        }
        Ok(())
    }

    /// Whether the disk or a partition of it is held by anyone, or has uncommitted edits of
    /// its table: its provider's counts are not all zero.
    #[must_use]
    pub fn in_use(self: &Arc<Self>) -> bool {
        if edited(self).iter().any(|d| within(d, self)) {
            return true;
        }
        HOLDS.lock().iter().any(|e| within(&e.on, self))
    }

    /// Whether a writer holds the disk or a partition of it, other than its own table.
    #[must_use]
    pub fn is_written(self: &Arc<Self>) -> bool {
        written(&HOLDS.lock(), self, Some(&Who::Table))
    }

    /// `owner`'s claims on exactly this disk: the name each was made by, and whether it writes.
    #[must_use]
    pub fn claims(self: &Arc<Self>, owner: &str) -> Vec<(Named, bool)> {
        HOLDS
            .lock()
            .iter()
            .filter(|e| Arc::ptr_eq(&e.on, self) && matches!(e.who, Who::Claim(o) if o == owner))
            .map(|e| (e.on.clone(), e.mode.w > 0))
            .collect()
    }
}

/// Tells whoever watches a claim on `gone` that it has been withdrawn.
pub(crate) fn tell_withdrawn(s: &Sleepable, gone: &Arc<Disk>) {
    watched(s, gone, |w| w.withdrawn(s));
}

/// Tells whoever watches a claim on `disk` that it has a new size.
pub(crate) fn tell_resized(s: &Sleepable, disk: &Arc<Disk>) {
    watched(s, disk, |w| w.resized(s));
}

fn watched(s: &Sleepable, disk: &Arc<Disk>, call: impl Fn(&dyn Watcher)) {
    let watches: Vec<Watch> = HOLDS
        .lock()
        .iter()
        .filter(|e| Arc::ptr_eq(&e.on, disk))
        .filter_map(|e| e.watch.clone())
        .collect();
    for watch in watches {
        // Held over the call, so that a release waits for it.
        let held = watch.lock(s);
        if let Some(w) = held.as_ref() {
            call(w.as_ref());
        }
    }
}

#[cfg(test)]
mod tests;
