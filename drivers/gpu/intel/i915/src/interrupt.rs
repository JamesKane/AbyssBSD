// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Interrupts (`i915_irq.c`, `intel_display_irq.c`): one message for the whole
//! device, a master register that says which part has something, and four
//! registers for each part: state, mask, events and enables.

use crate::display::Pipe;
use crate::{Registers, Write};

const MASTER: u32 = 0x4_4200;
const MASTER_ENABLE: u32 = 1 << 31;

/// Each part's first register; the engines', then a pipe's, then the rest.
const ENGINES: [u32; 4] = [0x4_4300, 0x4_4310, 0x4_4320, 0x4_4330];
const PIPE: u32 = 0x4_4400;
const PORTS: u32 = 0x4_4440;
const MISC: u32 = 0x4_4460;
const POWER: u32 = 0x4_44e0;
/// The south display, in the chipset.
const SOUTH: u32 = 0xc_4000;

const MASK: u32 = 4;
const EVENTS: u32 = 8;
const ENABLES: u32 = 12;

const VBLANK: u32 = 1 << 0;
const UNDERRUN: u32 = 1 << 31;
/// A plane or the cursor read an address the global table does not map.
const FAULT: u32 = 0xf << 7 | 1 << 11;

const fn pipe(p: Pipe) -> u32 {
    PIPE + p as u32 * 0x10
}

/// Turns every interrupt off and forgets what was pending. `power_well_2`:
/// the pipes' registers answer.
pub fn reset(w: &(impl Registers + Write), power_well_2: bool) {
    w.write(MASTER, 0);
    let _ = w.read(MASTER);
    let pipes = Pipe::ALL.map(pipe).into_iter().filter(|_| power_well_2);
    for part in ENGINES
        .into_iter()
        .chain(pipes)
        .chain([PORTS, MISC, POWER, SOUTH])
    {
        w.write(part + MASK, u32::MAX);
        let _ = w.read(part + MASK);
        w.write(part + ENABLES, 0);
        // Twice: a second event can wait behind the first.
        for _ in 0..2 {
            w.write(part + EVENTS, u32::MAX);
            let _ = w.read(part + EVENTS);
        }
    }
}

/// Lets the device send its message.
pub fn enable(w: &(impl Registers + Write)) {
    w.write(MASTER, MASTER_ENABLE);
    let _ = w.read(MASTER);
}

/// What a pipe should tell of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    pub vblank: bool,
    /// Underruns and faults.
    pub errors: bool,
}

/// Sets what `p` tells of. An event not wanted is still recorded.
pub fn want(w: &(impl Registers + Write), p: Pipe, wanted: Wanted) {
    let bits =
        if wanted.vblank { VBLANK } else { 0 } | if wanted.errors { UNDERRUN | FAULT } else { 0 };
    w.write(pipe(p) + ENABLES, VBLANK | UNDERRUN | FAULT);
    w.write(pipe(p) + MASK, !bits);
    let _ = w.read(pipe(p) + MASK);
}

/// Forgets a vertical blanking recorded while nobody wanted it.
pub fn forget_vblank(w: &impl Write, p: Pipe) {
    w.write(pipe(p) + EVENTS, VBLANK);
}

/// Forgets errors recorded meanwhile: a pipe that starts or stops has some.
pub fn forget_errors(w: &impl Write, p: Pipe) {
    w.write(pipe(p) + EVENTS, UNDERRUN | FAULT);
}

/// What happened on a pipe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Events {
    pub vblank: bool,
    /// A plane found its part of the buffer empty.
    pub underrun: bool,
    /// A plane read an address that is not mapped.
    pub fault: bool,
}

/// Takes what happened, by pipe; `None` when it was not this device. The
/// message is sent on a change, so the master is off meanwhile: what comes
/// then sends another.
pub fn take(w: &(impl Registers + Write)) -> Option<[Events; 3]> {
    w.write(MASTER, 0);
    let master = w.read(MASTER)? & !MASTER_ENABLE;
    let mut out = [Events::default(); 3];
    // All ones: the device is gone.
    let present = master != 0 && master != !MASTER_ENABLE;
    if present {
        for (p, out) in Pipe::ALL.into_iter().zip(&mut out) {
            if master & 1 << (16 + p as u32) == 0 {
                continue;
            }
            let events = w.read(pipe(p) + EVENTS)?;
            w.write(pipe(p) + EVENTS, events);
            let wanted = events & !w.read(pipe(p) + MASK)?;
            *out = Events {
                vblank: wanted & VBLANK != 0,
                underrun: wanted & UNDERRUN != 0,
                fault: wanted & FAULT != 0,
            };
        }
    }
    w.write(MASTER, MASTER_ENABLE);
    present.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn a_vertical_blanking() {
        let m = Model::default();
        reset(&m, true);
        assert_eq!(m.get(MASTER), 0);
        assert_eq!(m.get(PIPE + MASK), u32::MAX);
        enable(&m);
        assert_eq!(take(&m), None);
        want(
            &m,
            Pipe::B,
            Wanted {
                vblank: true,
                errors: true,
            },
        );
        // The model does not set the master's bit by itself.
        let raise = |bits| {
            m.set(pipe(Pipe::B) + EVENTS, bits);
            struct Raised<'a>(&'a Model);
            impl Registers for Raised<'_> {
                fn read(&self, o: u32) -> Option<u32> {
                    let pending = u32::from(self.0.get(pipe(Pipe::B) + EVENTS) != 0) << 17;
                    Some(self.0.get(o) | if o == MASTER { pending } else { 0 })
                }
            }
            impl Write for Raised<'_> {
                fn write(&self, o: u32, v: u32) {
                    self.0.write(o, v);
                }
            }
            take(&Raised(&m))
        };
        let e = raise(VBLANK | 1 << 1).unwrap();
        assert!(e[1].vblank && !e[1].underrun);
        assert_eq!(e[0], Events::default());
        // Acknowledged, and the master is on again.
        assert_eq!(m.get(pipe(Pipe::B) + EVENTS), 0);
        assert_eq!(m.get(MASTER), MASTER_ENABLE);
        let e = raise(UNDERRUN | 1 << 7).unwrap();
        assert!(!e[1].vblank && e[1].underrun && e[1].fault);
        // Masked: taken, but not told.
        want(
            &m,
            Pipe::B,
            Wanted {
                vblank: false,
                errors: false,
            },
        );
        assert_eq!(raise(VBLANK | UNDERRUN), Some([Events::default(); 3]));
    }

    #[test]
    fn a_device_that_is_gone() {
        struct Gone;
        impl Registers for Gone {
            fn read(&self, _: u32) -> Option<u32> {
                Some(u32::MAX)
            }
        }
        impl Write for Gone {
            fn write(&self, _: u32, _: u32) {}
        }
        assert_eq!(take(&Gone), None);
    }

    #[test]
    fn pipes_without_power_are_left_alone() {
        let m = Model::default();
        reset(&m, false);
        let log = m.take_log();
        assert!(log.iter().all(|(o, _)| !(0x4_4400..0x4_4430).contains(o)));
    }
}
