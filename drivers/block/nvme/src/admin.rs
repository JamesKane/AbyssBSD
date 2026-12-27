// SPDX-License-Identifier: BSD-2-Clause
//! The admin queue: one command at a time, whose sender sleeps until the controller's interrupt
//! has brought its completion.
//!
//! - The interrupt handler takes completions off the ring ([`AdminQueue::reap`]) whoever waits
//!   for them, so under INTx the input the I/O queue shares is always let go.
//! - While there is no interrupt to wait for (in attach, and while the controller resets) the
//!   sender looks at the ring each millisecond itself.
//! - A command past `admin_timeout_period` has the ring looked at once more, in case its
//!   interrupt was missed. If it is not there, or the controller is gone or says it failed, the
//!   watchdog resets the controller, which ends the command
//!   (`nvme_qpair_timeout`, `nvme_admin_qpair_enable`).
//!
//! Behavior reference: sys/dev/nvme/nvme_qpair.c, nvme_private.h (`nvme_completion_poll`).

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use bus::AttachError;
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use vm::dma::DmaTag;

use crate::status::Status;
use crate::{CSTS_CFS, Command, Cpl, GONE, QueueStats, Regs, Rings, fault, sleep_ms};

/// How often a sender looks whether the controller is still there (as the watchdog does for the
/// I/O queues), in milliseconds.
const LOOK_MS: u64 = crate::timeout::CHECK_NS / 1_000_000;

/// An admin command that never completed, or a controller gone. No completion's status has all
/// sixteen bits.
pub(crate) const ADMIN_FAILED: Status = 0xffff;

struct State {
    rings: Rings,
    /// The command whose completion is wanted.
    waiting: Option<u16>,
    answer: Option<Cpl>,
}

impl State {
    /// Takes every completion there is; whether there was one.
    fn reap(&mut self, regs: &Regs, unit: u32) -> bool {
        let mut any = false;
        while let Some(cpl) = self.rings.pop() {
            any = true;
            if self.waiting == Some(cpl.cid) && !fault::lose_admin(unit) {
                self.waiting = None;
                self.answer = Some(cpl);
            }
        }
        if any {
            regs.cq_doorbell(0, self.rings.head);
        }
        any
    }
}

/// The queue, as the interrupt handler sees it.
pub(crate) struct AdminQueue {
    unit: u32,
    pub(crate) stats: Arc<QueueStats>,
    state: SpinLock<State>,
    wake: WaitQueue,
    /// A command has been sent and its completion not been seen.
    busy: AtomicBool,
    /// The handler is installed and the controller running: completions interrupt.
    interrupts: AtomicBool,
}

impl AdminQueue {
    pub(crate) fn new(unit: u32, tag: &DmaTag, entries: u16) -> Result<Arc<Self>, AttachError> {
        Ok(Arc::new(Self {
            unit,
            stats: Arc::new(QueueStats::new(entries)),
            state: SpinLock::new(State {
                rings: Rings::new(tag, entries)?,
                waiting: None,
                answer: None,
            }),
            wake: WaitQueue::new(),
            busy: AtomicBool::new(false),
            interrupts: AtomicBool::new(false),
        }))
    }

    /// Points the controller, which must be disabled, at the queue, as new.
    pub(crate) fn hand_over(&self, regs: &Regs) {
        let mut st = self.state.lock();
        st.rings.reset();
        st.waiting = None;
        st.answer = None;
        self.busy.store(false, Ordering::Release);
        regs.set_admin(&st.rings);
    }

    /// Senders wait for the interrupt from now on, or look themselves.
    pub(crate) fn set_interrupts(&self, on: bool) {
        self.interrupts.store(on, Ordering::Release);
    }

    fn interrupts(&self) -> bool {
        self.interrupts.load(Ordering::Acquire)
    }

    /// The interrupt handler's part. The vector is an I/O queue's too, so with nothing sent it
    /// touches nothing; under INTx it looks all the same, as whatever is on the ring holds the
    /// input.
    pub(crate) fn interrupt(&self, regs: &Regs) {
        if !regs.intx && !self.busy.load(Ordering::Acquire) {
            return;
        }
        let answered = {
            let mut st = self.state.lock();
            QueueStats::add(&self.stats.intr_handler_calls, 1);
            st.reap(regs, self.unit);
            st.answer.is_some()
        };
        if answered {
            self.wake.wake_all();
        }
    }

    fn answered(&self) -> bool {
        self.state.lock().answer.is_some()
    }
}

/// The right to send admin commands: whoever holds its lock.
pub(crate) struct Admin {
    queue: Arc<AdminQueue>,
    next_cid: u16,
    /// A completion was found that no interrupt told of.
    pub(crate) missed: bool,
}

impl Admin {
    pub(crate) fn new(queue: &Arc<AdminQueue>) -> Self {
        Self {
            queue: Arc::clone(queue),
            next_cid: 0,
            missed: false,
        }
    }

    /// Runs `c` and waits for its completion, at most `timeout_ms`: dword 0, or the status
    /// ([`ADMIN_FAILED`] if it never completed or the controller is gone).
    pub(crate) fn run(
        &mut self,
        regs: &Regs,
        s: &Sleepable,
        c: &Command,
        timeout_ms: u64,
    ) -> Result<u32, Status> {
        let q = &*self.queue;
        let cid = self.next_cid;
        self.next_cid = self.next_cid.wrapping_add(1);
        {
            let mut st = q.state.lock();
            st.answer = None;
            st.waiting = Some(cid);
            q.busy.store(true, Ordering::Release);
            st.rings.push(c, cid);
            QueueStats::add(&q.stats.cmds, 1);
            regs.sq_doorbell(0, st.rings.tail);
        }
        let timeout_ms = timeout_ms.max(1);
        let mut waited = 0;
        loop {
            let last = waited >= timeout_ms;
            {
                let mut st = q.state.lock();
                // Without an interrupt each round looks; with one, only the last.
                let looked = (last || !q.interrupts()) && st.reap(regs, q.unit);
                if let Some(cpl) = st.answer.take() {
                    q.busy.store(false, Ordering::Release);
                    self.missed |= looked && q.interrupts();
                    return if cpl.status == 0 {
                        Ok(cpl.dw0)
                    } else {
                        Err(cpl.status)
                    };
                }
                let csts = regs.csts();
                if last || csts == GONE || csts & CSTS_CFS != 0 {
                    // Its completion, should it still come, is nobody's.
                    st.waiting = None;
                    return Err(ADMIN_FAILED);
                }
            }
            if q.interrupts() {
                let ms = LOOK_MS.min(timeout_ms - waited);
                if !bus::manager().wait_timeout(s, &q.wake, &mut || q.answered(), ms * 1_000_000) {
                    waited += ms;
                }
            } else {
                sleep_ms(s, 1);
                waited += 1;
            }
        }
    }
}
