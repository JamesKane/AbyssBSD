// SPDX-License-Identifier: BSD-2-Clause
//! The GPU's work: per-file address spaces (spec 04, 10 §10.4), groups and their queues (07),
//! the jobs written into the queues' rings (07 §7.4), their completion fences, the firmware's
//! events (06 §6.3.7, 07 §7.9), and tiler heaps (08).

#![allow(
    clippy::cast_possible_truncation,
    reason = "slot, queue and heap indices are bounded by the firmware interface (at most 16), and \
              ring and chunk sizes are checked against 32 bits where userspace gives them"
)]
//!
//! A group takes a free CSG slot (and its address space a free MMU slot) when it first has work.
//! There are 8 CSG slots and 7 address spaces for groups on the Sky1. A group that finds none
//! free takes the slot of a resident group with nothing in flight, the one unused the longest
//! (07 §7.6.3's idle pass). When every resident group is busy its jobs wait in its rings.
//!
//! While two groups or more have work they take turns ([`Hw::turns`], on the driver's thread every
//! 10 ms): [`panthor::plan`] chooses who is on a slot and in what order the firmware prefers
//! them, and a busy group that is not chosen is suspended, to be resumed on a later turn.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::Ordering;

use abi::errno::Errno;
use drm::gem::Gem;
use panthor::csf::{self, Blocks, Shared};
use panthor::mmu::{self, Map};
use panthor::plan::{self, Entry, Room, STARVED_NS, TICK_NS};
use panthor::regs::Regs;
use panthor::ring;
use panthor::watch::{LIMIT_NS, LOOK_NS, Look, Rank, Watch, held_back};
use sched::Sleepable;

use crate::mcu::{Booted, SharedMem};
use crate::mem::{self, Kbo, PageTables, VaRange};
use crate::{Dev, Hw, Spin};

/// Kernel buffers in the MCU's address space: no-exec; cached or not as 07 §7.2.1 says.
const MCU_NC: Map = Map {
    read_only: false,
    no_exec: true,
    cacheable: false,
};
const MCU_CACHED: Map = Map {
    read_only: false,
    no_exec: true,
    cacheable: true,
};
/// Ring buffers and sync objects in a group's address space: no-exec, uncached (07 §7.2.1).
const VM_NC: Map = MCU_NC;
/// Heap memory: no-exec, cacheable (08 §8.2.3).
const VM_CACHED: Map = MCU_CACHED;

/// Most VMs and groups per file (10 §10.4.1, §10.6.1).
const MAX_VMS: u32 = 32;
const MAX_GROUPS: u32 = 128;
const MAX_HEAPS: usize = 128;
/// The kernel's job sequence: 16 instructions, 128 bytes (07 §7.4.4).
const JOB_BYTES: u64 = 128;

/// What the core lock protects.
pub(crate) struct Core {
    pub(crate) fw: Option<Booted>,
    pub(crate) files: BTreeMap<u64, File>,
    /// CSG slots: the group on each (file, group handle).
    csg: Vec<Option<(u64, u32)>>,
    /// MMU slots (index 0 is the MCU's): the VM on each (file, VM id).
    as_slots: Vec<Option<(u64, u32)>>,
    /// Counts submissions, to tell which resident group was used longest ago.
    clock: u64,
    /// When the last turn ended, when the groups were last looked at for one, and when one was
    /// last put ahead of a higher priority.
    turned: u64,
    looked: u64,
    went_ahead: u64,
    /// One is ahead of a higher priority now.
    ahead: bool,
    /// A group with work has no slot.
    waiting: bool,
    /// What the GPU may still use although its owner is done with it: something did not answer or
    /// did not stop. It goes with this, once the driver has stopped the GPU, or never
    /// (docs/drivers/model.md §8.4).
    kept: Vec<Box<dyn Any + Send>>,
}

impl Core {
    pub(crate) fn new(as_present: u32) -> Self {
        let n = (32 - as_present.leading_zeros()) as usize;
        Self {
            fw: None,
            files: BTreeMap::new(),
            csg: Vec::new(),
            as_slots: alloc::vec![None; n.max(1)],
            clock: 0,
            turned: 0,
            looked: 0,
            went_ahead: 0,
            ahead: false,
            waiting: false,
            kept: Vec::new(),
        }
    }

    /// Keeps `x` from being freed while the GPU may use it.
    pub(crate) fn keep(&mut self, x: Box<dyn Any + Send>) {
        self.kept.push(x);
    }

    /// Nothing the GPU was given is freed: it could not be stopped.
    pub(crate) fn keep_all(&mut self) {
        self.csg.fill(None);
        self.as_slots.fill(None);
        let files = core::mem::take(&mut self.files);
        self.keep(Box::new(files));
    }
}

/// One open file's objects.
#[derive(Default)]
pub(crate) struct File {
    pub(crate) vms: BTreeMap<u32, Vm>,
    pub(crate) groups: BTreeMap<u32, Group>,
    /// Creation flags of the buffers made here, by handle.
    pub(crate) bo_flags: BTreeMap<u32, u32>,
    pub(crate) user_mmio: u64,
}

struct Mapping {
    va: u64,
    len: u64,
    _gem: Option<Arc<Gem>>,
}

/// A tiler heap (08).
struct Heap {
    chunks: Vec<Kbo>,
    chunk_size: u64,
    max_chunks: u32,
    target_in_flight: u32,
}

/// A VM's heap pool: 128 contexts of 64 bytes (08 §8.2.3).
struct HeapPool {
    pool: Kbo,
    heaps: Vec<Option<Heap>>,
}

/// A GPU address space of one file.
pub(crate) struct Vm {
    pt: PageTables,
    va_bits: u8,
    /// Userspace owns `[0, user_end)`; the kernel's buffers sit above.
    user_end: u64,
    krange: VaRange,
    pub(crate) as_slot: Option<usize>,
    mappings: Vec<Mapping>,
    pub(crate) unusable: bool,
    heaps: Option<HeapPool>,
    /// Kernel buffers no longer used, kept until the VM goes (the GPU may have read them).
    retired: Vec<Kbo>,
    /// The same of groups' sync objects, which jobs' fences may hold longer still.
    retired_syncs: Vec<Arc<Kbo>>,
    /// Groups using it.
    users: u32,
    /// Its handle was destroyed; it goes when its last group does.
    destroyed: bool,
    /// Its slot was disabled by a fault: enabled again before its next use (04 §4.9.2).
    faulted: bool,
}

/// Group states (07 §7.3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GState {
    Created,
    Active,
    Terminated,
}

struct Queue {
    ring: Kbo,
    /// The ring's input page (offset 0) and output page (offset 4096), in the MCU's space.
    io: Kbo,
    priority: u8,
    insert: u64,
    seq: u64,
    last: Option<Arc<dyn drm::Fence>>,
    /// How long its jobs have been running.
    watch: Watch,
}

/// A group of queues (07).
pub(crate) struct Group {
    vm: u32,
    queues: Vec<Queue>,
    slot: Option<u32>,
    /// The userspace priority: 0 low, 1 medium, 2 high, 3 realtime (07 §7.5).
    priority: u8,
    /// `Core::clock` at its last submission.
    used: u64,
    /// The CSG priority it holds while resident (07 §7.5).
    csg_priority: u8,
    /// When it last could run, or got work after it had none.
    ran: u64,
    /// It may have a job in flight: set by a submission, and cleared once seen to have none.
    active: bool,
    /// The firmware was told to suspend it at this time, and has not said yet that it did.
    leaving: Option<u64>,
    /// It left its slot suspended: the firmware holds its registers in the suspend buffer, and the
    /// next start is a RESUME.
    suspended: bool,
    state: GState,
    compute: u64,
    fragment: u64,
    tiler: u64,
    max: [u8; 3],
    suspend: Kbo,
    protm: Kbo,
    /// One 64-bit sync object per queue (07 §7.2.3), in the group's VM.
    syncs: Arc<Kbo>,
    pub(crate) fatal_queues: u32,
    pub(crate) timedout: bool,
    /// It was sound when a reset took it (07 §7.12.1).
    innocent: bool,
}

/// A job's completion: its queue's sync object reaching its number (07 §7.4.6).
pub(crate) struct JobFence {
    syncs: Arc<Kbo>,
    off: usize,
    seq: u64,
    dev: Weak<Dev>,
}

impl drm::Fence for JobFence {
    fn signaled(&self) -> bool {
        self.syncs.mem.read_at::<u64>(self.off) >= self.seq
    }

    fn wait(&self, s: &Sleepable, ns: u64) -> bool {
        match self.dev.upgrade() {
            Some(d) => bus::manager().wait_timeout(s, &d.done, &mut || self.signaled(), ns),
            None => self.signaled(),
        }
    }

    fn register(&self, w: &Arc<dyn vfs::event::Wake>) {
        if let Some(d) = self.dev.upgrade() {
            d.wakers.lock().push(Arc::clone(w));
        }
    }
}

fn shared(b: &Booted) -> SharedMem<'_> {
    SharedMem(&b.sections[b.shared])
}

impl Booted {
    /// A kernel buffer in the MCU's address space.
    pub(crate) fn kbo(&mut self, d: Hw<'_>, size: u64, m: Map) -> Result<Kbo, Errno> {
        let mut pt = PageTables {
            pages: core::mem::take(&mut self.tables),
            root: self.root,
        };
        let mut range = VaRange {
            next: self.next_va,
            end: crate::mcu::MCU_HOST_END,
            free: core::mem::take(&mut self.free_va),
        };
        let r = mem::kbo(
            d,
            &d.tag,
            &mut pt,
            Some(0),
            d.info.va_bits(),
            &mut range,
            size,
            m,
            &mut self.stale,
        );
        self.tables = pt.pages;
        self.next_va = range.next;
        self.free_va = range.free;
        r.map_err(|why| {
            d.log(format_args!("MCU buffer: {why}"));
            Errno::ENOMEM
        })
    }

    /// Unmaps and frees a kernel buffer of the MCU's space (its user has left the firmware).
    pub(crate) fn free(&mut self, d: Hw<'_>, k: Kbo) {
        let mut pt = PageTables {
            pages: core::mem::take(&mut self.tables),
            root: self.root,
        };
        let (va, len) = (k.va, k.len());
        let ok = mem::update(d, Some(0), va, va + len, || {
            pt.unmap(&d.tag, d.info.va_bits(), va, len)
        })
        .is_ok();
        self.tables = pt.pages;
        if ok {
            self.free_va.push((va, len));
            drop(k);
        } else {
            self.stale.push(k);
        }
    }
}

/// The default user range (10 §10.4.1): the processes' 48-bit address space, below the top.
fn user_range(va_bits: u8, asked: u64) -> Result<(u64, u64), Errno> {
    let full = 1u64 << va_bits;
    if full < 0x1000_0000 {
        return Err(Errno::EINVAL);
    }
    let cap = full - 0x1000_0000;
    let user = if asked != 0 {
        if asked > cap {
            return Err(Errno::EINVAL);
        }
        asked
    } else if va_bits > 32 {
        full / 2
    } else {
        cap
    };
    // The kernel range: the largest power of two fitting above, at the top.
    let room = full - user;
    let kernel = 1u64 << (63 - room.leading_zeros());
    Ok((full - kernel, full))
}

impl Dev {
    pub(crate) fn file(core: &mut Core, file: u64) -> &mut File {
        core.files.entry(file).or_insert_with(|| File {
            user_mmio: crate::uapi::USER_MMIO_64,
            ..File::default()
        })
    }

    pub(crate) fn vm_create(
        &self,
        core: &mut Core,
        file: u64,
        asked: u64,
    ) -> Result<(u32, u64), Errno> {
        let va_bits = self.info.va_bits();
        let (user_end, top) = user_range(va_bits, asked)?;
        let pt = PageTables::new(&self.tag).ok_or(Errno::ENOMEM)?;
        let f = Self::file(core, file);
        let id = (1..=MAX_VMS)
            .find(|i| !f.vms.contains_key(i))
            .ok_or(Errno::EBUSY)?;
        f.vms.insert(
            id,
            Vm {
                pt,
                va_bits,
                user_end,
                krange: VaRange {
                    next: user_end,
                    end: top,
                    free: Vec::new(),
                },
                as_slot: None,
                mappings: Vec::new(),
                unusable: false,
                heaps: None,
                retired: Vec::new(),
                retired_syncs: Vec::new(),
                users: 0,
                destroyed: false,
                faulted: false,
            },
        );
        Ok((id, user_end))
    }
}

impl Hw<'_> {
    pub(crate) fn vm_destroy(&self, core: &mut Core, file: u64, id: u32) -> Result<(), Errno> {
        let f = core.files.get_mut(&file).ok_or(Errno::EINVAL)?;
        let vm = f
            .vms
            .get_mut(&id)
            .filter(|v| !v.destroyed)
            .ok_or(Errno::EINVAL)?;
        vm.destroyed = true;
        // Its heaps stay mapped while a group may still use them (08 §8.5): they go with it.
        if vm.users == 0 {
            self.drop_vm(core, file, id);
        }
        Ok(())
    }

    /// Takes an address space off MMU slot `slot`, what the caches hold of it written first.
    /// Whether the GPU did both, and so lets go of its memory. One that did not is reset, which
    /// takes every address space off its slot.
    fn vacate(&self, slot: usize) -> bool {
        let flushed =
            panthor::control::flush(self.gpu, &mut Spin, panthor::control::Flush::PAGE_TABLES);
        let ok = mmu::disable(self.gpu, &mut Spin, slot).is_ok() && flushed.is_ok();
        if !ok {
            self.hang("an address space did not leave its slot");
        }
        ok
    }

    /// Frees a VM nothing uses: its MMU slot first.
    fn drop_vm(&self, core: &mut Core, file: u64, id: u32) {
        let Some(f) = core.files.get_mut(&file) else {
            return;
        };
        let Some(vm) = f.vms.remove(&id) else {
            return;
        };
        if let Some(slot) = vm.as_slot {
            if !self.vacate(slot) {
                core.keep(Box::new(vm));
                return;
            }
            core.as_slots[slot] = None;
        }
    }

    /// VM_BIND's ops, run synchronously (10 §10.4.3: an asynchronous bind waits for its fences
    /// first, then runs, so its signals are ready when the request returns).
    #[allow(clippy::too_many_arguments, reason = "the request's own fields")]
    pub(crate) fn vm_map(
        &self,
        core: &mut Core,
        file: u64,
        id: u32,
        flags: u32,
        va: u64,
        size: u64,
        gem: Option<(Arc<Gem>, u64)>,
    ) -> Result<(), Errno> {
        let vm = core
            .files
            .get_mut(&file)
            .and_then(|f| f.vms.get_mut(&id))
            .filter(|v| !v.destroyed)
            .ok_or(Errno::EINVAL)?;
        if (va | size) & 0xFFF != 0 || va.checked_add(size).is_none_or(|e| e > vm.user_end) {
            return Err(Errno::EINVAL);
        }
        // An empty range has nothing to change, and no region to lock.
        if size == 0 {
            return Ok(());
        }
        let (start, end) = (va, va + size);
        let slot = vm.as_slot;
        match flags & crate::uapi::OP_TYPE_MASK {
            crate::uapi::OP_MAP => {
                if vm.unusable {
                    return Err(Errno::EINVAL);
                }
                let (gem, off) = gem.ok_or(Errno::EINVAL)?;
                if off & 0xFFF != 0 || off.checked_add(size).is_none_or(|e| e > gem.size()) {
                    return Err(Errno::EINVAL);
                }
                let pas = gem.phys_pages()?;
                let first = (off / 0x1000) as usize;
                let pas = pas
                    .get(first..first + (size / 0x1000) as usize)
                    .ok_or(Errno::EINVAL)?
                    .to_vec();
                let m = Map {
                    read_only: flags & crate::uapi::MAP_READONLY != 0,
                    no_exec: flags & crate::uapi::MAP_NOEXEC != 0,
                    cacheable: flags & crate::uapi::MAP_UNCACHED == 0,
                };
                let (tag, bits) = (&self.tag, vm.va_bits);
                let pt = &mut vm.pt;
                let r = mem::update(*self, slot, start, end, || {
                    pt.unmap(tag, bits, start, size);
                    pt.map_pages(tag, bits, start, &pas, m)
                });
                // Before the outcome is looked at: however far it got, the tables may lead to the
                // buffer from here on.
                vm.mappings.push(Mapping {
                    va,
                    len: size,
                    _gem: Some(gem),
                });
                let r = r.map_err(|_| {
                    vm.unusable = true;
                    Errno::EIO
                })?;
                // A mapping wholly replaced lets its buffer go; one only partly replaced keeps its
                // reference, since some of its pages are still mapped.
                let new = vm.mappings.pop();
                vm.mappings
                    .retain(|x| !(x.va >= start && x.va + x.len <= end));
                vm.mappings.extend(new);
                if r.is_err() {
                    vm.unusable = true;
                    return Err(Errno::ENOMEM);
                }
                Ok(())
            }
            crate::uapi::OP_UNMAP => {
                let (tag, bits) = (&self.tag, vm.va_bits);
                let pt = &mut vm.pt;
                mem::update(*self, slot, start, end, || pt.unmap(tag, bits, start, size))
                    .map_err(|_| Errno::EIO)?;
                vm.mappings
                    .retain(|x| !(x.va >= start && x.va + x.len <= end));
                Ok(())
            }
            _ => Err(Errno::EINVAL),
        }
    }

    /// GROUP_CREATE (10 §10.6.1, 07 §7.3.2): `queues` as (priority, ring size).
    #[allow(clippy::too_many_arguments, reason = "the request's own fields")]
    pub(crate) fn group_create(
        &self,
        core: &mut Core,
        file: u64,
        vm_id: u32,
        queues: &[(u8, u32)],
        masks: (u64, u64, u64),
        max: [u8; 3],
        priority: u8,
    ) -> Result<u32, Errno> {
        if !core
            .files
            .get(&file)
            .and_then(|f| f.vms.get(&vm_id))
            .is_some_and(|v| !v.destroyed)
        {
            return Err(Errno::EINVAL);
        }
        if core
            .files
            .get(&file)
            .is_some_and(|f| f.groups.len() >= MAX_GROUPS as usize)
        {
            return Err(Errno::EBUSY);
        }
        let fw = core.fw.as_mut().ok_or(Errno::ENODEV)?;
        let iface = fw.iface;
        if queues.is_empty() || queues.len() > iface.streams as usize {
            return Err(Errno::EINVAL);
        }
        // The MCU's buffers; on a failure the ones made are unmapped and freed (nothing ran).
        let mut mcu: Vec<Kbo> = Vec::new();
        let sizes = [
            u64::from(iface.suspend_size.max(1)),
            u64::from(iface.protm_suspend_size.max(1)),
        ]
        .into_iter()
        .chain(queues.iter().map(|_| 0x2000));
        for (k, size) in sizes.enumerate() {
            match fw.kbo(*self, size, if k < 2 { MCU_CACHED } else { MCU_NC }) {
                Ok(b) => mcu.push(b),
                Err(e) => {
                    for b in mcu {
                        fw.free(*self, b);
                    }
                    return Err(e);
                }
            }
        }
        let mut mcu = mcu.into_iter();
        let (Some(suspend), Some(protm)) = (mcu.next(), mcu.next()) else {
            return Err(Errno::ENOMEM);
        };
        let ios: Vec<Kbo> = mcu.collect();
        let vm = core
            .files
            .get_mut(&file)
            .and_then(|f| f.vms.get_mut(&vm_id))
            .filter(|v| !v.destroyed)
            .ok_or(Errno::EINVAL)?;
        let syncs = mem::kbo(
            *self,
            &self.tag,
            &mut vm.pt,
            vm.as_slot,
            vm.va_bits,
            &mut vm.krange,
            16 * queues.len() as u64,
            VM_NC,
            &mut vm.retired,
        );
        let mut rings = Vec::new();
        for &(_, size) in queues {
            match mem::kbo(
                *self,
                &self.tag,
                &mut vm.pt,
                vm.as_slot,
                vm.va_bits,
                &mut vm.krange,
                u64::from(size),
                VM_NC,
                &mut vm.retired,
            ) {
                Ok(r) => rings.push(r),
                Err(_) => break,
            }
        }
        let syncs = match syncs {
            Ok(s) if rings.len() == queues.len() => s,
            other => {
                // Mapped in the VM: retired with it, not freed here.
                vm.retired.extend(rings);
                if let Ok(s) = other {
                    vm.retired.push(s);
                }
                let fw = core.fw.as_mut().ok_or(Errno::ENODEV)?;
                fw.free(*self, suspend);
                fw.free(*self, protm);
                for io in ios {
                    fw.free(*self, io);
                }
                return Err(Errno::ENOMEM);
            }
        };
        let mut qs = Vec::new();
        for ((&(priority, _), io), ring) in queues.iter().zip(ios).zip(rings) {
            qs.push(Queue {
                ring,
                io,
                priority,
                insert: 0,
                seq: 0,
                last: None,
                watch: Watch::default(),
            });
        }
        vm.users += 1;
        let f = core.files.get_mut(&file).ok_or(Errno::EINVAL)?;
        let handle = (1..=MAX_GROUPS)
            .find(|h| !f.groups.contains_key(h))
            .ok_or(Errno::EBUSY)?;
        f.groups.insert(
            handle,
            Group {
                vm: vm_id,
                queues: qs,
                slot: None,
                priority,
                used: 0,
                suspended: false,
                csg_priority: 0,
                ran: 0,
                active: false,
                leaving: None,
                state: GState::Created,
                compute: masks.0,
                fragment: masks.1,
                tiler: masks.2,
                max,
                suspend,
                protm,
                syncs: Arc::new(syncs),
                fatal_queues: 0,
                timedout: false,
                innocent: false,
            },
        );
        Ok(handle)
    }

    /// GROUP_DESTROY, and a closing file's groups: off the firmware first (TERMINATE), then
    /// every queue's sync object set to its last job so waiters are released (07 §7.10.5), then
    /// the memory.
    pub(crate) fn group_destroy(
        &self,
        core: &mut Core,
        file: u64,
        handle: u32,
        s: &Sleepable,
    ) -> Result<(), Errno> {
        let mut g = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.remove(&handle))
            .ok_or(Errno::EINVAL)?;
        let mut off_firmware = true;
        if let Some(slot) = g.slot.take() {
            // One on its way off is waited for: two requests at once are not told apart.
            off_firmware = if g.leaving.is_some() {
                self.suspend_group(core, slot)
            } else {
                self.terminate(core, slot, g.queues.len())
            };
            core.csg[slot as usize] = None;
            self.slot_freed(core);
            if !off_firmware {
                // Its memory can go once the GPU has been reset, and not before. Said again, as
                // whoever saw to an earlier word of it did not know of this one.
                self.hang("a group did not leave it");
                off_firmware = self.recover(core, s);
            }
        }
        for (k, q) in g.queues.iter().enumerate() {
            g.syncs.mem.write_at::<u64>(16 * k, q.seq);
            g.syncs.mem.write_at::<u32>(16 * k + 8, u32::MAX);
        }
        self.wake_all();
        let vm_id = g.vm;
        let Some(fw) = core.fw.as_mut() else {
            core.keep(Box::new(g));
            return Ok(());
        };
        if !off_firmware {
            core.keep(Box::new(g));
            return Ok(());
        }
        let Group {
            queues,
            suspend,
            protm,
            syncs,
            ..
        } = g;
        fw.free(*self, suspend);
        fw.free(*self, protm);
        let mut rings = Vec::new();
        for q in queues {
            fw.free(*self, q.io);
            rings.push(q.ring);
        }
        let mut drop_vm = false;
        if let Some(vm) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.vms.get_mut(&vm_id))
        {
            vm.retired.extend(rings);
            vm.retired_syncs.push(syncs);
            vm.users -= 1;
            if vm.users == 0 {
                if vm.destroyed {
                    drop_vm = true;
                } else if let Some(slot) = vm.as_slot.take() {
                    // No group uses its MMU slot any more: it goes back.
                    if self.vacate(slot) {
                        core.as_slots[slot] = None;
                    } else {
                        vm.as_slot = Some(slot);
                    }
                }
            }
        }
        if drop_vm {
            self.drop_vm(core, file, vm_id);
        }
        Ok(())
    }

    /// Sends TERMINATE to CSG slot `slot` and waits; `false` if the firmware did not answer.
    fn terminate(&self, core: &mut Core, slot: u32, queues: usize) -> bool {
        let Some(fw) = core.fw.as_ref() else {
            return true;
        };
        let sh = shared(fw);
        let Ok(b) = csf::csg(&sh, &fw.iface, slot) else {
            return true;
        };
        csf::stop_group(&sh, &b, csf::CSG_TERMINATE);
        let ok = self.ring_and_wait(&sh, fw, slot, &b, 0);
        for j in 0..queues as u32 {
            if let Ok(c) = csf::cs(&sh, &fw.iface, slot, j) {
                csf::stop_stream(&sh, &c);
            }
        }
        if !ok {
            self.log(format_args!("group on slot {slot} did not terminate"));
        }
        ok
    }

    /// Sends SUSPEND to CSG slot `slot` and waits; `false` if the firmware did not answer.
    fn suspend_group(&self, core: &mut Core, slot: u32) -> bool {
        let Some(fw) = core.fw.as_ref() else {
            return true;
        };
        let sh = shared(fw);
        let Ok(b) = csf::csg(&sh, &fw.iface, slot) else {
            return true;
        };
        csf::stop_group(&sh, &b, csf::CSG_SUSPEND);
        let ok = self.ring_and_wait(&sh, fw, slot, &b, 0);
        if !ok {
            self.log(format_args!("group on slot {slot} did not suspend"));
        }
        ok
    }

    /// Rings CSG slot `slot` (its GLB doorbell bit and doorbell 0) and waits up to 100 ms for its
    /// state and the toggles in `mask` to be acknowledged, ringing again (a real edge only) when a
    /// request seems missed (06 §6.3.8). Firmware that does not answer is taken for dead
    /// (07 §7.11).
    fn ring_and_wait(
        &self,
        sh: &SharedMem<'_>,
        fw: &Booted,
        slot: u32,
        b: &Blocks,
        mask: u32,
    ) -> bool {
        let i = &fw.iface;
        csf::ring_group(sh, i, slot);
        crate::mcu::ring(self.gpu);
        for n in 0..10_000u32 {
            if csf::csg_acked(sh, b, mask) {
                return true;
            }
            if n % 200 == 199
                && csf::read64(sh, i.glb_input + 0x08) as u32 == sh.read32(i.glb_output + 0x08)
            {
                csf::ring_group(sh, i, slot);
                crate::mcu::ring(self.gpu);
            }
            bus::manager().delay_us(10);
        }
        let ok = csf::csg_acked(sh, b, mask);
        if !ok {
            self.hang("it did not answer a request");
        }
        ok
    }

    /// Takes a CSG slot back from the resident group, other than `keep`, that has been unused the
    /// longest and has nothing in flight (the idle pass of 07 §7.6.3: the group's rings are
    /// empty and its jobs have finished, so TERMINATE loses nothing, and the next submission
    /// starts it again from the rings' pointers). With `want_mmu`, only a group whose VM no busy
    /// one keeps on its MMU slot counts. `false` when there is none to take.
    fn evict_idle(&self, core: &mut Core, keep: (u64, u32), want_mmu: bool) -> bool {
        let mut best: Option<(u64, u32, u32, u64)> = None; // (used, slot, group handle, file)
        for (slot, held) in core.csg.iter().enumerate() {
            let Some((f, h)) = *held else { continue };
            if (f, h) == keep {
                continue;
            }
            let Some(g) = core.files.get(&f).and_then(|x| x.groups.get(&h)) else {
                continue;
            };
            if g.state == GState::Terminated
                || g.leaving.is_some()
                || g.timedout
                || g.fatal_queues != 0
                || !group_idle(g)
            {
                continue;
            }
            if want_mmu {
                let others = core
                    .csg
                    .iter()
                    .enumerate()
                    .filter(|&(s2, _)| s2 != slot)
                    .filter_map(|(_, x)| *x)
                    .filter(|&(f2, _)| f2 == f)
                    .filter_map(|(f2, h2)| core.files.get(&f2).and_then(|x| x.groups.get(&h2)))
                    .any(|g2| g2.vm == g.vm && !group_idle(g2));
                if others {
                    continue;
                }
            }
            if best.is_none_or(|b| g.used < b.0) {
                best = Some((g.used, slot as u32, h, f));
            }
        }
        let Some((_, slot, handle, file)) = best else {
            return false;
        };
        let vm_id = core.files[&file].groups[&handle].vm;
        // SUSPEND, not TERMINATE: the stream's registers (its state between jobs, which the
        // command streams rely on) are kept in the suspend buffer for the resume (07 §7.6.4).
        if !self.suspend_group(core, slot) {
            return false;
        }
        if let Some(g) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
        {
            g.slot = None;
            g.suspended = true;
            g.state = GState::Created;
        }
        self.release_slot(core, slot, file, vm_id);
        true
    }

    /// A slot is free: whoever waits for one gets it now.
    fn slot_freed(&self, core: &Core) {
        if core.waiting {
            self.turn_at(sched::now_ns());
        }
    }

    /// CSG slot `slot` is free: the firmware has let go of its group, one of `file`'s VM `vm_id`.
    /// The VM's MMU slot goes too when no other resident group of it is left.
    fn release_slot(&self, core: &mut Core, slot: u32, file: u64, vm_id: u32) {
        core.csg[slot as usize] = None;
        let used_by_other = core
            .csg
            .iter()
            .filter_map(|x| *x)
            .filter(|&(f, _)| f == file)
            .filter_map(|(f, h)| core.files.get(&f).and_then(|x| x.groups.get(&h)))
            .any(|g| g.vm == vm_id);
        if !used_by_other
            && let Some(vm) = core
                .files
                .get_mut(&file)
                .and_then(|f| f.vms.get_mut(&vm_id))
            && let Some(mslot) = vm.as_slot
            && self.vacate(mslot)
        {
            vm.as_slot = None;
            self.mmu_mask
                .fetch_and(!(1 << mslot), core::sync::atomic::Ordering::AcqRel);
            vm.faulted = false;
            core.as_slots[mslot] = None;
        }
        self.slot_freed(core);
    }

    /// Ends the groups with a job that has run for too long (07 §7.10.3), and says when to look
    /// again. None is blamed for firmware that is dead: the reset that follows says so.
    pub(crate) fn end_overdue(&self, core: &mut Core) {
        if !self.answers(core) {
            return;
        }
        while let Some((file, handle)) = self.overdue(core, sched::now_ns()) {
            self.time_out(core, file, handle, "a job did not end");
            // Firmware that did not answer is not asked about the next one.
            if self.hung() {
                break;
            }
        }
        self.wake_all();
    }

    /// Takes a group whose job does not end off the firmware for good. Its jobs finish with an
    /// error only once it is off, as until then they may still write. One the firmware does not
    /// give up is lost to the reset that follows ([`crate::Hw::recover`]).
    fn time_out(&self, core: &mut Core, file: u64, handle: u32, why: &str) {
        let Some(g) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
            .filter(|g| !g.timedout)
        else {
            return;
        };
        g.timedout = true;
        g.leaving = None;
        let (slot, queues, vm_id) = (g.slot, g.queues.len(), g.vm);
        if let Some(slot) = slot {
            self.log(format_args!(
                "CSG slot {slot}: {why}; its group is terminated"
            ));
            if !self.terminate(core, slot, queues) {
                return;
            }
            // What it still had to say is not taken for the slot's next group's.
            self.slot_events(core, 1 << slot, true);
            self.release_slot(core, slot, file, vm_id);
        }
        if let Some(g) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
        {
            g.slot = None;
            g.state = GState::Terminated;
            finish_queues(g, u32::MAX);
        }
    }

    /// Whether a job is in flight: the GPU has to stay on. A queue that failed has none.
    pub(crate) fn busy(&self, core: &Core) -> bool {
        // Those without a slot too: their jobs wait for one.
        core.files
            .values()
            .flat_map(|f| f.groups.values())
            .any(has_work)
    }

    /// Takes every group off the firmware and every address space but the MCU's off its slot,
    /// before the GPU loses its power (07 §7.12.1). A group is suspended, and its next submission
    /// resumes it; one that failed is terminated, as is one that does not suspend, whose state
    /// is lost.
    pub(crate) fn park(&self, core: &mut Core) {
        for slot in 0..core.csg.len() {
            let Some((file, handle)) = core.csg[slot].take() else {
                continue;
            };
            let Some((sound, queues)) = core
                .files
                .get(&file)
                .and_then(|f| f.groups.get(&handle))
                .map(|g| (!g.timedout && g.fatal_queues == 0, g.queues.len()))
            else {
                continue;
            };
            let kept = sound && self.suspend_group(core, slot as u32);
            if !kept {
                self.terminate(core, slot as u32, queues);
            }
            if let Some(g) = core
                .files
                .get_mut(&file)
                .and_then(|f| f.groups.get_mut(&handle))
            {
                g.slot = None;
                g.leaving = None;
                g.suspended = kept;
                g.state = GState::Created;
                if !kept {
                    fail_queues(g, u32::MAX);
                }
            }
        }
        // The suspend buffers reach memory before the L2 goes.
        let flushed =
            panthor::control::flush(self.gpu, &mut Spin, panthor::control::Flush::SUSPEND);
        for (slot, held) in core.as_slots.iter().enumerate().skip(1) {
            if held.is_some() {
                // Off the GPU with its power, if not now.
                let _ = mmu::disable(self.gpu, &mut Spin, slot);
            }
        }
        if let Err(e) = flushed {
            let lost = self.unseat(core, false);
            self.log(format_args!(
                "flush of the suspended groups: {e:?}; {lost} group(s) lost"
            ));
        } else {
            self.unbind_all(core);
        }
    }

    /// The bookkeeping of a GPU that has been reset, whose firmware had not let go of the groups
    /// on it: those are lost, as are the suspended ones if `kept` says their state may not have
    /// reached memory. Their jobs are finished with an error, and they say that they timed out.
    /// How many.
    pub(crate) fn unseat(&self, core: &mut Core, kept: bool) -> usize {
        core.csg.fill(None);
        core.ahead = false;
        let mut lost = 0;
        for g in core.files.values_mut().flat_map(|f| f.groups.values_mut()) {
            g.leaving = None;
            if g.slot.take().is_none() && (kept || !g.suspended) {
                continue;
            }
            g.suspended = false;
            g.state = GState::Created;
            g.innocent = !g.timedout && g.fatal_queues == 0;
            g.timedout = true;
            finish_queues(g, u32::MAX);
            lost += 1;
        }
        self.unbind_all(core);
        // Those whose jobs were waiting go on.
        core.waiting = self.busy(core);
        self.slot_freed(core);
        lost
    }

    /// No address space but the microcontroller's is on a slot any more.
    fn unbind_all(&self, core: &mut Core) {
        for held in core.as_slots.iter_mut().skip(1) {
            let Some((file, vm)) = held.take() else {
                continue;
            };
            if let Some(v) = core.files.get_mut(&file).and_then(|f| f.vms.get_mut(&vm)) {
                v.as_slot = None;
                v.faulted = false;
            }
        }
        // Slot 0's alone again.
        self.mmu_mask
            .store(1, core::sync::atomic::Ordering::Release);
    }

    /// Gives group `handle` of `file` a CSG slot (and its VM an MMU slot) and starts it
    /// (07 §7.3.3), with CSG priority `at` or one by its userspace priority. When all are taken, a
    /// resident group with nothing in flight gives its up; `EAGAIN` if there is none, or if this
    /// one is on its way off its slot (its turn comes: [`Self::turns`]).
    fn make_resident(
        &self,
        core: &mut Core,
        file: u64,
        handle: u32,
        at: Option<u8>,
    ) -> Result<u32, Errno> {
        let (vm_id, slot) = {
            let g = core
                .files
                .get(&file)
                .and_then(|f| f.groups.get(&handle))
                .ok_or(Errno::EINVAL)?;
            if g.leaving.is_some() {
                return Err(Errno::EAGAIN);
            }
            if let Some(s) = g.slot {
                return Ok(s);
            }
            (g.vm, g.slot)
        };
        debug_assert!(slot.is_none());
        let groups = core.fw.as_ref().ok_or(Errno::ENODEV)?.iface.groups.min(16) as usize;
        if core.csg.is_empty() {
            core.csg = alloc::vec![None; groups];
        }
        // The MMU slot first: giving a group's up may free a CSG slot as well.
        let needs_mmu = core
            .files
            .get(&file)
            .and_then(|f| f.vms.get(&vm_id))
            .is_some_and(|vm| vm.as_slot.is_none());
        if needs_mmu {
            let present = self.info.as_present;
            while !(1..core.as_slots.len())
                .any(|s| present & (1 << s) != 0 && core.as_slots[s].is_none())
            {
                if !self.evict_idle(core, (file, handle), true) {
                    return Err(Errno::EAGAIN);
                }
            }
        }
        let csg_slot = match core.csg.iter().position(Option::is_none) {
            Some(s) => s,
            None if self.evict_idle(core, (file, handle), false) => core
                .csg
                .iter()
                .position(Option::is_none)
                .ok_or(Errno::EAGAIN)?,
            None => return Err(Errno::EAGAIN),
        } as u32;
        // The VM's MMU slot.
        let as_slot = {
            let vm = core
                .files
                .get(&file)
                .and_then(|f| f.vms.get(&vm_id))
                .ok_or(Errno::EINVAL)?;
            match vm.as_slot {
                Some(s) if !vm.faulted => s,
                Some(s) => {
                    let (root, bits) = (vm.pt.root, vm.va_bits);
                    mmu::enable(
                        self.gpu,
                        &mut Spin,
                        s,
                        root,
                        mmu::memattr(false),
                        mmu::transcfg(bits, false),
                    )
                    .map_err(|_| {
                        self.hang("an address space command did not end");
                        Errno::EIO
                    })?;
                    self.mmu_mask
                        .fetch_or(1 << s, core::sync::atomic::Ordering::AcqRel);
                    if let Some(vm) = core
                        .files
                        .get_mut(&file)
                        .and_then(|f| f.vms.get_mut(&vm_id))
                    {
                        vm.faulted = false;
                    }
                    s
                }
                None => {
                    let present = self.info.as_present;
                    let s = (1..core.as_slots.len())
                        .find(|&s| present & (1 << s) != 0 && core.as_slots[s].is_none())
                        .ok_or(Errno::EBUSY)?;
                    let (root, bits) = (vm.pt.root, vm.va_bits);
                    // The slot is the VM's even if the command does not end: its tables then
                    // stay until the slot is known to be off them.
                    core.as_slots[s] = Some((file, vm_id));
                    if let Some(vm) = core
                        .files
                        .get_mut(&file)
                        .and_then(|f| f.vms.get_mut(&vm_id))
                    {
                        vm.as_slot = Some(s);
                    }
                    mmu::enable(
                        self.gpu,
                        &mut Spin,
                        s,
                        root,
                        mmu::memattr(false),
                        mmu::transcfg(bits, false),
                    )
                    .map_err(|_| {
                        self.hang("an address space command did not end");
                        Errno::EIO
                    })?;
                    self.mmu_mask
                        .fetch_or(1 << s, core::sync::atomic::Ordering::AcqRel);
                    s
                }
            }
        };
        // The CSG priorities the resident groups hold, so this one's differs from all.
        let taken = core
            .csg
            .iter()
            .filter_map(|x| *x)
            .filter_map(|(f, h)| core.files.get(&f).and_then(|x| x.groups.get(&h)))
            .fold(0u16, |m, g| m | 1 << g.csg_priority);
        let fw = core.fw.as_ref().ok_or(Errno::ENODEV)?;
        let sh = shared(fw);
        let g = core
            .files
            .get(&file)
            .and_then(|f| f.groups.get(&handle))
            .ok_or(Errno::EINVAL)?;
        let b = csf::csg(&sh, &fw.iface, csg_slot).map_err(|_| Errno::EIO)?;
        let csg_priority = at.unwrap_or_else(|| pick_csg_priority(taken, g.priority));
        let mut streams = 0u32;
        for (j, q) in g.queues.iter().enumerate() {
            let c = csf::cs(&sh, &fw.iface, csg_slot, j as u32).map_err(|_| Errno::EIO)?;
            // The input page's EXTRACT from the output page's (06 §6.6.6).
            let out_extract = q.io.mem.read_at::<u64>(0x1000);
            q.io.mem.write_at::<u64>(8, out_extract);
            csf::program_stream(
                &sh,
                &c,
                &csf::Stream {
                    ring: q.ring.va,
                    ring_size: q.ring.len() as u32,
                    user_input: q.io.va,
                    user_output: q.io.va + 0x1000,
                    priority: q.priority,
                    doorbell: (csg_slot + 1) as u8,
                },
            );
            streams |= 1 << j;
        }
        let cfg = config(g, csg_priority, as_slot as u32);
        let state = if g.suspended {
            csf::CSG_RESUME
        } else {
            csf::CSG_START
        };
        csf::start_group(&sh, &fw.iface, &b, &cfg, streams, state);
        let started = self.ring_and_wait(&sh, fw, csg_slot, &b, csf::CSG_ENDPOINT_CONFIG);
        // The slot is the group's even if it did not start: the firmware may have it, and its
        // memory stays until the reset.
        core.csg[csg_slot as usize] = Some((file, handle));
        if let Some(g) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
        {
            g.slot = Some(csg_slot);
            g.csg_priority = csg_priority;
            g.suspended = false;
            g.state = GState::Active;
        }
        if !started {
            self.log(format_args!("group did not start on CSG slot {csg_slot}"));
            return Err(Errno::EIO);
        }
        Ok(csg_slot)
    }

    /// Writes one job into queue `q` of group `handle` (07 §7.4.3) and rings its doorbell.
    /// Returns its fence. An empty job's fence is the queue's last one.
    #[allow(clippy::too_many_arguments, reason = "the request's own fields")]
    pub(crate) fn submit(
        &self,
        core: &mut Core,
        file: u64,
        handle: u32,
        q: usize,
        stream: u64,
        size: u32,
        flush_id: u32,
    ) -> Result<Arc<dyn drm::Fence>, Errno> {
        // Nothing is queued for a GPU the driver has let go of.
        if self.gone() || self.failed() {
            return Err(Errno::ENODEV);
        }
        // The caller tries again: once the GPU is reset, this group may be one that goes on.
        if self.hung() {
            return Err(Errno::EAGAIN);
        }
        {
            let g = core
                .files
                .get(&file)
                .and_then(|f| f.groups.get(&handle))
                .ok_or(Errno::EINVAL)?;
            if g.state == GState::Terminated || g.timedout || g.fatal_queues != 0 {
                return Err(Errno::EINVAL);
            }
            if q >= g.queues.len() {
                return Err(Errno::EINVAL);
            }
            // Its address space is not what the program asked for: a binding failed part-way.
            if core.files[&file].vms.get(&g.vm).is_some_and(|v| v.unusable) {
                return Err(Errno::EINVAL);
            }
            if size == 0 {
                return Ok(g.queues[q]
                    .last
                    .clone()
                    .unwrap_or_else(|| Arc::new(drm::syncobj::Done)));
            }
        }
        // Without a slot the job waits in its ring for the group's turn.
        let slot = match self.make_resident(core, file, handle, None) {
            Ok(slot) => Some(slot),
            Err(Errno::EAGAIN) if !self.hung() => None,
            Err(e) => return Err(e),
        };
        core.clock += 1;
        let clock = core.clock;
        let fw = core.fw.as_ref().ok_or(Errno::ENODEV)?;
        let (regs_n, sb) = (fw.iface.work_registers(), fw.iface.cs_features >> 8 & 0xFF);
        let g = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
            .ok_or(Errno::EINVAL)?;
        g.used = clock;
        let syncs = Arc::clone(&g.syncs);
        let now = sched::now_ns();
        let qu = &mut g.queues[q];
        let ring_size = qu.ring.len();
        let extract = qu.io.mem.read_at::<u64>(0x1000);
        if qu.insert + JOB_BYTES - extract > ring_size {
            return Err(Errno::EAGAIN);
        }
        let words = ring::job(regs_n, sb, stream, size, syncs.va + 16 * q as u64, flush_id);
        let at = (qu.insert % ring_size) as usize;
        for (k, w) in words.iter().enumerate() {
            qu.ring.mem.write_at::<u64>(at + 8 * k, *w);
        }
        hal::dma::write_barrier();
        qu.io.mem.write_at::<u64>(8, extract);
        qu.insert += JOB_BYTES;
        qu.io.mem.write_at::<u64>(0, qu.insert);
        // Its time counts from now if nothing is in flight before it. If something is, the time
        // since the last look is left for the next one to judge.
        let done = syncs.mem.read_at::<u64>(16 * q);
        if done >= qu.seq {
            qu.watch.look(done, qu.seq, false, now);
        }
        qu.seq += 1;
        let fence: Arc<dyn drm::Fence> = Arc::new(JobFence {
            syncs,
            off: 16 * q,
            seq: qu.seq,
            dev: Arc::downgrade(self.dev),
        });
        qu.last = Some(Arc::clone(&fence));
        if !g.active {
            g.active = true;
            g.ran = now;
        }
        hal::dma::doorbell_barrier();
        if let Some(slot) = slot {
            self.gpu
                .write32(0x8_0000 + (slot as usize + 1) * 0x1_0000, 1);
        }
        self.contend(core, (file, handle), now);
        // The driver's thread looks in a while, and from then on by itself as long as a job is in
        // flight: it is woken here at most once in that time.
        if self.deadline.load(Ordering::Relaxed) == 0 {
            self.deadline.store(now + LOOK_NS, Ordering::Release);
            self.queue.wake_all();
        }
        Ok(fence)
    }

    /// Group `me` was given work at time `now`: the turns begin if another has some too.
    fn contend(&self, core: &mut Core, me: (u64, u32), now: u64) {
        let group = |(f, h): (u64, u32)| core.files.get(&f).and_then(|x| x.groups.get(&h));
        let Some(g) = group(me) else { return };
        let (mut others, mut below) = (false, false);
        for o in core.csg.iter().flatten().filter(|&&o| o != me) {
            let Some(o) = group(*o).filter(|o| o.active) else {
                continue;
            };
            others = true;
            // One of a lower priority is preferred to it: put right at once.
            below |=
                o.priority < g.priority && (g.slot.is_none() || o.csg_priority > g.csg_priority);
        }
        let off = g.slot.is_none() || g.leaving.is_some();
        core.waiting |= off;
        // Ahead for a turn is not a mistake to put right.
        if below && !core.ahead {
            self.turn_at(now);
        } else if off {
            self.turn_at(now.max(core.turned + TICK_NS));
        } else if others {
            self.turn_at(now + TICK_NS);
        }
    }

    /// Ends a turn, if two groups have work or one waits for a slot, and begins the next
    /// (07 §7.6). Runs on the driver's thread.
    pub(crate) fn turns(&self, core: &mut Core, now: u64) {
        // However this one ends, there is another.
        self.tick.store(now + TICK_NS, Ordering::Release);
        // By the order as it was until now.
        if self.overdue(core, now).is_some() {
            // Seen to next, by `end_overdue`.
            self.deadline.store(1, Ordering::Release);
        }
        for slot in 0..core.csg.len() {
            self.tidy_slot(core, slot as u32, now);
        }
        if self.hung() {
            return;
        }
        // Those to choose from; what else is on a slot keeps it.
        let mut who: Vec<(u64, u32)> = Vec::new();
        let mut entries: Vec<Entry> = Vec::new();
        let (mut kept, mut kept_slots) = (0u16, 0usize);
        for (&file, f) in &core.files {
            for (&handle, g) in &f.groups {
                let busy = has_work(g);
                if g.slot.is_some() && (g.leaving.is_some() || !sound(g)) {
                    kept |= 1 << g.csg_priority;
                    kept_slots += 1;
                } else if g.slot.is_some() || busy && sound(g) {
                    who.push((file, handle));
                    entries.push(Entry {
                        user: g.priority,
                        csg: g.slot.map(|_| g.csg_priority),
                        space: (file, g.vm),
                        busy,
                        ran: g.ran,
                    });
                }
            }
        }
        let spaces = (self.info.as_present & !1).count_ones() as usize;
        let room = Room {
            slots: core.csg.len().saturating_sub(kept_slots),
            spaces: spaces.saturating_sub(kept_slots),
        };
        let full = now.saturating_sub(core.turned) >= TICK_NS;
        let due = full && now.saturating_sub(core.went_ahead) >= STARVED_NS;
        let p = plan::plan(&entries, room, now, full, due);
        core.looked = now;
        if full {
            core.turned = now;
            core.ahead = p.ahead;
        }
        if p.ahead {
            core.went_ahead = now;
        }
        // Who has to go, the least preferred last. They keep their priorities until they do.
        let mut going: Vec<usize> = (0..entries.len())
            .filter(|i| entries[*i].csg.is_some() && !p.order.contains(i))
            .collect();
        going.sort_by_key(|&i| core::cmp::Reverse(entries[i].csg));
        for &i in &going {
            kept |= 1 << entries[i].csg.unwrap_or(0);
        }
        let order: Vec<(usize, u8)> = (p.order.iter().copied())
            .zip(plan::priorities(kept, p.order.len()))
            .collect();
        let changed: Vec<((u64, u32), u8)> = order
            .iter()
            .filter(|&&(i, at)| entries[i].csg.is_some_and(|c| c != at))
            .map(|&(i, at)| (who[i], at))
            .collect();
        if !self.prefer(core, &changed) {
            return;
        }
        'groups: for &(i, at) in order.iter().filter(|&&(i, _)| entries[i].csg.is_none()) {
            loop {
                match self.make_resident(core, who[i].0, who[i].1, Some(at)) {
                    Ok(_) => break,
                    Err(Errno::EAGAIN) if !self.hung() => {
                        let Some(v) = going.pop() else {
                            break 'groups;
                        };
                        // One that takes its time gives its slot to a later turn.
                        if !self.leave(core, who[v], now) {
                            break;
                        }
                    }
                    // Its jobs stay: it is tried again, or a reset sees to it.
                    Err(_) => break 'groups,
                }
            }
        }
        let next = self.take_stock(core);
        self.tick
            .store(if next { now + TICK_NS } else { 0 }, Ordering::Release);
    }

    /// Before a turn: a group that has left slot `slot` since it was told to is taken off it, and
    /// so is one that failed and has nothing left in flight.
    fn tidy_slot(&self, core: &mut Core, slot: u32, now: u64) {
        let Some((file, handle)) = core.csg[slot as usize] else {
            return;
        };
        let Some(g) = core.files.get(&file).and_then(|f| f.groups.get(&handle)) else {
            return;
        };
        let (vm_id, queues) = (g.vm, g.queues.len());
        if let Some(since) = g.leaving {
            let Some(fw) = core.fw.as_ref() else { return };
            let sh = shared(fw);
            let Ok(b) = csf::csg(&sh, &fw.iface, slot) else {
                return;
            };
            if csf::csg_acked(&sh, &b, 0) {
                self.left(core, slot);
            } else if now.saturating_sub(since) > 2 * LIMIT_NS {
                self.hang("a group did not suspend");
            } else {
                // It may have missed the doorbell.
                csf::ring_group(&sh, &fw.iface, slot);
                crate::mcu::ring(self.gpu);
            }
        } else if g.fatal_queues != 0 && !g.timedout && group_idle(g) {
            if !self.terminate(core, slot, queues) {
                return;
            }
            self.slot_events(core, 1 << slot, true);
            if let Some(g) = core
                .files
                .get_mut(&file)
                .and_then(|f| f.groups.get_mut(&handle))
            {
                g.slot = None;
                g.state = GState::Terminated;
            }
            self.release_slot(core, slot, file, vm_id);
        }
    }

    /// Gives the groups on slots their new CSG priorities, all at once (07 §7.6.4); `false` if the
    /// firmware did not answer.
    fn prefer(&self, core: &mut Core, changed: &[((u64, u32), u8)]) -> bool {
        let Some(fw) = core.fw.as_ref() else {
            return false;
        };
        let sh = shared(fw);
        let mut asked: Vec<(u32, Blocks)> = Vec::new();
        for &((file, handle), at) in changed {
            let Some(f) = core.files.get_mut(&file) else {
                continue;
            };
            let Some(g) = f.groups.get_mut(&handle) else {
                continue;
            };
            let (Some(slot), Some(space)) = (g.slot, f.vms.get(&g.vm).and_then(|v| v.as_slot))
            else {
                continue;
            };
            let Ok(b) = csf::csg(&sh, &fw.iface, slot) else {
                continue;
            };
            g.csg_priority = at;
            csf::set_priority(&sh, &fw.iface, &b, &config(g, at, space as u32));
            asked.push((slot, b));
        }
        for &(slot, _) in &asked {
            csf::ring_group(&sh, &fw.iface, slot);
        }
        // The first wait rings for all.
        asked
            .iter()
            .all(|(slot, b)| self.ring_and_wait(&sh, fw, *slot, b, csf::CSG_ENDPOINT_CONFIG))
    }

    /// Tells the firmware to suspend a busy group, and waits a little for it to be off its slot;
    /// whether it is. One whose work cannot be interrupted soon is not worth a reset, which would
    /// take the others' as well: it goes when it can, or when its time is up.
    fn leave(&self, core: &mut Core, who: (u64, u32), now: u64) -> bool {
        let Some(fw) = core.fw.as_ref() else {
            return false;
        };
        let Some(g) = core
            .files
            .get_mut(&who.0)
            .and_then(|f| f.groups.get_mut(&who.1))
        else {
            return false;
        };
        // It may have been taken off meanwhile, as an idle one.
        let Some(slot) = g.slot else {
            return true;
        };
        let sh = shared(fw);
        let Ok(b) = csf::csg(&sh, &fw.iface, slot) else {
            return false;
        };
        g.leaving = Some(now);
        csf::stop_group(&sh, &b, csf::CSG_SUSPEND);
        csf::ring_group(&sh, &fw.iface, slot);
        crate::mcu::ring(self.gpu);
        for _ in 0..200 {
            if csf::csg_acked(&sh, &b, 0) {
                self.left(core, slot);
                return true;
            }
            bus::manager().delay_us(10);
        }
        false
    }

    /// The group on CSG slot `slot` is suspended: what it still had to say is taken, and the slot
    /// is free (07 §7.3.5).
    fn left(&self, core: &mut Core, slot: u32) {
        self.slot_events(core, 1 << slot, true);
        // Unless that ended it.
        let Some((file, handle)) = core.csg[slot as usize] else {
            return;
        };
        let Some(fw) = core.fw.as_ref() else { return };
        let Some(g) = core
            .files
            .get_mut(&file)
            .and_then(|f| f.groups.get_mut(&handle))
        else {
            return;
        };
        let sh = shared(fw);
        for j in 0..g.queues.len() as u32 {
            if let Ok(c) = csf::cs(&sh, &fw.iface, slot, j) {
                csf::stop_stream(&sh, &c);
            }
        }
        g.slot = None;
        g.leaving = None;
        g.suspended = true;
        g.state = GState::Created;
        if g.fatal_queues != 0 {
            // It does not come back, so what its other queues had left fails too.
            fail_queues(g, u32::MAX);
            g.state = GState::Terminated;
            self.wake_all();
        }
        let vm_id = g.vm;
        self.release_slot(core, slot, file, vm_id);
    }
}

impl Dev {
    /// A group with a job that has run for too long, if there is one. Sets when to look next, or
    /// never if no job is in flight. One without a slot has none of its time running.
    pub(crate) fn overdue(&self, core: &mut Core, now: u64) -> Option<(u64, u32)> {
        let resident = || core.csg.iter().filter_map(|x| *x);
        let running: Vec<Rank> = resident()
            .filter_map(|(f, h)| core.files.get(&f).and_then(|x| x.groups.get(&h)))
            .filter(|g| !g.timedout && in_flight(g))
            .map(rank)
            .collect();
        let mut next = 0;
        let mut found = None;
        let all = (core.files.iter_mut())
            .flat_map(|(&f, x)| x.groups.iter_mut().map(move |(&h, g)| ((f, h), g)));
        for ((file, handle), g) in all.filter(|(_, g)| g.active && !g.timedout) {
            let could = g.slot.is_some() && !held_back(rank(g), &running);
            if could {
                g.ran = now;
            }
            for (k, q) in g.queues.iter_mut().enumerate() {
                let done = g.syncs.mem.read_at::<u64>(16 * k);
                match q.watch.look(done, q.seq, could, now) {
                    Look::Idle => continue,
                    Look::Until(_) => {}
                    // If it cannot be ended now, it is tried again.
                    Look::Overdue => found = Some((file, handle)),
                }
                next = now + LOOK_NS;
            }
        }
        self.deadline.store(next, Ordering::Release);
        found
    }

    /// The next turn is to end at time `at`, or before if that is what was said already.
    pub(crate) fn turn_at(&self, at: u64) {
        let at = at.max(1);
        let old = self.tick.load(Ordering::Relaxed);
        if old == 0 || at < old {
            self.tick.store(at, Ordering::Release);
            self.queue.wake_all();
        }
    }

    /// Looks at who has work, and says whether there is a turn to end.
    pub(crate) fn take_stock(&self, core: &mut Core) -> bool {
        let (mut busy, mut waiting, mut leaving) = (0, false, false);
        for g in core.files.values_mut().flat_map(|f| f.groups.values_mut()) {
            leaving |= g.leaving.is_some();
            g.active &= has_work(g);
            if g.active {
                busy += 1;
                waiting |= g.slot.is_none();
            }
        }
        core.waiting = waiting;
        // With nobody on a slot nobody is ahead.
        core.ahead &= core.csg.iter().any(Option::is_some);
        busy > 1 || waiting || leaving || core.ahead
    }

    pub(crate) fn group_state(
        &self,
        core: &Core,
        file: u64,
        handle: u32,
    ) -> Result<(u32, u32), Errno> {
        let g = core
            .files
            .get(&file)
            .and_then(|f| f.groups.get(&handle))
            .ok_or(Errno::EINVAL)?;
        let mut state = 0;
        if g.timedout {
            state |= crate::uapi::STATE_TIMEDOUT;
        }
        if g.innocent {
            state |= crate::uapi::STATE_INNOCENT;
        }
        if g.fatal_queues != 0 {
            state |= crate::uapi::STATE_FATAL_FAULT;
        }
        Ok((state, g.fatal_queues))
    }
}

impl Hw<'_> {
    /// TILER_HEAP_CREATE (10 §10.7.1, 08 §8.3.4): the context's and the first chunk's addresses.
    #[allow(clippy::too_many_arguments, reason = "the request's own fields")]
    pub(crate) fn heap_create(
        &self,
        core: &mut Core,
        file: u64,
        vm_id: u32,
        initial: u32,
        chunk_size: u32,
        max_chunks: u32,
        target: u32,
    ) -> Result<(u32, u64, u64), Errno> {
        if initial == 0 || initial > max_chunks {
            return Err(Errno::EINVAL);
        }
        if !chunk_size.is_multiple_of(0x1000) || !(0x2_0000..=0x80_0000).contains(&chunk_size) {
            return Err(Errno::EINVAL);
        }
        let vm = core
            .files
            .get_mut(&file)
            .and_then(|f| f.vms.get_mut(&vm_id))
            .filter(|v| !v.destroyed)
            .ok_or(Errno::EINVAL)?;
        let stride = 32u64.max(1 << self.info.l2_line_log2());
        if vm.heaps.is_none() {
            let pool = mem::kbo(
                *self,
                &self.tag,
                &mut vm.pt,
                vm.as_slot,
                vm.va_bits,
                &mut vm.krange,
                MAX_HEAPS as u64 * stride,
                VM_CACHED,
                &mut vm.retired,
            )
            .map_err(|_| Errno::ENOMEM)?;
            vm.heaps = Some(HeapPool {
                pool,
                heaps: (0..MAX_HEAPS).map(|_| None).collect(),
            });
        }
        let idx = vm
            .heaps
            .as_ref()
            .and_then(|p| p.heaps.iter().position(Option::is_none))
            .ok_or(Errno::EBUSY)?;
        let mut chunks: Vec<Kbo> = Vec::new();
        for _ in 0..initial {
            let c = match mem::kbo(
                *self,
                &self.tag,
                &mut vm.pt,
                vm.as_slot,
                vm.va_bits,
                &mut vm.krange,
                u64::from(chunk_size),
                VM_CACHED,
                &mut vm.retired,
            ) {
                Ok(c) => c,
                Err(_) => {
                    vm.retired.extend(chunks);
                    return Err(Errno::ENOMEM);
                }
            };
            // NEXT points at the chunk made before (08 §8.3.4).
            if let Some(prev) = chunks.last() {
                c.mem
                    .write_at::<u64>(0, prev.va | u64::from(chunk_size >> 12));
            }
            chunks.push(c);
        }
        let first = chunks.last().map_or(0, |c| c.va);
        let pool = vm.heaps.as_mut().ok_or(Errno::EINVAL)?;
        let ctx = pool.pool.va + idx as u64 * stride;
        for k in 0..stride as usize / 4 {
            pool.pool
                .mem
                .write_at::<u32>(idx * stride as usize + 4 * k, 0);
        }
        pool.heaps[idx] = Some(Heap {
            chunks,
            chunk_size: u64::from(chunk_size),
            max_chunks,
            target_in_flight: target,
        });
        Ok((vm_id << 16 | idx as u32, ctx, first))
    }
}

impl Dev {
    pub(crate) fn heap_destroy(
        &self,
        core: &mut Core,
        file: u64,
        handle: u32,
    ) -> Result<(), Errno> {
        let vm = core
            .files
            .get_mut(&file)
            .and_then(|f| f.vms.get_mut(&(handle >> 16)))
            .ok_or(Errno::EINVAL)?;
        let pool = vm.heaps.as_mut().ok_or(Errno::ENOENT)?;
        let heap = pool
            .heaps
            .get_mut((handle & 0xFFFF) as usize)
            .and_then(Option::take)
            .ok_or(Errno::EINVAL)?;
        vm.retired.extend(heap.chunks);
        Ok(())
    }
}

impl Hw<'_> {
    /// A file closed: its groups, then its VMs.
    pub(crate) fn file_closed(&self, core: &mut Core, file: u64, s: &Sleepable) {
        let groups: Vec<u32> = core
            .files
            .get(&file)
            .map(|f| f.groups.keys().copied().collect())
            .unwrap_or_default();
        for g in groups {
            let _ = self.group_destroy(core, file, g, s);
        }
        let vms: Vec<u32> = core
            .files
            .get(&file)
            .map(|f| f.vms.keys().copied().collect())
            .unwrap_or_default();
        for v in vms {
            let _ = self.vm_destroy(core, file, v);
        }
        if core.files.get(&file).is_some_and(|f| f.vms.is_empty()) {
            core.files.remove(&file);
        }
    }
}

impl Dev {
    /// The driver is stopping, or its GPU is lost: every queue of every group is failed, so each job's fence is
    /// signaled (the caller wakes the waiters).
    pub(crate) fn fail_all(&self, core: &mut Core) {
        for g in core.files.values_mut().flat_map(|f| f.groups.values_mut()) {
            fail_queues(g, u32::MAX);
        }
    }

    /// Wakes everything waiting on a job.
    pub(crate) fn wake_all(&self) {
        self.done.wake_all();
        let w: Vec<_> = core::mem::take(&mut *self.wakers.lock());
        for x in w {
            x.wake();
        }
    }
}

impl Hw<'_> {
    /// The JOB interrupt's events (06 §6.3.7, 07 §7.9), after the block's bits were cleared.
    pub(crate) fn job_events(&self, core: &mut Core, bits: u32) {
        self.slot_events(core, bits, false);
        // A job may have been its group's last, and the slot is free for one that waits. Not for
        // each of many small ones, nor so that it cuts short the turn of one put ahead.
        if core.waiting && !core.ahead {
            self.turn_at(sched::now_ns().max(core.looked + TICK_NS / 10));
        }
    }

    /// The events of the CSG slots in `bits`; of groups that are `off` the firmware already, whose
    /// requests for tiler memory mean nothing: they are made again after the resume (07 §7.3.5).
    fn slot_events(&self, core: &mut Core, bits: u32, off: bool) {
        let Some(fw) = core.fw.as_ref() else {
            return;
        };
        let sh = shared(fw);
        let iface = fw.iface;
        if bits & crate::mcu::JOB_GLOBAL != 0 {
            csf::ack_global_idle(&sh, &iface);
        }
        let mut sync = false;
        let mut faulted: Vec<(u32, u32)> = Vec::new();
        let mut stuck: Vec<u32> = Vec::new();
        let mut oom: Vec<(u32, u32)> = Vec::new();
        for slot in 0..iface.groups.min(31) {
            if bits & 1 << slot == 0 {
                continue;
            }
            let Ok(b) = csf::csg(&sh, &iface, slot) else {
                continue;
            };
            let irq_req = sh.read32(b.output + csf::CSG_CS_IRQ_REQ);
            let irq_ack = sh.read32(b.input + csf::CSG_CS_IRQ_ACK);
            sh.write32(b.input + csf::CSG_CS_IRQ_ACK, irq_req);
            let ev = csf::events(
                &sh,
                b.input + csf::CSG_REQ,
                b.output + csf::CSG_ACK,
                csf::CSG_EVENTS,
            );
            csf::ack_events(&sh, b.input + csf::CSG_REQ, b.output + csf::CSG_ACK, ev);
            if ev & csf::CSG_SYNC_UPDATE != 0 {
                sync = true;
            }
            if ev & csf::CSG_PROGRESS_TIMER != 0 {
                stuck.push(slot);
            }
            let mut db = 0u32;
            for j in 0..iface.streams.min(32) {
                if (irq_req ^ irq_ack) & 1 << j == 0 {
                    continue;
                }
                let Ok(c) = csf::cs(&sh, &iface, slot, j) else {
                    continue;
                };
                let e = csf::events(
                    &sh,
                    c.input + csf::CS_REQ,
                    c.output + csf::CS_ACK,
                    csf::CS_FATAL_EVENT | csf::CS_FAULT_EVENT | csf::CS_TILER_OOM,
                );
                if e & csf::CS_FATAL_EVENT != 0 {
                    if sh.read32(c.output + csf::CS_FATAL) & 0xFF == csf::CS_UNRECOVERABLE {
                        self.hang("a stream's error it cannot recover from");
                    }
                    self.log(format_args!(
                        "CSG {slot} stream {j}: fatal {:#x} info {:#x}",
                        sh.read32(c.output + csf::CS_FATAL),
                        csf::read64(&sh, c.output + csf::CS_FATAL_INFO)
                    ));
                    faulted.push((slot, 1 << j));
                }
                if e & csf::CS_FAULT_EVENT != 0 {
                    self.log(format_args!(
                        "CSG {slot} stream {j}: fault {:#x} info {:#x}",
                        sh.read32(c.output + csf::CS_FAULT),
                        csf::read64(&sh, c.output + csf::CS_FAULT_INFO)
                    ));
                    db |= 1 << j;
                }
                csf::ack_events(
                    &sh,
                    c.input + csf::CS_REQ,
                    c.output + csf::CS_ACK,
                    e & (csf::CS_FATAL_EVENT | csf::CS_FAULT_EVENT),
                );
                if e & csf::CS_TILER_OOM != 0 && off {
                    csf::ack_events(
                        &sh,
                        c.input + csf::CS_REQ,
                        c.output + csf::CS_ACK,
                        csf::CS_TILER_OOM,
                    );
                } else if e & csf::CS_TILER_OOM != 0 {
                    oom.push((slot, j));
                }
            }
            if db != 0 {
                csf::toggle(
                    &sh,
                    b.input + csf::CSG_DB_REQ,
                    b.output + csf::CSG_DB_ACK,
                    db,
                );
            }
            csf::ring_group(&sh, &iface, slot);
        }
        crate::mcu::ring(self.gpu);
        let failed = !faulted.is_empty() || !stuck.is_empty();
        for (slot, mask) in faulted {
            if let Some((file, h)) = core.csg.get(slot as usize).copied().flatten()
                && let Some(g) = core.files.get_mut(&file).and_then(|f| f.groups.get_mut(&h))
            {
                fail_queues(g, mask);
            }
        }
        for slot in stuck {
            if let Some((file, h)) = core.csg.get(slot as usize).copied().flatten() {
                self.time_out(core, file, h, "the firmware saw no progress");
            }
        }
        for (slot, j) in oom {
            self.tiler_oom(core, slot, j);
        }
        if sync || failed {
            self.wake_all();
        }
    }

    /// A stream's tiler heap ran out (08 §8.4.2): a chunk if the policy allows, else 0, then the
    /// event acknowledged.
    fn tiler_oom(&self, core: &mut Core, slot: u32, j: u32) {
        let Some((file, h)) = core.csg.get(slot as usize).copied().flatten() else {
            return;
        };
        let Some(fw) = core.fw.as_ref() else {
            return;
        };
        let sh = shared(fw);
        let iface = fw.iface;
        let (Ok(b), Ok(c)) = (csf::csg(&sh, &iface, slot), csf::cs(&sh, &iface, slot, j)) else {
            return;
        };
        let addr = csf::read64(&sh, c.output + csf::CS_HEAP_ADDRESS);
        let vt_start = sh.read32(c.output + csf::CS_HEAP_VT_START);
        let vt_end = sh.read32(c.output + csf::CS_HEAP_VT_END);
        let frag_end = sh.read32(c.output + csf::CS_HEAP_FRAG_END);
        let valid = frag_end <= vt_end && vt_end < vt_start;
        let vm_id = core
            .files
            .get(&file)
            .and_then(|f| f.groups.get(&h))
            .map(|g| g.vm);
        let stride = 32u64.max(1 << self.info.l2_line_log2());
        let mut reply = 0u64;
        let mut ok = valid;
        if let Some(vm) =
            vm_id.and_then(|v| core.files.get_mut(&file).and_then(|f| f.vms.get_mut(&v)))
        {
            let tag = &self.dev.tag;
            let (pt, slot_as, bits, krange) = (&mut vm.pt, vm.as_slot, vm.va_bits, &mut vm.krange);
            let retired = &mut vm.retired;
            match vm.heaps.as_mut() {
                Some(pool) if addr >= pool.pool.va => {
                    let idx = ((addr - pool.pool.va) / stride) as usize;
                    match pool.heaps.get_mut(idx).and_then(Option::as_mut) {
                        Some(heap) if valid => {
                            let in_flight = vt_start - frag_end;
                            if in_flight <= heap.target_in_flight
                                && (heap.chunks.len() as u32) < heap.max_chunks
                                && let Ok(k) = mem::kbo(
                                    *self,
                                    tag,
                                    pt,
                                    slot_as,
                                    bits,
                                    krange,
                                    heap.chunk_size,
                                    VM_CACHED,
                                    retired,
                                )
                            {
                                reply = k.va | heap.chunk_size >> 12;
                                heap.chunks.push(k);
                            }
                        }
                        _ => ok = false,
                    }
                }
                _ => ok = false,
            }
        }
        if !ok {
            self.log(format_args!(
                "CSG {slot} stream {j}: bad tiler out-of-memory report"
            ));
            if let Some(g) = core.files.get_mut(&file).and_then(|f| f.groups.get_mut(&h)) {
                fail_queues(g, 1 << j);
            }
            self.wake_all();
            return;
        }
        let Some(fw) = core.fw.as_ref() else {
            return;
        };
        let sh = shared(fw);
        csf::write_u64(&sh, c.input + csf::CS_HEAP_START, reply);
        csf::write_u64(&sh, c.input + csf::CS_HEAP_END, reply);
        csf::ack_events(
            &sh,
            c.input + csf::CS_REQ,
            c.output + csf::CS_ACK,
            csf::CS_TILER_OOM,
        );
        csf::toggle(
            &sh,
            b.input + csf::CSG_DB_REQ,
            b.output + csf::CSG_DB_ACK,
            1 << j,
        );
        csf::ring_group(&sh, &iface, slot);
        crate::mcu::ring(self.gpu);
    }

    /// The faulting slots' hardware half (04 §4.9.1 steps 1 to 6), without the core lock: the
    /// fault logged, then the slot switched to "unmapped", so every access of the work on it
    /// faults and the work stops. The slot stays the VM's.
    pub(crate) fn stop_faulted(&self, bits: u32) {
        for slot in 0..16usize {
            if bits & 1 << slot == 0 {
                continue;
            }
            let st = self.gpu.read32(mmu::as_reg(slot, mmu::AS_FAULTSTATUS));
            let addr = self.gpu.read64(mmu::as_reg(slot, mmu::AS_FAULTADDRESS));
            self.log(format_args!(
                "MMU fault on address space {slot}: status {st:#x} at {addr:#x}"
            ));
            if slot != 0 {
                let _ = mmu::disable(self.gpu, &mut Spin, slot);
            }
        }
    }

    /// The faults' bookkeeping: the VM on each slot marked faulted, and every queue of its groups
    /// fatal (04 §4.9.2: no specific fault reported is assumed).
    pub(crate) fn mmu_events(&self, core: &mut Core, bits: u32) {
        for slot in 1..16usize {
            if bits & 1 << slot == 0 {
                continue;
            }
            if let Some((file, vm)) = core.as_slots.get(slot).copied().flatten()
                && let Some(f) = core.files.get_mut(&file)
            {
                if let Some(v) = f.vms.get_mut(&vm) {
                    v.faulted = true;
                }
                for g in f.groups.values_mut().filter(|g| g.vm == vm) {
                    fail_queues(g, u32::MAX);
                }
            }
        }
        self.wake_all();
    }
}

/// Marks the queues of `mask` fatal and completes every job they were given, with an error
/// status: a job that cannot finish still signals its fence, so no waiter is left waiting on a
/// dead context (07 §7.10: the jobs of a faulted group fail).
fn fail_queues(g: &mut Group, mask: u32) {
    let mask = mask & ((1u32 << g.queues.len()) - 1);
    g.fatal_queues |= mask;
    finish_queues(g, mask);
}

/// Every job of the queues in `mask` finished, with an error status.
fn finish_queues(g: &Group, mask: u32) {
    for (k, q) in g.queues.iter().enumerate() {
        if mask & 1 << k != 0 {
            g.syncs.mem.write_at::<u32>(16 * k + 8, u32::MAX);
            g.syncs.mem.write_at::<u64>(16 * k, q.seq);
        }
    }
}

/// What `g`, which is resident, is chosen to run by.
fn rank(g: &Group) -> Rank {
    Rank {
        user: g.priority,
        csg: g.csg_priority,
    }
}

/// What the firmware is told of `g` for a CSG slot.
fn config(g: &Group, priority: u8, as_slot: u32) -> csf::Group {
    csf::Group {
        compute: g.compute,
        fragment: g.fragment,
        tiler: (g.tiler & 0xFFFF_FFFF) as u32,
        max_compute: g.max[0],
        max_fragment: g.max[1],
        max_tiler: g.max[2],
        priority,
        as_slot,
        suspend: g.suspend.va,
        protm_suspend: g.protm.va,
    }
}

/// Whether `g` may go on running.
fn sound(g: &Group) -> bool {
    g.state != GState::Terminated && !g.timedout && g.fatal_queues == 0
}

/// Whether `g` has a job in flight that can still finish.
fn has_work(g: &Group) -> bool {
    g.active && !g.timedout && !group_idle(g)
}

/// Whether a job of `g` has not finished.
fn in_flight(g: &Group) -> bool {
    g.queues
        .iter()
        .enumerate()
        .any(|(k, q)| g.syncs.mem.read_at::<u64>(16 * k) < q.seq)
}

/// Whether nothing of `g` is in flight: every ring is read to its end and every job's sync object
/// has reached its number (07 §7.7.2's idle, for a group the firmware is not running). What a
/// failed queue left in its ring does not run.
fn group_idle(g: &Group) -> bool {
    g.queues.iter().enumerate().all(|(k, q)| {
        g.fatal_queues & 1 << k != 0
            || q.io.mem.read_at::<u64>(0x1000) == q.insert
                && g.syncs.mem.read_at::<u64>(16 * k) >= q.seq
    })
}

/// The CSG priority (0 to 15, 15 highest) for a group of userspace priority `user` (0 low to 3
/// realtime), when `taken` has a bit for each priority a resident group holds. The firmware
/// arbitrates by it, and two resident groups must not share one (07 §7.5): the group takes the
/// highest free value in its band of four (`4 * user` to `4 * user + 3`), else the highest free
/// one below the band, else the lowest free one above it.
fn pick_csg_priority(taken: u16, user: u8) -> u8 {
    let top = 4 * user.min(3) + 3;
    (0..=top)
        .rev()
        .chain(top + 1..16)
        .find(|&p| taken & 1 << p == 0)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::pick_csg_priority;

    #[test]
    fn a_group_takes_the_top_of_its_band() {
        assert_eq!(pick_csg_priority(0, 0), 3);
        assert_eq!(pick_csg_priority(0, 1), 7);
        assert_eq!(pick_csg_priority(0, 3), 15);
    }

    #[test]
    fn groups_of_one_priority_get_distinct_values_in_arrival_order() {
        let mut taken = 0u16;
        let mut got = alloc::vec::Vec::new();
        for _ in 0..8 {
            let p = pick_csg_priority(taken, 1);
            taken |= 1 << p;
            got.push(p);
        }
        // The band's four, then below it, then (below exhausted) above it.
        assert_eq!(got, [7, 6, 5, 4, 3, 2, 1, 0]);
    }

    #[test]
    fn a_higher_priority_stays_above_the_lower_ones() {
        let low = pick_csg_priority(0, 0);
        let taken = 1u16 << low;
        let realtime = pick_csg_priority(taken, 3);
        assert!(realtime > low);
        // A full band overflows to the lowest free value above it, never below its own.
        let all_low = 0b1111u16;
        assert_eq!(pick_csg_priority(all_low, 0), 4);
    }
}
