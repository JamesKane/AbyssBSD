// SPDX-License-Identifier: BSD-2-Clause
//! Stopping the engines, for a driver that goes: the firmware they run is in
//! memory the security processor gives back at detach, and the next load
//! must find them as a boot leaves them (06 sections 2 and 9, 07 section 4).

use crate::rdna2::{gc, kiq, mqd, sdma};
use crate::regs::Window;

/// `RLC_CNTL`: bit 0 runs the run-list controller.
pub const RLC_CNTL: usize = 0x3b000;
/// `CP_MEC_CNTL` with both micro engines halted (bits 30 and 28).
pub const MEC_HALT: u32 = (1 << 30) | (1 << 28);
/// The kernel's compute queues.
const COMPUTE_QUEUES: u32 = 8;
/// How long a queue is given to leave, in microseconds.
const DEQUEUE_WAIT: u32 = 1000;

/// Takes the queue at (`me`, `pipe`, `queue`) off the hardware: asks, waits,
/// and marks it inactive if it did not answer. The selection is put back.
fn dequeue<W: Window + ?Sized>(w: &W, me: u32, pipe: u32, queue: u32, pause_us: &dyn Fn(u32)) {
    gc::select(w, me, pipe, queue, 0);
    if w.read32(kiq::CP_HQD_ACTIVE) & 1 != 0 {
        w.write32(kiq::CP_HQD_DEQUEUE_REQUEST, 1);
        for _ in 0..DEQUEUE_WAIT {
            if w.read32(kiq::CP_HQD_ACTIVE) & 1 == 0 {
                break;
            }
            pause_us(1);
        }
        w.write32(kiq::CP_HQD_ACTIVE, 0);
    }
    gc::select(w, 0, 0, 0, 0);
}

/// Stops what the start-up set running: the DMA engine's ring and
/// processor, the compute queues and the kernel interface queue (while their
/// processors still run), the graphics and compute processors, and the
/// run-list controller.
pub fn engines<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) {
    for at in [sdma::GFX_RB_CNTL, sdma::GFX_IB_CNTL] {
        w.write32(at, w.read32(at) & !1);
    }
    w.write32(sdma::F32_CNTL, w.read32(sdma::F32_CNTL) | 1);
    for n in 0..COMPUTE_QUEUES {
        let (pipe, queue, _, _) = mqd::kernel_compute_place(n);
        dequeue(w, 1, pipe, queue, pause_us);
    }
    dequeue(w, kiq::KIQ_ME, kiq::KIQ_PIPE, kiq::KIQ_QUEUE, pause_us);
    w.write32(gc::CP_ME_CNTL, w.read32(gc::CP_ME_CNTL) | gc::ME_HALT_ALL);
    w.write32(gc::CP_RB_ACTIVE, 0);
    w.write32(kiq::CP_MEC_CNTL, MEC_HALT);
    w.write32(RLC_CNTL, w.read32(RLC_CNTL) & !1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::RefCell;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// Every queue reads active until asked to leave.
    #[derive(Default)]
    struct Regs {
        regs: RefCell<BTreeMap<usize, u32>>,
        log: RefCell<Vec<(usize, u32)>>,
    }

    impl Window for Regs {
        fn read32(&self, o: usize) -> u32 {
            *self.regs.borrow().get(&o).unwrap_or(&0)
        }
        fn write32(&self, o: usize, v: u32) {
            self.log.borrow_mut().push((o, v));
            self.regs.borrow_mut().insert(o, v);
        }
    }

    #[test]
    fn queues_leave_before_their_processors_halt() {
        let w = Regs::default();
        w.regs.borrow_mut().insert(kiq::CP_HQD_ACTIVE, 1);
        w.regs.borrow_mut().insert(RLC_CNTL, 1);
        engines(&w, &|_| {});
        let log = w.log.borrow();
        let first = |x: (usize, u32)| log.iter().position(|&e| e == x).unwrap();
        // The one queue that read active was asked to leave, and then, not
        // having answered, marked inactive.
        let asked = first((kiq::CP_HQD_DEQUEUE_REQUEST, 1));
        let gone = first((kiq::CP_HQD_ACTIVE, 0));
        let mec = first((kiq::CP_MEC_CNTL, MEC_HALT));
        assert!(asked < gone && gone < mec);
        assert!(mec < first((RLC_CNTL, 0)));
        assert_eq!(w.read32(sdma::F32_CNTL) & 1, 1);
        assert_eq!(w.read32(gc::CP_ME_CNTL) & gc::ME_HALT_ALL, gc::ME_HALT_ALL);
    }
}
