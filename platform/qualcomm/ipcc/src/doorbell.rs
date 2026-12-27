// SPDX-License-Identifier: BSD-2-Clause
//! The doorbells: one register to ring another processor, and a queue of who rang this one.

use alloc::sync::Arc;
use alloc::vec::Vec;

use regs::Mmio32;
use sync::SpinLock;

/// Rings the signal written.
const SEND_ID: usize = 0x0c;
/// The next signal that is up, or [`NONE`].
const RECV_ID: usize = 0x10;
const RECV_SIGNAL_ENABLE: usize = 0x14;
const RECV_SIGNAL_DISABLE: usize = 0x18;
const RECV_SIGNAL_CLEAR: usize = 0x1c;
/// The registers used end here.
pub const SPAN: usize = 0x20;

const NONE: u32 = u32::MAX;
/// The most signals one interrupt takes: the line stays up while there are more.
const BATCH: usize = 64;

/// A doorbell: of which processor, and which of its signals. The same pair rings the processor
/// and names it when it rings back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signal {
    /// The processor, by the controller's numbers (3: the audio DSP).
    pub client: u16,
    /// The signal (0: the message queues).
    pub id: u16,
}

impl Signal {
    fn word(self) -> u32 {
        u32::from(self.client) << 16 | u32::from(self.id)
    }
}

/// Called when a signal arrives, from the interrupt's thread with a spin lock held: it may set a
/// flag and wake a thread, and nothing more.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The controller.
pub struct Doorbells<R> {
    regs: R,
    listeners: SpinLock<Vec<(Signal, Wake)>>,
}

impl<R> core::fmt::Debug for Doorbells<R> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Doorbells").finish_non_exhaustive()
    }
}

impl<R: Mmio32> Doorbells<R> {
    /// The controller at `regs`. Nothing is written until someone listens or rings.
    pub fn new(regs: R) -> Self {
        Self {
            regs,
            listeners: SpinLock::new(Vec::new()),
        }
    }

    /// Rings `signal`'s processor, which then finds in memory all that was written before.
    pub fn ring(&self, signal: Signal) {
        hal::dma::doorbell_barrier();
        self.regs.write32(SEND_ID, signal.word());
    }

    /// Calls `wake` whenever `signal` arrives. A signal has one listener: `false` if it has one.
    #[must_use]
    pub fn listen(&self, signal: Signal, wake: Wake) -> bool {
        let mut listeners = self.listeners.lock();
        if listeners.iter().any(|l| l.0 == signal) {
            return false;
        }
        listeners.push((signal, wake));
        self.regs.write32(RECV_SIGNAL_ENABLE, signal.word());
        true
    }

    /// Ends [`Doorbells::listen`]: `wake` is not called once this returns.
    pub fn unlisten(&self, signal: Signal) {
        // Dropped after the lock: a closure may own anything.
        let gone = {
            let mut listeners = self.listeners.lock();
            let at = listeners.iter().position(|l| l.0 == signal);
            at.map(|at| {
                self.regs.write32(RECV_SIGNAL_DISABLE, signal.word());
                listeners.swap_remove(at)
            })
        };
        drop(gone);
    }

    /// Ends every [`Doorbells::listen`].
    pub fn silence(&self) {
        let gone = {
            let mut listeners = self.listeners.lock();
            for l in &*listeners {
                self.regs.write32(RECV_SIGNAL_DISABLE, l.0.word());
            }
            core::mem::take(&mut *listeners)
        };
        drop(gone);
    }

    /// The interrupt: takes the signals that are up. One nobody listens to was left enabled by
    /// firmware, and is disabled.
    pub fn interrupt(&self) {
        let listeners = self.listeners.lock();
        for _ in 0..BATCH {
            let up = self.regs.read32(RECV_ID);
            if up == NONE {
                return;
            }
            // Cleared before its listener looks, so that a later ring is a new one.
            self.regs.write32(RECV_SIGNAL_CLEAR, up);
            match listeners.iter().find(|l| l.0.word() == up) {
                Some(l) => (l.1)(),
                None => self.regs.write32(RECV_SIGNAL_DISABLE, up),
            }
        }
    }
}
