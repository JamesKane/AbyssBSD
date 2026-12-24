// SPDX-License-Identifier: BSD-2-Clause
//! The GPU's interrupt: `vgapci` owns the message, this says what it was.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use i915::display::Pipe;
use i915::interrupt::{self, Wanted};
use i915::vbt::Port;
use irq::Filter;
use sched::{IrqCx, Sleepable};
use sync::SpinLock;
use vgapci::InterruptSink;

use crate::card::Card;
use crate::engines::Gt;
use crate::machine::Io;

/// What one pipe has told.
#[derive(Debug, Default)]
pub(crate) struct Counts {
    /// Frames for the thread to complete, and when the last began.
    due: AtomicU32,
    last_ns: AtomicU64,
    pub(crate) frames: AtomicU64,
    /// Times the picture broke because memory came too late.
    pub(crate) underruns: AtomicU32,
    /// Times a plane read an address that is not mapped.
    pub(crate) faults: AtomicU32,
}

#[derive(Debug)]
pub(crate) struct Irq {
    io: Io,
    /// What each pipe is asked to tell. Taken in the filter too.
    wanted: SpinLock<[Wanted; 3]>,
    active: AtomicBool,
    pub(crate) counts: [Counts; 3],
    /// The ports that have a connector.
    ports: Vec<Port>,
    /// Ports, by number, plugged in or out since the worker last asked.
    plugged: AtomicU32,
    /// A port's line moved, and the worker does not know.
    moved: AtomicBool,
    /// Times one did.
    pub(crate) moves: AtomicU32,
    /// Those who draw, once they do.
    pub(crate) engines: SpinLock<Option<Arc<Gt>>>,
}

impl Irq {
    /// With everything off but the pipes' errors. Nothing is sent until
    /// [`Irq::start`].
    pub(crate) fn new(io: Io, ports: Vec<Port>, power_well_2: bool) -> Self {
        interrupt::reset(&io, power_well_2);
        Self {
            io,
            wanted: SpinLock::new([Wanted::default(); 3]),
            active: AtomicBool::new(false),
            counts: Default::default(),
            ports,
            plugged: AtomicU32::new(0),
            moved: AtomicBool::new(false),
            moves: AtomicU32::new(0),
            engines: SpinLock::new(None),
        }
    }

    pub(crate) fn start(&self) {
        self.active.store(true, Ordering::Release);
        interrupt::watch_ports(&self.io, &self.ports);
        interrupt::enable(&self.io);
    }

    /// Whether interrupts come; without them the core times the frames.
    pub(crate) fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Turns every interrupt off.
    pub(crate) fn stop(&self, power_well_2: bool) {
        self.active.store(false, Ordering::Release);
        *self.wanted.lock() = [Wanted::default(); 3];
        interrupt::reset(&self.io, power_well_2);
    }

    /// The ports, by number, plugged in or out since this was last asked. What
    /// moves from now on is told anew, so look at the lines after this.
    pub(crate) fn plugged(&self) -> u32 {
        if self.active() {
            interrupt::listen(&self.io, &self.ports);
        }
        // Acquire: pairs with the filter's release.
        self.plugged.swap(0, Ordering::Acquire)
    }

    fn change(&self, p: Pipe, f: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.wanted.lock();
        let w = &mut wanted[p as usize];
        f(w);
        interrupt::want(&self.io, p, *w);
    }

    /// Has `p` tell of each vertical blanking, or no more.
    pub(crate) fn vblank(&self, p: Pipe, on: bool) {
        self.change(p, |w| {
            if on && !w.vblank {
                interrupt::forget_vblank(&self.io, p);
            }
            w.vblank = on;
        });
    }

    /// Has `p` tell of its next error, or no more.
    pub(crate) fn errors(&self, p: Pipe, on: bool) {
        self.change(p, |w| {
            if on && !w.errors {
                interrupt::forget_errors(&self.io, p);
            }
            w.errors = on;
        });
    }
}

/// The handler: the interrupt, and the card whose frames it completes,
/// weakly, for the card holds the interrupt.
#[derive(Debug)]
pub(crate) struct Sink {
    pub(crate) irq: Arc<Irq>,
    pub(crate) card: Weak<Card>,
}

impl InterruptSink for Sink {
    fn interrupt(&self, _: &IrqCx) -> Filter {
        let irq = &self.irq;
        let Some(events) = interrupt::take(&irq.io) else {
            return Filter::Stray;
        };
        let mut wake = events.ports;
        if events.engines.iter().any(|w| w.any())
            && let Some(gt) = &*irq.engines.lock()
        {
            wake |= gt.interrupt(&events.engines);
        }
        if events.ports {
            irq.moves.fetch_add(1, Ordering::Relaxed);
            irq.plugged.fetch_or(events.plugged, Ordering::Release);
            irq.moved.store(true, Ordering::Release);
        }
        for ((p, e), c) in Pipe::ALL.into_iter().zip(events.pipes).zip(&irq.counts) {
            if e.underrun || e.fault {
                // Relaxed: counts, for people.
                c.underruns
                    .fetch_add(u32::from(e.underrun), Ordering::Relaxed);
                c.faults.fetch_add(u32::from(e.fault), Ordering::Relaxed);
                // A broken pipe would tell every frame: once is enough until
                // it is programmed anew.
                irq.errors(p, false);
            }
            if e.vblank {
                c.last_ns.store(irq.io.0.now_ns(), Ordering::Relaxed);
                c.frames.fetch_add(1, Ordering::Relaxed);
                // Release: the thread that takes this frame sees its time.
                c.due.fetch_add(1, Ordering::Release);
                wake = true;
            }
        }
        if wake {
            Filter::Schedule
        } else {
            Filter::Handled
        }
    }

    fn thread(&self, s: &Sleepable) {
        let engines = self.irq.engines.lock().clone();
        if let Some(gt) = engines {
            gt.job_done(s);
        }
        let Some(card) = self.card.upgrade() else {
            return;
        };
        if self.irq.moved.swap(false, Ordering::Acquire) {
            card.bell().ring();
        }
        for (p, c) in Pipe::ALL.into_iter().zip(&self.irq.counts) {
            // Acquire: pairs with the filter's release.
            for _ in 0..c.due.swap(0, Ordering::Acquire) {
                card.frame(s, p, c.last_ns.load(Ordering::Relaxed));
            }
        }
    }
}
