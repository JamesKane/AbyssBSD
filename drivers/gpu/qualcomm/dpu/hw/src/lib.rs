// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's display processor (the "DPU" of the display subsystem "MDSS") as the SC8280XP
//! has it, on the Radxa Dragon Q8B, without hardware: where its blocks are, what firmware left
//! running, and how a running pipeline is given another buffer to show.
//!
//! A pipeline is a source pipe that reads a buffer, a layer mixer that places it, a control
//! path that latches what is programmed at the next frame, and an interface that makes the
//! timing for a DisplayPort controller. Firmware leaves one running with its framebuffer; the
//! driver takes that one over as it is ([`adopt`]), and changes only the buffer it reads.
//!
//! Everything read from the device is untrusted: a value that cannot be right is a refusal,
//! never a panic.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/qcom-mdss-dpu` (README and chapter 01). The unit tests run
//! the code against registers written from the same specification, and against those read on
//! the board.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod regs;

mod adopt;
pub mod aux;

pub use adopt::{Pipeline, Refusal, Shown, Timing, adopt};

#[cfg(test)]
mod tests;

/// The display subsystem's registers, by their offset from its base.
pub trait Io {
    fn read(&self, at: u32) -> u32;
    fn write(&self, at: u32, v: u32);
}

/// What an interrupt was for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Events {
    /// The pipeline's interface began a frame.
    pub frame: bool,
    /// The interface had no pixels to send in time.
    pub underrun: bool,
    /// The blocks of the subsystem other than the display processor that raised it (the
    /// subsystem's own status bits: DisplayPort controllers 0 to 3 are bits 12 to 15).
    pub others: u32,
}

impl Pipeline {
    /// Has the source pipe read the buffer at `addr`, whose lines are `stride` bytes apart,
    /// from the next frame on.
    pub fn show(&self, io: &dyn Io, addr: u32, stride: u16) {
        let pipe = self.pipe();
        io.write(pipe.base + regs::SSPP_SRC0_ADDR, addr);
        let other = io.read(pipe.base + regs::SSPP_SRC_YSTRIDE0) & 0xFFFF_0000;
        io.write(
            pipe.base + regs::SSPP_SRC_YSTRIDE0,
            other | u32::from(stride),
        );
        io.write(self.ctl_base() + regs::CTL_FLUSH, pipe.flush);
    }

    /// Whether what [`Pipeline::show`] programmed has yet to be taken: the display still reads
    /// the buffer before it.
    #[must_use]
    pub fn pending(&self, io: &dyn Io) -> bool {
        let v = io.read(self.ctl_base() + regs::CTL_FLUSH);
        // A device that is gone has taken nothing, and never will.
        v != u32::MAX && v & self.pipe().flush != 0
    }

    /// Turns the interface's frame interrupt on or off, and nothing else.
    pub fn frame_interrupt(&self, io: &dyn Io, on: bool) {
        let bit = self.interface().frame;
        let was = io.read(regs::INTR_EN);
        if was == u32::MAX {
            return;
        }
        io.write(regs::INTR_EN, if on { was | bit } else { was & !bit });
    }

    /// Turns every interrupt of the display processor off and forgets those raised: what
    /// firmware enabled has no handler here.
    pub fn quiet(&self, io: &dyn Io) {
        io.write(regs::INTR_EN, 0);
        io.write(regs::INTR_CLEAR, u32::MAX);
    }

    /// Reads and acknowledges what the subsystem's interrupt was raised for.
    #[must_use]
    pub fn interrupt(&self, io: &dyn Io) -> Events {
        let top = io.read(regs::MDSS_INTR_STATUS);
        if top == u32::MAX {
            return Events::default();
        }
        let mut ev = Events {
            others: top & regs::MDSS_INTR_OTHERS,
            ..Events::default()
        };
        if top & regs::MDSS_INTR_DPU != 0 {
            let st = io.read(regs::INTR_STATUS);
            if st != u32::MAX && st != 0 {
                io.write(regs::INTR_CLEAR, st);
                let i = self.interface();
                ev.frame = st & i.frame != 0;
                ev.underrun = st & i.underrun != 0;
            }
        }
        ev
    }
}

/// Turns off and acknowledges every interrupt of DisplayPort controller `n`, which has raised
/// one: each of its status registers holds, per cause, a status bit, an acknowledge bit above
/// it and an enable bit above that (chapter 02 §2.1).
pub fn quiet_displayport(io: &dyn Io, n: usize) {
    let Some(&base) = regs::DISPLAYPORT.get(n) else {
        return;
    };
    for r in regs::DP_INTR_STATUS {
        let st = io.read(base + r);
        if st == u32::MAX {
            return;
        }
        io.write(base + r, (st & regs::DP_INTR_CAUSES) << 1);
    }
}
