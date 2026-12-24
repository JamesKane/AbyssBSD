// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The display engine's own clock (`intel_cdclk.c`): it must be as fast as the
//! fastest pixels, and costs power. It changes only while no pipe runs. The
//! PLL it comes from stays as firmware set it.

use crate::mailbox::{self, DISPLAY_CLOCK, Error};
use crate::{Registers, Write, display, regs};

/// The choices, slowest first, in kHz: from a PLL at 8100 MHz, and at 8640.
const RATES: [[u32; 4]; 2] = [
    [337_500, 450_000, 540_000, 675_000],
    [308_571, 432_000, 540_000, 617_143],
];
/// The hardware's number for each.
const SELECT: [u32; 4] = [2, 0, 1, 3];

fn rates(r: &impl Registers) -> Option<&'static [u32; 4]> {
    Some(&RATES[usize::from(display::fast_clock_pll(r)?)])
}

/// The fastest it may be, in kHz: the chip's fuses say.
#[must_use]
pub fn most(r: &impl Registers) -> Option<u32> {
    let limit = (r.read(regs::SKL_DFSM)? >> 23) & 3;
    Some(rates(r)?[3 - limit as usize])
}

/// The slowest that is enough for pixels at `khz`; the fastest if none is.
#[must_use]
pub fn enough(r: &impl Registers, khz: u32) -> Option<u32> {
    let rates = rates(r)?;
    Some(*rates.iter().find(|k| **k >= khz).unwrap_or(&rates[3]))
}

/// Has it run at `khz`, one of the choices, while no pipe runs
/// (`skl_set_cdclk`).
///
/// # Errors
///
/// [`Error`] if the power controller does not agree; nothing has changed then.
pub fn set(w: &(impl Registers + Write), khz: u32, pause_us: &dyn Fn(u32)) -> Result<(), Error> {
    const PREPARE: u32 = 3;
    const READY: u32 = 1;
    const TRIES: u32 = 150;
    const SELECT_AND_DECIMAL: u32 = 3 << 26 | 0x7ff;
    /// Display workaround 1183, around the change.
    const OVERRIDE: u32 = 1 << 19;
    let n = rates(w)
        .ok_or(Error::Window)?
        .iter()
        .position(|k| *k == khz)
        .ok_or(Error::Refused(0))?;
    let mut answer = Err(Error::TimedOut);
    for _ in 0..TRIES {
        answer = mailbox::read(w, DISPLAY_CLOCK, PREPARE, pause_us);
        if answer.is_ok_and(|a| a & READY != 0) {
            break;
        }
        pause_us(20);
    }
    if answer? & READY == 0 {
        return Err(Error::TimedOut);
    }

    let keep = w.read(regs::CDCLK_CTL).ok_or(Error::Window)?;
    w.write(regs::CDCLK_CTL, keep | OVERRIDE);
    let _ = w.read(regs::CDCLK_CTL);
    let none = (keep | OVERRIDE) & !SELECT_AND_DECIMAL;
    w.write(regs::CDCLK_CTL, none);
    let new = none | SELECT[n] << 26 | ((khz - 1000 + 250) / 500);
    w.write(regs::CDCLK_CTL, new);
    w.write(regs::CDCLK_CTL, new & !OVERRIDE);
    let _ = w.read(regs::CDCLK_CTL);

    // The voltage for it.
    let level = u32::try_from(n).unwrap_or(3);
    mailbox::read(w, DISPLAY_CLOCK, level, pause_us).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn as_slow_as_the_pixels_allow() {
        let m = Model::from_capture(include_str!(
            "../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt"
        ));
        assert_eq!(most(&m), Some(675_000));
        let firmwares = m.get(regs::CDCLK_CTL);
        for (khz, want) in [
            (148_500, 337_500),
            (337_501, 450_000),
            (533_250, 540_000),
            (594_000, 675_000),
        ] {
            assert_eq!(enough(&m, khz), Some(want));
        }
        m.refuse(DISPLAY_CLOCK);
        assert_eq!(set(&m, 337_500, &|_| ()), Err(Error::Refused(1)));
        assert_eq!(m.get(regs::CDCLK_CTL), firmwares);
        m.answer(DISPLAY_CLOCK, 3, 1);
        m.answer(DISPLAY_CLOCK, 0, 0);
        m.answer(DISPLAY_CLOCK, 1, 0);
        for khz in [337_500, 450_000, 675_000] {
            set(&m, khz, &|_| ()).unwrap();
            assert_eq!(display::read(&m).unwrap().cdclk_khz, khz);
        }
        // As firmware had it, to the bit.
        assert_eq!(m.get(regs::CDCLK_CTL), firmwares);
        assert_eq!(set(&m, 432_000, &|_| ()), Err(Error::Refused(0)));
        m.set(regs::SKL_DFSM, 2 << 23);
        assert_eq!(most(&m), Some(450_000));
    }
}
