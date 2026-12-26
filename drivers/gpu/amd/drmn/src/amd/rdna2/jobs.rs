// SPDX-License-Identifier: BSD-2-Clause
//! RDNA2's half of the render interface ([`crate::amd::render`], stages R4.5
//! to R4.7 of docs/graphics/radeon.md , specification 09): four-level page tables
//! in video memory for each client (a VMID of its own), and a job's frame on
//! the graphics ring, a compute queue or the system DMA engine. On this APU
//! the "video memory" is carved from system memory, so most buffers are
//! system pages the GPU reaches through snooped entries.

use alloc::sync::Arc;

use abi::errno::Errno;
use amdgpu::info::Device;
use amdgpu::rdna2::part::Part;
use amdgpu::rdna2::pm4::Packets;
use amdgpu::rdna2::vm::{Error, Flags, MemoryType, Space, Tables};
use core::sync::atomic::{AtomicU32, Ordering};
use vgapci::Aperture;

use super::gcring::{Gfx, Sdma, VramTables, tables_written};
use super::{Amd, GFX_STARTING, gart};
use crate::amd::render::{
    COMPUTE_QUEUES, Chip, ENGINES, Engine, Held, Job, Range, Submitted, Switches, VA_MAX,
    VideoWork, compute_handle,
};
use crate::amd::vram::{VideoMemory, VramPool};

/// Where clients' part of video memory is, as offsets: around the driver's
/// own areas, which every chip has at the same places (128 to 201 MiB).
pub(crate) struct Layout {
    /// The first of the page-table pools: one a VMID, VMIDs 1 to 7 (06
    /// section 5), and a pool's size.
    pub(crate) tables: u64,
    pub(crate) pool: u64,
    /// Buffers in the window the processor has onto video memory (256 MiB).
    pub(crate) near: &'static [core::ops::Range<u64>],
}

/// Where a card's surfaces for the display end: the console's and the two that
/// frames of system memory are copied to, of 2560x1440 at the most.
pub(super) const SURFACES_END: u64 = 48 << 20;

/// What is left of the window for the Radeon 610M; its trusted memory zone is
/// at 480 MiB, past it.
const RAPHAEL: Layout = Layout {
    tables: 176 << 20,
    pool: 1 << 20,
    near: core::slice::from_ref(&(224 << 20..256 << 20)),
};

/// A card has much more to map, and its buffers are in video memory. The
/// console's picture and the two surfaces for copies are before all this
/// ([`SURFACES_END`]).
const NAVI22: Layout = Layout {
    tables: SURFACES_END,
    pool: 8 << 20,
    near: &[
        104 << 20..128 << 20,
        184 << 20..192 << 20,
        204 << 20..256 << 20,
    ],
};

pub(crate) const fn layout(part: Part) -> &'static Layout {
    match part {
        Part::Raphael => &RAPHAEL,
        Part::Navi22 => &NAVI22,
    }
}

/// What a card keeps at the end of its memory: the results of the memory's
/// training, and the discovery table.
const KEPT_AT_END: u64 = 32 << 20;

/// The memory for buffers, of a chip with `bytes` of video memory.
pub(super) fn buffers(part: Part, bytes: u64) -> VideoMemory {
    let near = VramPool::of(layout(part).near);
    match part {
        Part::Raphael => VideoMemory::near_only(near),
        Part::Navi22 => VideoMemory {
            near,
            // Around the trusted memory zone.
            far: VramPool::of(&[
                256 << 20..super::psp::TMR_AT,
                512 << 20..bytes.saturating_sub(KEPT_AT_END).max(512 << 20),
            ]),
        },
    }
}
/// How long a submission waits for room in the ring.
const RING_WAIT_MS: u32 = 200;
/// `AMDGPU_VM_PAGE_*` of a mapping.
const VM_READABLE: u32 = 1 << 1;
const VM_WRITEABLE: u32 = 1 << 2;
const VM_EXECUTABLE: u32 = 1 << 3;
/// The start of the top 4 MiB of the address space, which the device
/// information leaves to the kernel.
const KERNEL_VA: u64 = VA_MAX - (4 << 20);
/// The top 1 MiB of it: the pages of small buffers the kernel writes for a
/// job (the packet that writes a client's fence word), mapped from video
/// memory. The engine writes a client's fence word with the job's own address
/// space, so the packet runs from a buffer there, not in the ring (whose
/// packets use the kernel's).
const FENCE_IB_VA: u64 = VA_MAX - (1 << 20);
/// Pages of those a file has: a set for each engine (a job's page in its set
/// is its number modulo `FENCE_IB_SLOTS`).
const FENCE_IB_PAGES: u64 = 160;
const FENCE_IB_SLOTS: u64 = 16;
const FENCE_IB_SLOTS_U32: u32 = 16;
// The fence words' buffers come first, then the fence packet pages, inside
// the top 4 MiB the device information leaves to the kernel; a file's fence
// pages fit in its share of video memory and in the mapped range.
const _: () = assert!(KERNEL_VA < FENCE_IB_VA);
const _: () = assert!(FENCE_IB_VA + (1 << 20) == VA_MAX);
const _: () = assert!(KERNEL_VA + (4 << 20) == VA_MAX);
const _: () = assert!(FENCE_IB_PAGES * 4096 <= FENCE_IB_FILE_BYTES);
const _: () = assert!(FENCE_IB_PAGES * 4096 <= 1 << 20);
/// Where they are in video memory: 1 MiB for each file, from here.
pub(crate) const FENCE_IB_AT: u64 = 192 << 20;
/// What each file takes of it.
pub(crate) const FENCE_IB_FILE_BYTES: u64 = 1 << 20;

/// `HDP_READ_CACHE_INVALIDATE`, a dword index: a job on a card ends with it, so
/// that the processor reads what the job wrote to video memory.
const READ_CACHE: u32 = 0xff1;

/// The jobs there were.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    /// The last job's sequence number.
    seq: AtomicU32,
    /// The same for the DMA engine's jobs.
    dma_seq: AtomicU32,
    /// And the compute rings'.
    comp_seq: [AtomicU32; COMPUTE_QUEUES],
    /// The context of the last job (a job from another one loads the
    /// context's state).
    last_ctx: AtomicU32,
    switches: Switches,
}

/// A client's address space.
pub(crate) struct ClientSpace {
    /// Which pool (and VMID `slot + 1`).
    slot: usize,
    space: Space<VramTables>,
    /// Where the next buffer the kernel maps for itself (a fence word) goes,
    /// in the top 4 MiB the device information reserves.
    kernel_next: u64,
}

/// What a job needs of it: its slot, and the root table's address.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    slot: usize,
    root: u64,
}

/// The graphics block's rings, and the DMA engine's.
pub(super) type Rings = (Option<Gfx>, Option<Sdma>);

/// Which set of fence-packet pages the engine's jobs use.
fn page_set(engine: Engine) -> u64 {
    match engine {
        Engine::Gfx => 0,
        Engine::Dma(_) => 1,
        Engine::Compute(r) => 2 + u64::from(r),
    }
}

/// The page-table flags of a mapping request's `AMDGPU_VM_PAGE_*` bits: every
/// buffer is system memory, snooped.
fn gpu_flags(request: u32) -> Flags {
    Flags {
        readable: request & VM_READABLE != 0,
        writeable: request & VM_WRITEABLE != 0,
        executable: request & VM_EXECUTABLE != 0,
        system: true,
        snooped: true,
        memory_type: memory_type(request),
    }
}

/// The memory type a map request names (bits 8:5: the client's choice, 05
/// section "MTYPE on GC 10.3"). What it does not name, or names with no
/// encoding here, is non-coherent.
fn memory_type(request: u32) -> MemoryType {
    match (request >> 5) & 0xf {
        2 => MemoryType::Wc,
        3 => MemoryType::Cc,
        4 => MemoryType::Uc,
        _ => MemoryType::Nc,
    }
}

/// The address as the engine's packets carry it: the high half of the 48-bit
/// space (bit 47 set) has the top 16 bits set too; the hardware refuses an
/// address that does not repeat bit 47 there.
fn extended(va: u64) -> u64 {
    if va & (1 << 47) != 0 {
        va | (0xffff << 48)
    } else {
        va
    }
}

/// Why a ring took no job.
fn held(e: Errno) -> Held {
    if e == Errno::EAGAIN {
        Held::Full
    } else {
        Held::Failed(e)
    }
}

fn mapping_error(e: Error) -> Errno {
    match e {
        Error::Busy => Errno::EBUSY,
        Error::NoMemory => Errno::ENOMEM,
        Error::Range => Errno::EINVAL,
    }
}

/// The last job that `engine` finished, by the fence word it writes; `None`
/// if it is not there.
fn finished_on(
    gpu: &Arc<Aperture>,
    gfx: Option<&Gfx>,
    sdma: Option<&Sdma>,
    engine: Engine,
) -> Option<u32> {
    match engine {
        Engine::Gfx => gfx.map(|g| g.finished(gpu)),
        Engine::Dma(0) => sdma.map(|d| d.finished(gpu)),
        Engine::Dma(_) => None,
        Engine::Compute(q) => gfx
            .filter(|g| usize::from(q) < g.compute_rings())
            .map(|g| g.compute_finished(gpu, usize::from(q))),
    }
}

impl Amd {
    /// Whether the rings are there to put a job on, looked at with the lock of
    /// the job's held: whoever takes them away says so first. A job waits for
    /// a chip that is being built again.
    fn takes_jobs(&self) -> Result<(), Held> {
        if self.gfx_state.load(Ordering::Acquire) == GFX_STARTING {
            Err(Held::Later)
        } else {
            Ok(())
        }
    }

    /// Goes in to a card's memory, for work of the engines. It waits for a chip
    /// that is being reset, and not for one that did not come back.
    fn go_in(&self) -> Result<crate::amd::gate::Pass<'_>, Held> {
        self.window
            .enter()
            .ok_or_else(|| match self.gfx_state.load(Ordering::Acquire) {
                super::GFX_FAILED => Held::Failed(Errno::ENXIO),
                _ => Held::Later,
            })
    }

    /// Takes the rings away for a reset of the chip, with [`GFX_STARTING`]
    /// set: no job is put on them any more. What was on them, and the last job
    /// that each engine finished.
    pub(super) fn take_rings(&self, gpu: &Arc<Aperture>) -> (Rings, [u32; ENGINES]) {
        let rings = (self.gfx.lock().take(), self.sdma.lock().take());
        let mut finished = [0; ENGINES];
        for engine in Engine::all() {
            // One that is not there has nothing left to finish.
            finished[engine.index()] = finished_on(gpu, rings.0.as_ref(), rings.1.as_ref(), engine)
                .unwrap_or_else(|| self.last(engine));
        }
        (rings, finished)
    }

    /// Has new rings, which no one can put a job on yet, go on from the
    /// numbers of the jobs there were: those count as finished.
    pub(super) fn go_on(&self, gpu: &Arc<Aperture>, gfx: &Gfx) {
        gfx.complete_gfx(gpu, self.last(Engine::Gfx));
        for q in (0..=u8::MAX).take(COMPUTE_QUEUES) {
            gfx.complete_compute(gpu, usize::from(q), self.last(Engine::Compute(q)));
        }
        // The engines are in no address space, and have no context's state.
        self.jobs.switches.clear();
        self.jobs.last_ctx.store(0, Ordering::Release);
    }

    /// Whether it is a card, with memory of its own.
    fn is_navi(&self) -> bool {
        self.gpu()
            .is_ok_and(|gpu| super::part(&gpu) == Part::Navi22)
    }

    /// Puts work of the driver's own on the DMA engine, after the jobs there,
    /// in the driver's address space.
    fn own_work(
        &self,
        fill: impl FnOnce(&mut amdgpu::rdna2::sdma::Packets),
    ) -> Result<(Engine, u32), Held> {
        let gpu = self.gpu().map_err(Held::Failed)?;
        let _inside = self.go_in()?;
        tables_written(&gpu);
        let mut g = self.sdma_lock();
        self.takes_jobs()?;
        let sdma = g.as_mut().ok_or(Held::Failed(Errno::ENXIO))?;
        let last = self.jobs.dma_seq.load(Ordering::Acquire);
        let seq = last.wrapping_add(1).max(1);
        let mut p = amdgpu::rdna2::sdma::Packets::new();
        p.poll_mem(sdma.seq_address(), last, 0xffff_ffff, 4, 0xfff);
        fill(&mut p);
        p.srbm_write(READ_CACHE, 1);
        p.fence(sdma.seq_address(), seq);
        p.trap(0);
        sdma.run(&gpu, &p.0, RING_WAIT_MS).map_err(held)?;
        self.jobs.dma_seq.store(seq, Ordering::Release);
        Ok((Engine::Dma(0), seq))
    }

    fn submit_graphics(
        &self,
        gpu: &Arc<Aperture>,
        job: &Job<'_, Place>,
    ) -> Result<Submitted, Held> {
        let (vmid, slot, root) = named(job);
        let mut g = self.gfx_lock();
        self.takes_jobs()?;
        let gfx = g.as_mut().ok_or(Held::Failed(Errno::ENXIO))?;
        let seq = self.jobs.seq.load(Ordering::Acquire).wrapping_add(1).max(1);
        // The page for this job's fence packet is free once the job that
        // used it before has finished.
        let page = page_set(job.engine) * FENCE_IB_SLOTS + u64::from(seq) % FENCE_IB_SLOTS;
        let before = seq.wrapping_sub(FENCE_IB_SLOTS_U32);
        if job.tell.is_some() && gfx.finished(gpu).wrapping_sub(before) >= 0x8000_0000 {
            return Err(Held::Later);
        }
        // The reference's frame (06 section 10.4): the previous job's
        // fence, the address space, the state loads (all of them when the
        // context changed), the frame, its fences, the switch.
        let mut p = Packets::new();
        p.wait_mem(
            3,
            gfx.seq_address(),
            self.jobs.seq.load(Ordering::Acquire),
            0xffff_ffff,
            4,
            true,
        );
        let flush = self.jobs.switches.needed(job.engine, vmid, job.epoch);
        if flush {
            tables_written(gpu);
            p.0.extend(amdgpu::rdna2::gmc::ring_vm_flush(vmid, root, false, 0).0);
        } else {
            // The flush ends with this; a job without one needs it
            // too. Without it a second client starting beside a
            // running one usually hung the ring (X870E).
            p.pfp_sync_me();
        }
        let switched = self.jobs.last_ctx.load(Ordering::Acquire) != job.context;
        p.context_control(if switched { 0x0101_8003 } else { 0 });
        p.frame_control(false);
        for ib in job.commands {
            p.indirect_buffer(extended(ib.va_start), ib.ib_bytes / 4, vmid, false);
        }
        p.frame_control(true);
        if super::part(gpu) == Part::Navi22 {
            p.write_data_reg(READ_CACHE, 1);
        }
        if let Some(va) = job.tell {
            let mut f = Packets::new();
            f.fence(extended(va), u64::from(seq), true, false);
            let off = FENCE_IB_AT + slot as u64 * FENCE_IB_FILE_BYTES + page * 4096;
            for (i, d) in f.0.iter().enumerate() {
                gpu.vram_write32(usize::try_from(off).unwrap_or(0) + 4 * i, *d);
            }
            // No read back here: the ring's flush after its packets
            // (a read across the bus) completes these writes too.
            p.indirect_buffer(
                extended(FENCE_IB_VA + page * 4096),
                u32::try_from(f.0.len()).unwrap_or(0),
                vmid,
                false,
            );
        }
        p.fence(gfx.seq_address(), u64::from(seq), false, true);
        p.switch_buffer();
        // The reference pads every commit to 256 dwords.
        p.pad(256);
        gfx.run(gpu, &p.0, RING_WAIT_MS).map_err(held)?;
        self.jobs.seq.store(seq, Ordering::Release);
        self.jobs.last_ctx.store(job.context, Ordering::Release);
        if flush {
            self.jobs.switches.made(job.engine, vmid, job.epoch);
        }
        Ok(Submitted {
            seq,
            switched: flush,
        })
    }

    fn submit_dma(&self, gpu: &Arc<Aperture>, job: &Job<'_, Place>) -> Result<Submitted, Held> {
        let (vmid, slot, root) = named(job);
        let mut g = self.sdma_lock();
        self.takes_jobs()?;
        let sdma = g.as_mut().ok_or(Held::Failed(Errno::ENXIO))?;
        let seq = self
            .jobs
            .dma_seq
            .load(Ordering::Acquire)
            .wrapping_add(1)
            .max(1);
        // The page for this job's fence packets, in the DMA set.
        let page = page_set(job.engine) * FENCE_IB_SLOTS + u64::from(seq) % FENCE_IB_SLOTS;
        let before = seq.wrapping_sub(FENCE_IB_SLOTS_U32);
        if job.tell.is_some() && sdma.finished(gpu).wrapping_sub(before) >= 0x8000_0000 {
            return Err(Held::Later);
        }
        // The frame of 07 section 7.5: the previous job's fence, the
        // address space, the buffers, the fences.
        let start = sdma.position();
        let mut p = amdgpu::rdna2::sdma::Packets::new();
        p.poll_mem(
            sdma.seq_address(),
            self.jobs.dma_seq.load(Ordering::Acquire),
            0xffff_ffff,
            4,
            0xfff,
        );
        let [(lo_reg, hi_reg), _, _] = amdgpu::rdna2::gmc::Hub::Gfx.context_table(vmid as usize);
        p.vm_flush(
            vmid,
            u32::try_from(lo_reg / 4).unwrap_or(0),
            u32::try_from(hi_reg / 4).unwrap_or(0),
            amdgpu::rdna2::vm::pde(root, false),
            amdgpu::rdna2::gmc::invalidate_request(vmid),
            amdgpu::rdna2::sdma::INVALIDATION_ENGINE,
        );
        for ib in job.commands {
            p.pad_for_indirect(start);
            p.indirect(extended(ib.va_start), ib.ib_bytes / 4, vmid);
        }
        if let Some(va) = job.tell {
            // As for the graphics ring: the client's fence word is
            // written by a buffer run in the job's address space.
            let mut f = amdgpu::rdna2::sdma::Packets::new();
            f.fence64(extended(va), u64::from(seq));
            f.pad8();
            let off = FENCE_IB_AT + slot as u64 * FENCE_IB_FILE_BYTES + page * 4096;
            for (i, d) in f.0.iter().enumerate() {
                gpu.vram_write32(usize::try_from(off).unwrap_or(0) + 4 * i, *d);
            }
            // No read back here: the ring's flush after its packets
            // (a read across the bus) completes these writes too.
            p.pad_for_indirect(start);
            p.indirect(
                extended(FENCE_IB_VA + page * 4096),
                u32::try_from(f.0.len()).unwrap_or(0),
                vmid,
            );
        }
        if super::part(gpu) == Part::Navi22 {
            p.srbm_write(READ_CACHE, 1);
        }
        p.fence(sdma.seq_address(), seq);
        p.trap(0);
        sdma.run(gpu, &p.0, RING_WAIT_MS).map_err(held)?;
        self.jobs.dma_seq.store(seq, Ordering::Release);
        Ok(Submitted {
            seq,
            switched: true,
        })
    }

    fn submit_compute(
        &self,
        gpu: &Arc<Aperture>,
        job: &Job<'_, Place>,
        ring: u8,
    ) -> Result<Submitted, Held> {
        let (vmid, slot, root) = named(job);
        let r = usize::from(ring);
        let mut g = self.gfx_lock();
        self.takes_jobs()?;
        let gfx = g.as_mut().ok_or(Held::Failed(Errno::ENXIO))?;
        let last = self.jobs.comp_seq[r].load(Ordering::Acquire);
        let seq = last.wrapping_add(1).max(1);
        let page = page_set(job.engine) * FENCE_IB_SLOTS + u64::from(seq) % FENCE_IB_SLOTS;
        let before = seq.wrapping_sub(FENCE_IB_SLOTS_U32);
        if job.tell.is_some() && gfx.compute_finished(gpu, r).wrapping_sub(before) >= 0x8000_0000 {
            return Err(Held::Later);
        }
        // The graphics frame without its parser-only items (06
        // section 10.4): the previous fence, the address space (on
        // the ring's own invalidation engine), the buffers (with the
        // valid bit), the fences.
        let mut p = Packets::new();
        // Only if the previous job is still running (the processor
        // sees its fence word in a few nanoseconds; the engine polls
        // it across the bus).
        if gfx.compute_finished(gpu, r).wrapping_sub(last) >= 0x8000_0000 {
            p.wait_mem(3, gfx.compute_seq_address(r), last, 0xffff_ffff, 4, false);
        }
        let flush = self.jobs.switches.needed(job.engine, vmid, job.epoch);
        if flush {
            tables_written(gpu);
            p.0.extend(amdgpu::rdna2::gmc::ring_vm_flush_on(vmid, root, false, 4 + r, false).0);
        }
        for ib in job.commands {
            p.indirect_buffer(extended(ib.va_start), ib.ib_bytes / 4, vmid, true);
        }
        if let Some(va) = job.tell {
            let mut f = Packets::new();
            f.fence(extended(va), compute_handle(ring, seq), true, false);
            f.mark_compute();
            let off = FENCE_IB_AT + slot as u64 * FENCE_IB_FILE_BYTES + page * 4096;
            for (i, d) in f.0.iter().enumerate() {
                gpu.vram_write32(usize::try_from(off).unwrap_or(0) + 4 * i, *d);
            }
            // No read back here: the ring's flush after its packets
            // (a read across the bus) completes these writes too.
            p.indirect_buffer(
                extended(FENCE_IB_VA + page * 4096),
                u32::try_from(f.0.len()).unwrap_or(0),
                vmid,
                true,
            );
        }
        if super::part(gpu) == Part::Navi22 {
            p.write_data_reg(READ_CACHE, 1);
        }
        p.fence(gfx.compute_seq_address(r), u64::from(seq), false, true);
        gfx.compute_run(gpu, r, &p.0, RING_WAIT_MS).map_err(held)?;
        self.jobs.comp_seq[r].store(seq, Ordering::Release);
        if flush {
            self.jobs.switches.made(job.engine, vmid, job.epoch);
        }
        Ok(Submitted {
            seq,
            switched: flush,
        })
    }
}

/// The job's VMID, slot and root table.
fn named(job: &Job<'_, Place>) -> (u32, usize, u64) {
    let Place { slot, root } = job.place;
    (u32::try_from(slot).unwrap_or(0) + 1, slot, root)
}

impl ClientSpace {
    /// Writes its page tables again, after a reset that lost them.
    pub(super) fn rewrite(&self) {
        self.space.tables().rewrite();
    }
}

impl Chip for Amd {
    type Space = ClientSpace;
    type Place = Place;
    /// The VMIDs a graphics job may use.
    const SPACES: usize = 7;
    const VA_END: u64 = VA_MAX;
    /// 10 section 1.
    const HANG_NS: u64 = 2_000_000_000;
    fn is_discrete(&self) -> bool {
        self.is_navi()
    }

    fn shows(&self) -> bool {
        self.screen.lock().is_some()
    }

    fn log(&self, args: core::fmt::Arguments<'_>) {
        Amd::log(self, args);
    }

    fn enter(&self) -> Option<impl Sized + '_> {
        self.gate.enter()
    }

    fn ready(&self, s: &sched::Sleepable) -> Result<(), Errno> {
        self.ensure_gfx(s)
    }

    fn offers(&self, engine: Engine) -> bool {
        match engine {
            // Its jobs wait to see whether it comes back.
            Engine::Dma(0) | Engine::Compute(_)
                if self.gfx_state.load(Ordering::Acquire) == GFX_STARTING =>
            {
                true
            }
            Engine::Gfx => true,
            Engine::Dma(n) => n == 0 && self.sdma_ready(),
            Engine::Compute(q) => usize::from(q) < self.compute_rings(),
        }
    }

    fn compute_queues(&self) -> usize {
        self.compute_rings()
    }

    fn last(&self, engine: Engine) -> u32 {
        let seq = match engine {
            Engine::Gfx => &self.jobs.seq,
            Engine::Dma(_) => &self.jobs.dma_seq,
            Engine::Compute(q) => &self.jobs.comp_seq[usize::from(q)],
        };
        seq.load(Ordering::Acquire)
    }

    fn finished(&self, engine: Engine) -> Option<u32> {
        let gpu = self.gpu().ok()?;
        match engine {
            Engine::Dma(_) => finished_on(&gpu, None, self.sdma_lock().as_ref(), engine),
            _ => finished_on(&gpu, self.gfx_lock().as_ref(), None, engine),
        }
    }

    fn reset(&self, engine: Engine) -> (bool, u32) {
        let Ok(gpu) = self.gpu() else {
            return (false, self.last(engine));
        };
        let log = |args: core::fmt::Arguments<'_>| self.log(args);
        // The last job is looked at with the ring's lock held: none is put on
        // it between that and its reset.
        match engine {
            Engine::Gfx => {
                let mut g = self.gfx_lock();
                let last = self.last(engine);
                let back = g.as_mut().is_some_and(|g| {
                    let ok = g.reset_gfx(&gpu, &log).is_ok();
                    g.complete_gfx(&gpu, last);
                    ok
                });
                (back, last)
            }
            Engine::Dma(0) => {
                let mut d = self.sdma_lock();
                let last = self.last(engine);
                let back = d.as_mut().is_some_and(|d| {
                    let ok = d.reset(&gpu, &log).is_ok();
                    d.complete(&gpu, last);
                    ok
                });
                (back, last)
            }
            Engine::Dma(_) => (false, self.last(engine)),
            Engine::Compute(q) => {
                let mut g = self.gfx_lock();
                let last = self.last(engine);
                let back = g.as_mut().is_some_and(|g| {
                    let ok = g.reset_compute(&gpu, usize::from(q), &log).is_ok();
                    g.complete_compute(&gpu, usize::from(q), last);
                    ok
                });
                (back, last)
            }
        }
    }

    fn reset_chip(&self) -> Result<(), Errno> {
        self.chip_reset_trigger()
    }

    fn window(&self) -> Option<impl Sized + '_> {
        self.window.enter()
    }

    fn aperture(&self) -> Result<Arc<Aperture>, Errno> {
        self.gpu()
    }

    fn space(&self, slot: usize) -> Result<ClientSpace, Errno> {
        let phys = self.vram_phys()?;
        let gpu = self.gpu()?;
        let layout = layout(super::part(&gpu));
        let at = layout.tables + slot as u64 * layout.pool;
        let count = usize::try_from(layout.pool / 4096).map_err(|_| Errno::ENOMEM)?;
        let tables = VramTables::new(gpu, Arc::clone(&self.window), phys, at, count);
        let space = if self.is_navi() {
            Space::with_large_entries(tables)
        } else {
            Space::new(tables)
        };
        let mut space = space.map_err(|_| Errno::ENOMEM)?;
        let pages = phys + FENCE_IB_AT + slot as u64 * FENCE_IB_FILE_BYTES;
        let flags = Flags {
            executable: true,
            ..Flags::VRAM_RW
        };
        space
            .map(FENCE_IB_VA, FENCE_IB_PAGES, flags, |n| pages + n * 4096)
            .map_err(|_| Errno::ENOMEM)?;
        Ok(ClientSpace {
            slot,
            space,
            kernel_next: KERNEL_VA,
        })
    }

    fn place(&self, client: &ClientSpace) -> Place {
        let space = &client.space;
        Place {
            slot: client.slot,
            root: space.tables().address(space.root()).0,
        }
    }

    fn map(&self, client: &mut ClientSpace, range: &Range<'_>) -> Result<u64, Errno> {
        let mut flags = gpu_flags(range.flags);
        // Write-combined system memory is read without snooping.
        if range.gem.placement().cache == drm::gem::CacheMode::WriteCombine {
            flags.snooped = false;
        }
        // A buffer in the device's own memory: the engines address it as video
        // memory (the processor's window onto it, taken away and the start of
        // video memory in the GPU's space put in its place).
        let base = if range.gem.is_device() {
            flags.system = false;
            flags.snooped = false;
            let window = self.gpu()?.vram_phys().ok_or(Errno::ENXIO)?;
            Some((self.vram_phys()?, window))
        } else {
            None
        };
        let space = &mut client.space;
        let before = space.fragmented_pages();
        space
            .map(range.va, range.frames.len() as u64, flags, |n| {
                let at = usize::try_from(n)
                    .ok()
                    .and_then(|n| range.frames.get(n))
                    .map_or(0, |p| p.0 * 4096);
                match base {
                    Some((gpu_base, window)) => gpu_base + (at - window),
                    None => at,
                }
            })
            .map_err(mapping_error)?;
        Ok(space.fragmented_pages() - before)
    }

    fn unmap(&self, client: &mut ClientSpace, va: u64, pages: u64) {
        let _ = client.space.unmap(va, pages);
    }

    /// The engine writes the word through the job's own address space, so the
    /// page is mapped there, once, if the client did not map it itself.
    fn tell(
        &self,
        client: &mut ClientSpace,
        _: &Arc<drm::gem::Gem>,
        frame: vm::Pfn,
        known: Option<u64>,
    ) -> Result<(u64, Option<u64>), Errno> {
        if let Some(va) = known {
            return Ok((va, None));
        }
        let va = client.kernel_next;
        if va + 4096 > FENCE_IB_VA {
            return Err(Errno::ENOMEM);
        }
        client
            .space
            .map(va, 1, Flags::SYSTEM_RW, |_| frame.0 * 4096)
            .map_err(|_| Errno::ENOMEM)?;
        client.kernel_next += 4096;
        Ok((va, Some(va)))
    }

    fn submit(&self, job: &Job<'_, Place>) -> Result<Submitted, Held> {
        let gpu = self.gpu().map_err(Held::Failed)?;
        let _inside = self.go_in()?;
        // What the processor wrote to a card's memory, before the job reads it
        // (`amdgpu_ib_schedule`'s flush).
        if super::part(&gpu) == Part::Navi22 {
            tables_written(&gpu);
        }
        match job.engine {
            Engine::Gfx => self.submit_graphics(&gpu, job),
            Engine::Dma(_) => self.submit_dma(&gpu, job),
            Engine::Compute(ring) => self.submit_compute(&gpu, job, ring),
        }
    }

    fn video_work(&self, work: VideoWork) -> Result<(Engine, u32), Held> {
        /// The most a packet does.
        const MOST: usize = 1 << 22;
        let base = super::video_memory(&*self.gpu().map_err(Held::Failed)?);
        let (VideoWork::Clear { bytes, .. } | VideoWork::Copy { bytes, .. }) = work;
        self.own_work(|p| {
            for at in (0..bytes).step_by(MOST) {
                let n = u32::try_from((bytes - at).min(MOST as u64)).unwrap_or(0);
                match work {
                    VideoWork::Clear { to, .. } => p.const_fill(base + to + at, 0, n),
                    VideoWork::Copy { from, to, .. } => {
                        p.copy_linear(base + from + at, base + to + at, n)
                    }
                };
            }
        })
    }

    fn copy_pages(&self) -> usize {
        if self.is_navi() { gart::COPY_PAGES } else { 0 }
    }

    fn copy_out(&self, from: u64, to: &[vm::Pfn]) -> Result<(Engine, u32), Held> {
        let gpu = self.gpu().map_err(Held::Failed)?;
        if to.is_empty() || to.len() > gart::COPY_PAGES {
            return Err(Held::Failed(Errno::EINVAL));
        }
        let _inside = self.go_in()?;
        gart::map_pages(&gpu, gart::COPY, to.iter().map(|f| Some(f.0 * 4096)));
        let bytes = u32::try_from(to.len() * 4096).unwrap_or(0);
        let from = super::video_memory(&gpu) + from;
        self.own_work(|p| {
            p.copy_linear(from, gart::COPY, bytes);
        })
    }

    fn end_copy(&self) {
        // A reset clears them too.
        if let (Ok(gpu), Some(_inside)) = (self.gpu(), self.window.enter()) {
            let none = core::iter::repeat_n(None, gart::COPY_PAGES);
            gart::map_pages(&gpu, gart::COPY, none);
        }
    }

    fn device(&self, vram: u64, visible: u64, gtt: u64) -> Device {
        // The graphics ring always; the others when they started.
        let device = match &*self.found.lock() {
            Some(found) => amdgpu::navi::device::navi22(found, vram, visible, gtt),
            None => Device::raphael(vram, gtt),
        };
        match (self.sdma_ready(), self.compute_rings() > 0) {
            (true, true) => device,
            (true, false) => device.without_compute(),
            (false, true) => device.without_dma(),
            (false, false) => device.graphics_only(),
        }
    }

    fn timestamp(&self) -> u64 {
        // The GPU's counter ticks at 100 MHz: a tick every 10 ns.
        sched::now_ns() / 10
    }

    fn read_register(&self, index: u32) -> Option<u32> {
        use amdgpu::regs::Window;
        let gpu = self.gpu().ok()?;
        Some(super::Bar5(&gpu).read32(usize::try_from(index).ok()? * 4))
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;
    use crate::amd::render::canonical;

    #[test]
    fn a_packets_address_is_the_clients_with_bit_47_repeated() {
        assert_eq!(extended(0x8001_0001_0000), 0xffff_8001_0001_0000);
        assert_eq!(extended(0x1000), 0x1000);
        for va in [
            0x10000u64,
            0x7fff_ffff_f000,
            0x8000_0000_0000,
            0xffff_ffc0_0000,
        ] {
            assert_eq!(canonical(extended(va)), Some(va));
        }
    }

    #[test]
    fn a_mapping_has_the_memory_type_the_client_names() {
        // What Mesa sends for memory the processor and the engines both use.
        assert_eq!(gpu_flags(0x8e).memory_type, MemoryType::Uc);
        assert_eq!(gpu_flags(0xe).memory_type, MemoryType::Nc);
        assert_eq!(memory_type(1 << 5), MemoryType::Nc);
        assert_eq!(memory_type(2 << 5), MemoryType::Wc);
        assert_eq!(memory_type(3 << 5), MemoryType::Cc);
        assert_eq!(memory_type(5 << 5), MemoryType::Nc);
    }

    #[test]
    fn the_kernels_reserved_top_of_the_address_space_is_ordered() {
        // The reservations are checked where the constants are; what is left
        // to see at run time is that the extended form of the reserved
        // addresses is one the hardware accepts.
        assert!(canonical(extended(KERNEL_VA)).is_some());
        assert!(canonical(extended(FENCE_IB_VA)).is_some());
        assert_eq!(FENCE_IB_PAGES, 10 * FENCE_IB_SLOTS);
    }

    #[test]
    fn each_engine_has_its_own_set_of_fence_pages() {
        let sets: Vec<u64> = [
            Engine::Gfx,
            Engine::Dma(0),
            Engine::Compute(0),
            Engine::Compute(1),
            Engine::Compute(2),
            Engine::Compute(3),
            Engine::Compute(4),
            Engine::Compute(5),
            Engine::Compute(6),
            Engine::Compute(7),
        ]
        .iter()
        .map(|e| page_set(*e))
        .collect();
        assert_eq!(sets, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn mapping_bits_become_page_table_flags() {
        let f = gpu_flags(VM_READABLE | VM_EXECUTABLE);
        assert!(f.readable && !f.writeable && f.executable);
        // Always system memory, snooped.
        assert!(f.system && f.snooped);
        let none = gpu_flags(0);
        assert!(!none.readable && !none.writeable && !none.executable);
        assert!(gpu_flags(VM_WRITEABLE).writeable);
    }
}
