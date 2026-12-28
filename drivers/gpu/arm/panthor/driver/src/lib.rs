// SPDX-License-Identifier: BSD-2-Clause
//! `panthor`: the Arm Mali GPU with the Command Stream Frontend on the CIX Sky1 (`CIXH5000`, an
//! Immortalis-G720), as the board's FreeBSD names it (`panthor0: <Arm Mali GPU (CIX Sky1)>`).
//!
//! Brought up in stages (docs/graphics/panthor.md ). Attach switches the GPU on, in the order the
//! platform description gives (panthor specification 11 §11.5): the power domain, the clocks,
//! `GPUP`'s power resource, the `gpu_reset` pulse, and then the RCSU's Q-channel clock gating. It
//! resets the GPU (03 §3.3) and identifies it (03 §3.1) with the RCSU's core fuses applied
//! (11 §11.6).
//!
//! The GPU has power only while it has work ([`bus::powered`], docs/drivers/model.md §8.5). Its
//! registers are in a [`Gate`], and [`Hw`], which the work is done through, takes a hold to make.
//! Idle for [`IDLE`], the groups are suspended into memory, the firmware is stopped, and the
//! supplies go; the next request brings them back.
//!
//! The microcontroller's boot ([`mcu`]) runs on the driver's thread when `dev.panthor.N.mcu_boot`
//! is set to 1, never at attach (as `drmn`'s stages: one that stops the machine cannot keep the
//! installed kernel from booting). `dev.panthor.N.mcu` reports where it is.
//!
//! Each step is logged before it runs, so a boot that stops names the step.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod mcu;
mod mem;
mod render;
mod uapi;
mod work;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use abi::errno::Errno;
use bus::powered::{On, Phase, Powered, Runtime, Stay};
use bus::provider::{Micros, PowerDomain, ProviderError};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, IrqLine, MmioGrant, ResourceError,
    StartCx, StopCx, StopReason,
};
use devtree::ids::AcpiId;
use irq::Filter;
use panthor::id::Info;
use panthor::{Delay, Regs, control, id, sky1};
use regs::Bytes;
use sched::IrqCx;
use sched::lock::{LockClass, Mutex, MutexGuard};
use sched::{Sleepable, Thread, WaitQueue};
use sync::{Once, SpinLock};
use vm::dma::{Coherency, DmaConstraints, DmaTag};

/// The core clock's name in the firmware's tables (`CLKT`).
const CORE_CLOCK: &str = "gpu_clk_core";
/// How long the GPU keeps its power with nothing to do (01 §1.4's autosuspend delay).
const IDLE: Micros = Micros(50_000);
/// The GPU window must hold the MMU's slots and doorbell 0 (02 §2.2).
const GPU_WINDOW_MIN: usize = 0x9_0000;

fn provider(e: ProviderError) -> AttachError {
    AttachError::from(ResourceError::Provider(e))
}

/// A register window.
pub(crate) struct Mmio(MmioGrant<Bytes>);

impl Regs for Mmio {
    fn read32(&self, off: usize) -> u32 {
        self.0.read32(off)
    }
    fn write32(&self, off: usize, v: u32) {
        self.0.write32(off, v);
    }
}

/// What needs the GPU's supplies: its registers, and the RCSU's, which are shared with
/// firmware's `GPUP`. That runs only as a step of the supplies, never beside [`Runtime`]'s two.
pub(crate) struct Gate {
    pub(crate) gpu: Mmio,
    rcsu: MmioGrant<Bytes>,
    /// Set once attach has identified the GPU.
    dev: Once<Weak<Dev>>,
}

impl Runtime for Gate {
    fn resume(&self, s: &Sleepable) -> Result<(), &'static str> {
        // Q-channel clock gating on, the last step of the platform's order (11 §11.5).
        let pgctrl = self.rcsu.read32(sky1::RCSU_PGCTRL);
        self.rcsu.write32(sky1::RCSU_PGCTRL, pgctrl | 1);
        let dev = self.dev.get().and_then(Weak::upgrade);
        if dev.is_none() {
            // The first access to the GPU follows: said before it, as it may not return.
            bus::manager().log(format_args!(
                "panthor: supplies on, RCSU PGCTRL {pgctrl:#x} -> {:#x}; resetting the GPU",
                self.rcsu.read32(sky1::RCSU_PGCTRL)
            ));
        }
        control::soft_reset(&self.gpu, &mut Spin).map_err(|_| "GPU soft reset failed")?;
        match &dev {
            Some(d) => Hw {
                gpu: &self.gpu,
                dev: d,
            }
            .resume(s),
            None => Ok(()),
        }
    }

    fn suspend(&self, s: &Sleepable) -> Result<(), Stay> {
        match self.dev.get().and_then(Weak::upgrade) {
            Some(d) => Hw {
                gpu: &self.gpu,
                dev: &d,
            }
            .suspend(s),
            None => Ok(()),
        }
    }
}

/// The GPU while it has power: its registers beside the driver's state.
#[derive(Clone, Copy)]
pub(crate) struct Hw<'a> {
    pub(crate) gpu: &'a Mmio,
    pub(crate) dev: &'a Arc<Dev>,
}

impl core::ops::Deref for Hw<'_> {
    type Target = Dev;
    fn deref(&self) -> &Dev {
        self.dev
    }
}

/// Busy-waits (these are microseconds).
struct Spin;

impl Delay for Spin {
    fn delay_us(&mut self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// What the attached GPU, its thread, its interrupts and its card share.
pub(crate) struct Dev {
    unit: u32,
    power: Arc<Powered<Gate>>,
    /// How often the GPU was switched off for want of work.
    slept: AtomicU64,
    pub(crate) tag: DmaTag,
    pub(crate) info: Info,
    core_hz: u64,
    /// The system counter's rate, which the GPU's timestamp counts at (measured at attach).
    pub(crate) timer_hz: u64,
    /// A boot asked for, not yet run; files closed, not yet cleaned up; the thread's exit.
    requested: AtomicBool,
    closed: SpinLock<Vec<u64>>,
    exit: AtomicBool,
    /// The driver has stopped and the GPU is shut down. Set under the core lock; nothing starts
    /// hardware work after it.
    gone: AtomicBool,
    queue: WaitQueue,
    /// When the thread is to look for jobs that have run for too long; 0 with none in flight.
    /// Written under the core lock.
    deadline: AtomicU64,
    /// When the groups' turn on the GPU ends; 0 while no two have work. Written under the core
    /// lock.
    pub(crate) tick: AtomicU64,
    /// The firmware and the GPU's work.
    pub(crate) core: Mutex<work::Core>,
    /// Why the firmware did not boot, once it failed; what `dev.panthor.N.mcu` says.
    boot_failed: SpinLock<Option<&'static str>>,
    status: SpinLock<String>,
    /// The GPU could not be stopped, not even by a reset. It keeps its power: it may be in the
    /// middle of an access.
    stuck: AtomicBool,
    /// Why the firmware is taken for dead, until [`Hw::recover`] has seen to it.
    hung: SpinLock<Option<&'static str>>,
    /// How often it was, and the GPU reset for it.
    resets: AtomicU64,
    /// Held while pending interrupt bits are read, cleared and acted on without the core lock, and
    /// across a reset, whose poll for the firmware's signal reads the same bits. Taken alone, or
    /// inside the core lock.
    events: Mutex<()>,
    /// Woken when jobs may have finished; and the waiters that asked to be told.
    pub(crate) done: WaitQueue,
    pub(crate) wakers: SpinLock<Vec<Arc<dyn vfs::event::Wake>>>,
    /// The MMU fault bits the interrupt thread unmasks when it is done.
    pub(crate) mmu_mask: AtomicU32,
    /// The page userspace maps for the flush ID.
    pub(crate) flush_page: Once<Arc<vm::object::Object>>,
}

static CORE_LOCK: LockClass = LockClass::new("panthor core", 410);
static EVENTS_LOCK: LockClass = LockClass::new("panthor events", 420);

/// The GPU-control events the interrupt takes (03 §3.8.4, without the cache-flush completion,
/// which the flushes poll for).
const GPU_EVENTS: u32 = GPU_FAULTS | panthor::regs::INT_MCU_STATUS_CHANGED;
const GPU_FAULTS: u32 = panthor::regs::INT_FAULT | panthor::regs::INT_PROTM_FAULT;

impl Dev {
    pub(crate) fn log(&self, args: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("panthor{}: {args}", self.unit));
    }

    fn status(&self) -> String {
        if let Some(why) = *self.boot_failed.lock() {
            return alloc::format!("MCU boot failed: {why}");
        }
        self.status.lock().clone()
    }

    /// The core lock for a request from the card: `ENODEV` once the driver has stopped, so a
    /// request that was past the card's check does no work.
    pub(crate) fn live(&self, s: &Sleepable) -> Result<MutexGuard<'_, work::Core>, Errno> {
        let core = self.core.lock(s);
        if self.gone() {
            return Err(Errno::ENODEV);
        }
        Ok(core)
    }

    /// A hold on the GPU's power, switching it on if it is off. Before the core lock.
    pub(crate) fn wake(&self, s: &Sleepable) -> Result<On<'_, Gate>, Errno> {
        self.power.hold(s).map_err(|e| {
            if !self.gone() {
                self.log(format_args!("no power: {e:?}"));
            }
            Errno::ENODEV
        })
    }

    /// The GPU, for one who has a hold.
    pub(crate) fn hw<'a>(self: &'a Arc<Self>, on: &'a On<'_, Gate>) -> Hw<'a> {
        Hw {
            gpu: &on.gpu,
            dev: self,
        }
    }

    /// Whether the driver has stopped (the device is detached or the system is shutting down).
    pub(crate) fn gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Boots the firmware if it is not running yet (on the caller's thread: the image is read
    /// from the root file system).
    pub(crate) fn ensure_booted(self: &Arc<Self>, s: &Sleepable) -> Result<(), Errno> {
        if self.gone() || self.boot_failed.lock().is_some() {
            return Err(Errno::ENODEV);
        }
        if self.core.lock(s).fw.is_some() {
            return Ok(());
        }
        // The image first, with no lock held.
        let log = |a: core::fmt::Arguments<'_>| self.log(a);
        let image = mcu::read_image(s, &self.info, &log);
        let on = self.wake(s)?;
        // Another caller may have booted it, or failed to, meanwhile.
        let mut core = self.core.lock(s);
        // The driver may have stopped: `gone` is set under this lock, so no boot starts after.
        if self.gone() {
            return Err(Errno::ENODEV);
        }
        if core.fw.is_some() {
            return Ok(());
        }
        if self.boot_failed.lock().is_some() {
            return Err(Errno::ENODEV);
        }
        let booted = image.map_err(|why| (why, None)).and_then(|image| {
            mcu::boot(s, &on.gpu, &self.tag, &self.info, self.core_hz, image, &log)
        });
        match booted {
            Ok(b) => {
                *self.status.lock() = alloc::format!(
                    "MCU running, interface {}, {} groups, firmware {}",
                    b.iface.version,
                    b.iface.groups,
                    b.git_sha
                );
                core.fw = Some(b);
                // The firmware's events from here on come through the JOB interrupt.
                control::unmask_block(&on.gpu, panthor::regs::JOB_INT, u32::MAX);
                Ok(())
            }
            Err((why, running)) => {
                self.log(format_args!("MCU boot failed: {why}"));
                if let Some(b) = running {
                    self.stuck.store(true, Ordering::Relaxed);
                    core.keep(b);
                }
                *self.boot_failed.lock() = Some(why);
                Err(Errno::ENODEV)
            }
        }
    }

    /// A file closed: its objects go on the driver's thread.
    pub(crate) fn close_file(&self, file: u64) {
        // Once the driver has stopped there is no thread and no GPU: what the file had goes
        // with the device's state, when the last file closes.
        if self.gone() {
            return;
        }
        self.closed.lock().push(file);
        self.queue.wake_all();
    }
}

impl Hw<'_> {
    fn ping(&self, s: &Sleepable) {
        let core = self.core.lock(s);
        if !self.gone() {
            self.answers(&core);
        }
    }

    /// The firmware's liveness (05 §5.8): whether it answers a ping within 100 ms; if not it is
    /// taken for dead. The doorbell is rung again meanwhile, as this firmware can miss one.
    pub(crate) fn answers(&self, core: &work::Core) -> bool {
        let Some(fw) = core.fw.as_ref() else {
            return true;
        };
        let sh = mcu::SharedMem(&fw.sections[fw.shared]);
        panthor::csf::ping(&sh, &fw.iface);
        mcu::ring(self.gpu);
        for n in 0..10_000 {
            if panthor::csf::acked(&sh, &fw.iface, panthor::csf::REQ_PING) {
                return true;
            }
            if n % 1000 == 999 {
                mcu::ring(self.gpu);
            }
            bus::manager().delay_us(10);
        }
        self.hang("it did not answer a ping");
        false
    }

    /// The microcontroller's status changed: from running to anything else, with nobody stopping
    /// it (that is done under the core lock), means the firmware is dead.
    fn mcu_changed(&self, core: &work::Core) {
        let running = core.fw.is_some() && self.boot_failed.lock().is_none() && !self.gone();
        if running && self.gpu.read32(panthor::regs::MCU_STATUS) != panthor::regs::MCU_ENABLED {
            self.hang("its microcontroller stopped");
        }
    }

    /// Brings the GPU back when its firmware is taken for dead ([`Dev::hang`]), in the order
    /// 05 §5.7.3 gives. The GPU is stopped before any job is failed, as until then it may still
    /// write what the job was to write. The groups that were on the firmware are lost, and say so
    /// (07 §7.11); those suspended in memory go on. Whether the GPU has let go of the memory of
    /// what was running.
    pub(crate) fn recover(&self, core: &mut work::Core, s: &Sleepable) -> bool {
        let Some(why) = self.hung.lock().take() else {
            return !self.stuck.load(Ordering::Relaxed);
        };
        let Some(fw) = core.fw.as_ref() else {
            return true;
        };
        if self.gone() || self.boot_failed.lock().is_some() {
            return !self.stuck.load(Ordering::Relaxed);
        }
        self.log(format_args!(
            "the firmware hung: {why} (MCU_STATUS {}, halt status {:#x}); resetting the GPU",
            self.gpu.read32(panthor::regs::MCU_STATUS),
            panthor::csf::halt_status(&mcu::SharedMem(&fw.sections[fw.shared]), &fw.iface)
        ));
        let events = self.events.lock(s);
        self.resets.fetch_add(1, Ordering::AcqRel);
        for block in BLOCKS {
            control::mask_block(self.gpu, block);
        }
        // What suspended groups left in the caches goes with the reset, unless it is written now.
        let kept = control::flush(self.gpu, &mut Spin, control::Flush::SUSPEND).is_ok();
        self.gpu.write32(panthor::regs::MCU_CONTROL, 0);
        if control::soft_reset(self.gpu, &mut Spin).is_err() {
            self.abandon(core, "it did not reset");
            return false;
        }
        // What was pending is of address spaces and groups that are gone.
        for block in BLOCKS {
            self.gpu.write32(block + panthor::regs::INT_CLEAR, u32::MAX);
        }
        let lost = self.unseat(core, kept);
        let log = |a: core::fmt::Arguments<'_>| self.log(a);
        let again = match &core.fw {
            Some(fw) => fw
                .restart(s, self.gpu, &self.info, self.core_hz, &log)
                .map_err(|why| (why, fw.stop(s, self.gpu, &log))),
            None => Ok(()),
        };
        drop(events);
        match again {
            Ok(()) => {
                control::unmask_block(self.gpu, panthor::regs::JOB_INT, u32::MAX);
                control::unmask_block(self.gpu, panthor::regs::GPU_INT, GPU_EVENTS);
                self.log(format_args!("the firmware is back; {lost} group(s) lost"));
                self.wake_all();
                true
            }
            Err((why, true)) => {
                self.lost(core, why);
                true
            }
            Err((why, false)) => {
                self.abandon(core, why);
                false
            }
        }
    }

    /// The GPU has its supplies again and has been reset: the firmware, and the interrupts.
    fn resume(&self, s: &Sleepable) -> Result<(), &'static str> {
        let mut core = self.core.lock(s);
        if self.gone() {
            return Ok(());
        }
        let log = |a: core::fmt::Arguments<'_>| self.log(a);
        // Firmware that failed once is not tried again.
        if let Some(fw) = &core.fw
            && self.boot_failed.lock().is_none()
        {
            if let Err(why) = fw.restart(s, self.gpu, &self.info, self.core_hz, &log) {
                // Unusable from here on (05 §5.7.3).
                if fw.stop(s, self.gpu, &log) {
                    self.lost(&mut core, why);
                } else {
                    // Its supplies stay up, as it may be in the middle of an access.
                    self.abandon(&mut core, why);
                    return Ok(());
                }
                return Err(why);
            }
            control::unmask_block(self.gpu, panthor::regs::JOB_INT, u32::MAX);
        }
        control::unmask_block(self.gpu, panthor::regs::GPU_INT, GPU_EVENTS);
        Ok(())
    }

    /// Everything the GPU has goes to memory, before its supplies do, unless a job is in flight
    /// (05 §5.7.3's order).
    fn suspend(&self, s: &Sleepable) -> Result<(), Stay> {
        let mut core = self.core.lock(s);
        // Dead firmware is the thread's to see to first.
        if self.stuck.load(Ordering::Relaxed) || self.hung.lock().is_some() || self.busy(&core) {
            return Err(Stay);
        }
        for block in BLOCKS {
            control::mask_block(self.gpu, block);
        }
        let running = core.fw.is_some() && self.boot_failed.lock().is_none();
        if running {
            self.park(&mut core);
        }
        let log = |a: core::fmt::Arguments<'_>| self.log(a);
        let stopped = match &core.fw {
            Some(fw) if running => fw.stop(s, self.gpu, &log),
            _ => control::soft_reset(self.gpu, &mut Spin).is_ok(),
        };
        if !stopped {
            self.abandon(&mut core, "it did not stop");
            return Err(Stay);
        }
        // Whatever did not answer on the way: the next start is from the image.
        *self.hung.lock() = None;
        self.slept.fetch_add(1, Ordering::Relaxed);
        drop(core);
        // An event masked above may have been a job's last.
        self.wake_all();
        Ok(())
    }
}

impl Dev {
    /// The GPU does not work any more: every job fails, and every later request.
    fn lost(&self, core: &mut work::Core, why: &'static str) {
        self.log(format_args!("GPU lost: {why}"));
        *self.boot_failed.lock() = Some(why);
        self.fail_all(core);
        self.wake_all();
    }

    /// As [`Self::lost`], of a GPU that could not be stopped: it may go on writing to whatever it
    /// was given, so none of that is ever freed.
    fn abandon(&self, core: &mut work::Core, why: &'static str) {
        self.stuck.store(true, Ordering::Relaxed);
        self.lost(core, why);
        core.keep_all();
    }

    /// The firmware is taken for dead: the driver's thread resets the GPU ([`Hw::recover`]).
    /// Until then nothing new is started.
    pub(crate) fn hang(&self, why: &'static str) {
        self.hung.lock().get_or_insert(why);
        self.queue.wake_all();
    }

    pub(crate) fn hung(&self) -> bool {
        self.hung.lock().is_some()
    }

    /// Ends the groups with a job that has run for too long, once it is time to look.
    fn check_jobs(self: &Arc<Self>, s: &Sleepable) {
        let now = sched::now_ns();
        let deadline = self.deadline.load(Ordering::Acquire);
        if deadline == 0 || now < deadline {
            return;
        }
        // Mostly there is none, and the GPU may be off: it is not switched on to find out.
        let found = self.overdue(&mut self.core.lock(s), now);
        // Dead firmware ends nothing; the reset takes its groups.
        if found.is_none() || self.hung() {
            return;
        }
        if let Ok(on) = self.wake(s) {
            let mut core = self.core.lock(s);
            if !self.gone() && !self.failed() {
                self.hw(&on).end_overdue(&mut core);
            }
        }
    }

    /// Ends a turn on the GPU, once it is time to.
    fn take_turns(self: &Arc<Self>, s: &Sleepable) {
        let at = self.tick.load(Ordering::Acquire);
        // Dead firmware takes no requests: the turns go on after the reset.
        if at == 0 || sched::now_ns() < at || self.hung() {
            return;
        }
        {
            let mut core = self.core.lock(s);
            if self.gone() || self.failed() || !self.take_stock(&mut core) {
                self.tick.store(0, Ordering::Release);
                return;
            }
        }
        // It is on, as there is work.
        let Ok(on) = self.wake(s) else {
            // Without power nobody takes turns; a submission begins them again.
            let _core = self.core.lock(s);
            self.tick.store(0, Ordering::Release);
            return;
        };
        let mut core = self.core.lock(s);
        if !self.gone() && !self.failed() && !self.hung() {
            self.hw(&on).turns(&mut core, sched::now_ns());
        }
    }

    /// Whether the GPU is lost for good.
    pub(crate) fn failed(&self) -> bool {
        self.boot_failed.lock().is_some()
    }
}

/// How often the firmware is asked whether it is alive.
const PING_NS: u64 = 12_000_000_000;

/// The driver's thread: a requested boot, jobs that do not end, dead firmware, closed files, and
/// the ping.
fn worker(d: &Arc<Dev>, s: &Sleepable) {
    let mut last_ping = sched::now_ns();
    loop {
        let deadline = d.deadline.load(Ordering::Acquire);
        let tick = d.tick.load(Ordering::Acquire);
        let until = [deadline, if d.hung() { 0 } else { tick }]
            .into_iter()
            .filter(|&t| t != 0)
            .fold(last_ping + PING_NS, u64::min);
        let mut stop = || {
            d.requested.load(Ordering::Acquire)
                || d.exit.load(Ordering::Acquire)
                || !d.closed.lock().is_empty()
                || d.hung()
                || d.deadline.load(Ordering::Acquire) != deadline
                || d.tick.load(Ordering::Acquire) != tick
        };
        let left = until.saturating_sub(sched::now_ns()).max(1);
        bus::manager().wait_timeout(s, &d.queue, &mut stop, left);
        if d.exit.load(Ordering::Acquire) || d.gone() {
            return;
        }
        if d.requested.swap(false, Ordering::AcqRel) {
            let _ = d.ensure_booted(s);
        }
        d.take_turns(s);
        d.check_jobs(s);
        if d.hung() {
            match d.wake(s) {
                Ok(on) => {
                    let mut core = d.core.lock(s);
                    d.hw(&on).recover(&mut core, s);
                }
                // Without power nothing hangs, and with it the firmware starts afresh.
                // Under the core lock, for one that has just said so and is about to recover.
                Err(_) => {
                    let _core = d.core.lock(s);
                    *d.hung.lock() = None;
                }
            }
        }
        let closed: Vec<u64> = core::mem::take(&mut *d.closed.lock());
        if !closed.is_empty() {
            // Without power their objects stay until the driver stops.
            if let Ok(on) = d.wake(s) {
                let mut core = d.core.lock(s);
                for f in closed {
                    d.hw(&on).file_closed(&mut core, f, s);
                }
            }
        }
        if sched::now_ns() - last_ping >= PING_NS {
            // Firmware that is not running has nothing to answer.
            if let Some(on) = d.power.try_hold() {
                d.hw(&on).ping(s);
            }
            last_ping = sched::now_ns();
        }
    }
}

/// The interrupt blocks, by line: `_CRS` interrupt 0 is JOB, 1 MMU, 2 GPU (11 §11.4).
const BLOCKS: [usize; 3] = [
    panthor::regs::JOB_INT,
    panthor::regs::MMU_INT,
    panthor::regs::GPU_INT,
];

/// The filter (03 §3.8.2): not ours if the GPU is off or the block has nothing pending; else the
/// block is masked so the level line drops, and the thread runs.
fn irq_filter(p: &Panthor, line: usize, _: &IrqCx) -> Filter {
    let block = BLOCKS[line];
    let Some(on) = p.dev.power.try_hold() else {
        return Filter::Stray;
    };
    if on.gpu.read32(block + panthor::regs::INT_STAT) == 0 {
        return Filter::Stray;
    }
    on.gpu.write32(block + panthor::regs::INT_MASK, 0);
    Filter::Schedule
}

/// The thread: each pending event is cleared before it is handled, then the block unmasked.
fn irq_thread(p: &Panthor, line: usize, s: &Sleepable) {
    // Off since the filter ran: suspending masked the block, and saw to what was pending.
    let Some(on) = p.dev.power.try_hold() else {
        return;
    };
    let d = p.dev.hw(&on);
    let block = BLOCKS[line];
    let enabled = || match line {
        0 => u32::MAX,
        1 => d.mmu_mask.load(Ordering::Acquire),
        _ => GPU_EVENTS,
    };
    loop {
        let events = d.events.lock(s);
        let resets = d.resets.load(Ordering::Acquire);
        let bits = d.gpu.read32(block + panthor::regs::INT_RAWSTAT) & enabled();
        if bits == 0 {
            break;
        }
        d.gpu.write32(block + panthor::regs::INT_CLEAR, bits);
        if line == 1 {
            // The faulting slots are stopped first, without the core lock: a request holding it
            // may be waiting for the firmware, which the fault keeps from answering (04 §4.9.1).
            d.mmu_mask.fetch_and(!(bits & 0xFFFF), Ordering::AcqRel);
            d.stop_faulted(bits);
        }
        drop(events);
        let mut core = d.core.lock(s);
        // Events of the firmware before a reset mean nothing to the one after it.
        if d.resets.load(Ordering::Acquire) != resets {
            continue;
        }
        if line == 2 && bits & panthor::regs::INT_MCU_STATUS_CHANGED != 0 {
            d.mcu_changed(&core);
        }
        match line {
            0 => d.job_events(&mut core, bits),
            1 => d.mmu_events(&mut core, bits),
            _ if bits & GPU_FAULTS == 0 => {}
            _ => d.log(format_args!(
                "GPU fault: status {:#x} at {:#x}",
                d.gpu.read32(panthor::regs::GPU_FAULT_STATUS),
                d.gpu.read64(panthor::regs::GPU_FAULT_ADDR)
            )),
        }
    }
    // Not once the driver has stopped, which masks them under the lock.
    let _core = d.core.lock(s);
    if !d.gone() {
        d.gpu.write32(block + panthor::regs::INT_MASK, enabled());
    }
}

/// A `panthorN` instance.
pub struct Panthor {
    dev: Arc<Dev>,
    thread: SpinLock<Option<Arc<Thread>>>,
    lines: SpinLock<Vec<IrqLine>>,
    card: SpinLock<Option<Arc<drm::card::Card>>>,
}

impl core::fmt::Debug for Panthor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Panthor")
            .field("gpu_id", &self.dev.info.gpu_id)
            .finish_non_exhaustive()
    }
}

impl Driver for Panthor {
    const NAME: &'static str = "panthor";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("CIXH5000")]);

    fn describe(_: &Ident) -> String {
        "Arm Mali GPU (CIX Sky1)".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let s = cx.sleepable();
        let unit = cx.unit();
        let log = |args: core::fmt::Arguments<'_>| {
            bus::manager().log(format_args!("panthor{unit}: {args}"));
        };
        // Resource 0 is the RCSU, resource 1 the GPU (11 §11.4). The RCSU is shared with
        // firmware: `GPUP`'s power resource writes `PGCTRL` and runs the memory repair at the
        // window's start.
        let rcsu = cx.mmio_bytes_shared(0)?;
        if rcsu.len() < 0x308 {
            return Err(AttachError::Device("RCSU window too small"));
        }
        let gpu = cx.mmio_bytes(1)?;
        if gpu.len() < GPU_WINDOW_MIN {
            return Err(AttachError::Device("GPU window too small"));
        }
        let clock = cx.clock(Some(CORE_CLOCK))?;
        let sequence = cx.power_sequence()?;
        let power = cx.powered(
            Gate {
                gpu: Mmio(gpu),
                rcsu,
                dev: Once::new(),
            },
            sequence,
        );
        // On, and reset, with every interrupt block masked.
        let on = power.hold(s)?;
        let gpu = &on.gpu;
        let rate = clock.rate(s).map_err(provider)?.0;
        let fuses = on.rcsu.read32(sky1::RCSU_FUSES);
        log(format_args!("clock rate = {rate}, fuses {fuses:#x}"));
        let mut info = id::probe(gpu).map_err(|e| {
            log(format_args!("identification failed: {e:?}"));
            AttachError::Device("GPU identification failed")
        })?;
        info.shader_present = sky1::harvested(info.shader_present, fuses);
        let g = info.gpu_id;
        log(format_args!(
            "{} id {:#x} major {:#x} minor {:#x} status {:#x}",
            info.product(),
            g.0 >> 16,
            g.version_major(),
            g.version_minor(),
            g.version_status()
        ));
        log(format_args!(
            "Features: L2:{:#x} Tiler:{:#x} Mem:{:#x} MMU:{:#x} AS:{:#x}",
            info.l2_features,
            info.tiler_features,
            info.mem_features,
            info.mmu_features,
            info.as_present
        ));
        log(format_args!(
            "shader_present={:#x} l2_present={:#x} tiler_present={:#x}",
            info.shader_present, info.l2_present, info.tiler_present
        ));
        // Memory the GPU walks and runs from: physical addresses within its reach (no IOMMU,
        // 04 §4.6.3), and non-coherent for the CPU whatever `_CCA` says (11 §11.7).
        let tag = cx.dma_tag(DmaConstraints {
            addr_bits: info.pa_bits(),
            align: 0x1000,
            coherency: Coherency::NonCoherent,
            ..DmaConstraints::UNLIMITED
        })?;
        // The interrupts, by position: JOB, MMU, GPU (11 §11.4).
        let lines = alloc::vec![cx.irq(0)?, cx.irq(1)?, cx.irq(2)?];
        // The system counter's rate: the GPU timestamp's ticks over 10 ms.
        let (t0, n0) = (gpu.read_counter(panthor::regs::TIMESTAMP), sched::now_ns());
        bus::manager().delay_us(10_000);
        let (t1, n1) = (gpu.read_counter(panthor::regs::TIMESTAMP), sched::now_ns());
        let hz = (t1.wrapping_sub(t0)).saturating_mul(1_000_000_000) / (n1 - n0).max(1);
        // To the nearest MHz: the counter runs at a round rate.
        let timer_hz = (hz + 500_000) / 1_000_000 * 1_000_000;
        log(format_args!("timestamp counter at {timer_hz} Hz"));
        let dev = Arc::new(Dev {
            unit,
            power: Arc::clone(&power),
            slept: AtomicU64::new(0),
            tag,
            info,
            core_hz: rate,
            timer_hz,
            requested: AtomicBool::new(false),
            closed: SpinLock::new(Vec::new()),
            exit: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            queue: WaitQueue::new(),
            deadline: AtomicU64::new(0),
            tick: AtomicU64::new(0),
            core: Mutex::new(&CORE_LOCK, work::Core::new(info.as_present)),
            events: Mutex::new(&EVENTS_LOCK, ()),
            boot_failed: SpinLock::new(None),
            status: SpinLock::new("MCU not started".into()),
            stuck: AtomicBool::new(false),
            hung: SpinLock::new(None),
            resets: AtomicU64::new(0),
            done: WaitQueue::new(),
            wakers: SpinLock::new(Vec::new()),
            mmu_mask: AtomicU32::new(1),
            flush_page: Once::new(),
        });
        let _ = on.dev.set(Arc::downgrade(&dev));
        Ok(Self {
            dev,
            thread: SpinLock::new(None),
            lines: SpinLock::new(lines),
            card: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let d = Arc::clone(&self.dev);
        let th = sched::Builder::new("panthor")
            .priority(sched::Priority::KERNEL)
            .spawn(move |s| worker(&d, s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(th);
        // Every block is masked until there is something to take (03 §3.8.3): the reset saw to it.
        let on = self.dev.power.hold(cx.sleepable())?;
        let lines: Vec<IrqLine> = core::mem::take(&mut *self.lines.lock());
        for (k, line) in lines.into_iter().enumerate() {
            cx.interrupt(line, Some(irq_filter), Some(irq_thread), k)?;
        }
        control::unmask_block(&on.gpu, panthor::regs::GPU_INT, GPU_EVENTS);
        drop(on);
        cx.sleep_when_idle(&self.dev.power, IDLE)?;
        // The render node.
        match drm::register(Arc::new(render::Render(Arc::clone(&self.dev)))) {
            Ok(card) => {
                card.publish_bus_info(cx.sleepable(), "platform:panthor", false);
                *self.card.lock() = Some(card);
            }
            Err(e) => self.dev.log(format_args!("no render node: {e:?}")),
        }
        let unit = self.dev.unit;
        let (boot, report) = (Arc::clone(&self.dev), Arc::clone(&self.dev));
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let r = Arc::clone(&report);
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "mcu",
                "Where the GPU's microcontroller is",
                sysctl::Value::Str(Box::new(move |out| out.push_str(&r.status()))),
            );
            let p = Arc::clone(&report);
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "power",
                "Whether the GPU has power, and how often it was switched off when idle",
                sysctl::Value::Str(Box::new(move |out| {
                    let state = match p.power.phase() {
                        Phase::On => "on",
                        Phase::Off => "off",
                        Phase::Rising | Phase::Falling => "changing",
                        Phase::Faulted => "faulted",
                        Phase::Closed => "closed",
                    };
                    out.push_str(&alloc::format!(
                        "{state}, switched off {} times",
                        p.slept.load(Ordering::Relaxed)
                    ));
                })),
            );
            let r = Arc::clone(&report);
            let _ = t.add_value(
                node,
                sysctl::Number::Auto,
                "resets",
                "How often the GPU was reset because its firmware hung",
                sysctl::Value::Str(Box::new(move |out| {
                    out.push_str(&alloc::format!("{}", r.resets.load(Ordering::Relaxed)));
                })),
            );
            let h = Arc::clone(&boot);
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "test_hang",
                "Stop the GPU's firmware behind the driver's back, to test its recovery (write 1; \
                 2 without the interrupt that tells of it)",
                0,
                sysctl::Value::Int(Box::new(|| 0)),
                sysctl::int_writer(move |v| {
                    let on = h.power.try_hold().ok_or(Errno::ENXIO)?;
                    match v {
                        1 => {}
                        2 => control::unmask_block(&on.gpu, panthor::regs::GPU_INT, GPU_FAULTS),
                        _ => return Err(Errno::EINVAL),
                    }
                    on.gpu.write32(panthor::regs::MCU_CONTROL, 0);
                    Ok(())
                }),
            );
            let b = Arc::clone(&boot);
            let _ = t.add_writable(
                node,
                sysctl::Number::Auto,
                "mcu_boot",
                "Boot the GPU's microcontroller (write 1)",
                0,
                sysctl::Value::Int(Box::new(|| 0)),
                sysctl::int_writer(move |v| {
                    if b.gone() {
                        return Err(Errno::ENODEV);
                    }
                    if v == 1 {
                        b.requested.store(true, Ordering::Release);
                        b.queue.wake_all();
                    }
                    Ok(())
                }),
            );
        });
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        let s = cx.sleepable();
        // The render node first: no new requests.
        if let Some(card) = self.card.lock().take() {
            card.unregister(s);
        }
        // The thread: a boot or a cleanup in progress finishes before anything it uses goes.
        self.dev.exit.store(true, Ordering::Release);
        self.dev.queue.wake_all();
        let t = self.thread.lock().take();
        if let Some(t) = t {
            t.join(s);
        }
        // Then a running MCU is stopped and its memory freed (05 §5.7.4). The framework has
        // switched the GPU on for this, and takes its registers and its supplies back after. All
        // of it under the core lock: a request of a file still open (the card's files keep `Dev`)
        // that was past the card's check either finished before this or finds the device gone.
        let d = &self.dev;
        let on = d.power.try_hold();
        let mut core = d.core.lock(s);
        d.gone.store(true, Ordering::Release);
        let stopped = match &on {
            Some(on) => {
                let stopped = match &core.fw {
                    Some(fw) => fw.stop(s, &on.gpu, &|a| d.log(a)),
                    None => control::soft_reset(&on.gpu, &mut Spin).is_ok(),
                };
                // The handlers are still there: the framework removes them next.
                for block in BLOCKS {
                    on.gpu.write32(block + panthor::regs::INT_MASK, 0);
                }
                stopped
            }
            // Its power failed part-way: whether the MCU still runs is not known.
            None => core.fw.is_none() && !d.stuck.load(Ordering::Relaxed),
        };
        // No job finishes from here on: each one's fence is signaled, with an error status, so
        // nothing waits for a GPU that is not there. Not before it has stopped: whoever waited may
        // use the job's buffers again.
        d.fail_all(&mut core);
        if !stopped {
            // The memory stays where it is, in the instance, which the framework keeps.
            cx.still_running("the GPU did not stop");
        } else if core.fw.take().is_some() {
            d.log(format_args!("MCU stopped, slot 0 unbound"));
        }
        drop(core);
        d.wake_all();
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Panthor>();

/// `sky1_gpupwrN`: the GPU's power resource holder (`CIXH5001`, `\_SB.GPUP`), which the GPU's
/// `_DSD` names as its `power-supply`. The device has only a power resource (`_PR0`), whose `_ON`
/// sets the RCSU's power gates and runs the memory repair. It is one of the GPU's supplies, which
/// switches it as a power domain ([`acpi::power::resources`]). Firmware leaves it reading on with
/// neither done, so bringing the device to D0 alone would skip them.
pub struct GpuPower(Option<Arc<dyn PowerDomain>>);

impl core::fmt::Debug for GpuPower {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("GpuPower")
    }
}

impl Driver for GpuPower {
    const NAME: &'static str = "sky1_gpupwr";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("CIXH5001")]);

    fn describe(_: &Ident) -> String {
        "CIX Sky1 GPU power resource".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        Ok(Self(acpi::power::resources(cx)))
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        if let Some(r) = &self.0 {
            cx.provide_power_domains(Arc::clone(r));
        }
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// The power resource holder's declaration.
pub const POWER_DRIVER: DriverDecl = DriverDecl::of::<GpuPower>();
