// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Interrupts (`i915_irq.c`, `intel_display_irq.c`): one message for the whole
//! device, a master register that says which part has something, and four
//! registers for each part: state, mask, events and enables.

use crate::display::{Pipe, hotplug_bit};
use crate::engine::Engine;
use crate::regs::PCH_PORT_HOTPLUG;
use crate::vbt::Port;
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

/// The master's bit for it.
const FROM_SOUTH: u32 = 1 << 23;
/// Port E's part of [`PCH_PORT_HOTPLUG`].
const PCH_PORT_HOTPLUG2: u32 = 0xc_403c;
/// How long a line must be down to count, and the count for half a
/// millisecond.
const FILTER: u32 = 0xc_4038;
const HALF_MS: u32 = 0x1d9;
const SOUTH_CHICKEN1: u32 = 0xc_2000;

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

/// What an engine tells: a job's number is stored; it met a command that is
/// none; there are events in its status page.
const JOB: u32 = 1 << 0;
const ERROR: u32 = 1 << 3;
const LISTS: u32 = 1 << 8;

/// Which of [`ENGINES`] an engine is told by, the shift there, and its bit in
/// the master.
const fn part(e: Engine) -> (usize, u32, u32) {
    match e {
        Engine::Render => (0, 0, 1 << 0),
        Engine::Copy => (0, 16, 1 << 1),
        Engine::Video => (1, 0, 1 << 2),
        Engine::Enhance => (3, 0, 1 << 6),
    }
}

/// What `e` is to tell the device's registers of, as its own mask has it.
pub(crate) const fn own_mask(e: Engine) -> u32 {
    !((JOB | ERROR | LISTS) << part(e).1)
}

/// Has the engines tell of what they do, from now on, or no more.
pub fn listen_engines(w: &(impl Registers + Write), on: bool) {
    let mut bits = [0; ENGINES.len()];
    for e in Engine::ALL.into_iter().filter(|_| on) {
        let (n, shift, _) = part(e);
        bits[n] |= (JOB | ERROR | LISTS) << shift;
    }
    for (register, bits) in ENGINES.into_iter().zip(bits) {
        w.write(register + MASK, u32::MAX);
        for _ in 0..2 {
            w.write(register + EVENTS, u32::MAX);
            let _ = w.read(register + EVENTS);
        }
        w.write(register + ENABLES, bits);
        w.write(register + MASK, !bits);
        let _ = w.read(register + MASK);
    }
}

/// What an engine told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Word {
    pub job: bool,
    pub error: bool,
    pub lists: bool,
}

impl Word {
    #[must_use]
    pub const fn any(self) -> bool {
        self.job || self.error || self.lists
    }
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

/// Where a port tells how its hot-plug line moved: the register, and the
/// shift to its bits: a short pulse, a long one, and, two on, the enable.
const fn pulse(p: Port) -> (u32, u32) {
    match p {
        Port::A => (PCH_PORT_HOTPLUG, 24),
        Port::B => (PCH_PORT_HOTPLUG, 0),
        Port::C => (PCH_PORT_HOTPLUG, 8),
        Port::D => (PCH_PORT_HOTPLUG, 16),
        Port::E => (PCH_PORT_HOTPLUG2, 0),
    }
}

/// Has the ports tell of what is plugged in or out, from now on
/// (`spt_hpd_irq_setup`, for the 300 series of chipsets).
pub fn watch_ports(w: &(impl Registers + Write), ports: &[Port]) {
    let bits = ports.iter().fold(0, |b, p| b | hotplug_bit(*p));
    w.write(FILTER, HALF_MS);
    w.write(SOUTH + ENABLES, bits);
    listen(w, ports);
    // Display workaround 1179: the machine hangs otherwise.
    let chicken = w.read(SOUTH_CHICKEN1).unwrap_or(0);
    w.write(SOUTH_CHICKEN1, chicken | 0xf << 8);
    for register in [PCH_PORT_HOTPLUG, PCH_PORT_HOTPLUG2] {
        let mine = ports.iter().map(|p| pulse(*p)).filter(|p| p.0 == register);
        let on = mine.fold(0, |b, (_, shift)| b | 1 << (shift + 4));
        // What it recorded goes as it is written back.
        let was = w.read(register).unwrap_or(0);
        w.write(register, was | on);
    }
}

/// Listens to `ports` again: [`take`] stops that with the first word from any,
/// so that a line that chatters costs no more than the looks at it.
pub fn listen(w: &(impl Registers + Write), ports: &[Port]) {
    let bits = ports.iter().fold(0, |b, p| b | hotplug_bit(*p));
    w.write(SOUTH + MASK, !bits);
    let _ = w.read(SOUTH + MASK);
}

/// What happened, on the pipes and at the ports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    pub pipes: [Events; 3],
    /// A port's line moved; nobody listens until [`listen`].
    pub ports: bool,
    /// The ports, by number, whose line was down for long: something was
    /// plugged in or out. A short pulse is a `DisplayPort` monitor's call.
    pub plugged: u32,
    /// By [`Engine`].
    pub engines: [Word; 4],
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

/// Takes what happened; `None` when it was not this device. The
/// message is sent on a change, so the master is off meanwhile: what comes
/// then sends another.
pub fn take(w: &(impl Registers + Write)) -> Option<Taken> {
    w.write(MASTER, 0);
    let master = w.read(MASTER)? & !MASTER_ENABLE;
    let mut taken = Taken::default();
    // All ones: the device is gone.
    let present = master != 0 && master != !MASTER_ENABLE;
    if present {
        for (p, out) in Pipe::ALL.into_iter().zip(&mut taken.pipes) {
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
    if present {
        // Two engines share a register, and events go as they are read.
        let mut read = [None; ENGINES.len()];
        for (e, out) in Engine::ALL.into_iter().zip(&mut taken.engines) {
            let (n, shift, bit) = part(e);
            if master & bit == 0 {
                continue;
            }
            if read[n].is_none() {
                let events = w.read(ENGINES[n] + EVENTS)?;
                w.write(ENGINES[n] + EVENTS, events);
                read[n] = Some(events);
            }
            let events = read[n].unwrap_or(0) >> shift;
            *out = Word {
                job: events & JOB != 0,
                error: events & ERROR != 0,
                lists: events & LISTS != 0,
            };
        }
    }
    if present && master & FROM_SOUTH != 0 {
        let events = w.read(SOUTH + EVENTS)?;
        w.write(SOUTH + EVENTS, events);
        w.write(SOUTH + MASK, u32::MAX);
        taken.ports = events != 0;
        let how = [PCH_PORT_HOTPLUG, PCH_PORT_HOTPLUG2].map(|r| (r, w.read(r).unwrap_or(0)));
        for (register, value) in how {
            w.write(register, value);
        }
        for p in Port::ALL {
            let (register, shift) = pulse(p);
            let long = |(r, v): &(u32, u32)| *r == register && v >> shift & 2 != 0;
            if events & hotplug_bit(p) != 0 && how.iter().any(long) {
                taken.plugged |= 1 << p as u32;
            }
        }
    }
    w.write(MASTER, MASTER_ENABLE);
    present.then_some(taken)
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
        let e = raise(VBLANK | 1 << 1).unwrap().pipes;
        assert!(e[1].vblank && !e[1].underrun);
        assert_eq!(e[0], Events::default());
        // Acknowledged, and the master is on again.
        assert_eq!(m.get(pipe(Pipe::B) + EVENTS), 0);
        assert_eq!(m.get(MASTER), MASTER_ENABLE);
        let e = raise(UNDERRUN | 1 << 7).unwrap().pipes;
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
        assert_eq!(raise(VBLANK | UNDERRUN), Some(Taken::default()));
    }

    #[test]
    fn a_plug() {
        let m = Model::default();
        m.set(PCH_PORT_HOTPLUG, 0x10_1010);
        let ports = [Port::B, Port::D, Port::E];
        watch_ports(&m, &ports);
        let lines = 1 << 21 | 1 << 23 | 1 << 25;
        assert_eq!(m.get(SOUTH + ENABLES), lines);
        assert_eq!(m.get(SOUTH + MASK), !lines);
        assert_eq!(m.get(PCH_PORT_HOTPLUG2), 1 << 4);
        assert_eq!(m.get(SOUTH_CHICKEN1), 0xf00);
        // A long pulse at D, a short one at B.
        m.set(MASTER, FROM_SOUTH);
        m.set(SOUTH + EVENTS, 1 << 21 | 1 << 23);
        m.set(PCH_PORT_HOTPLUG, 0x12_1011);
        let taken = Taken {
            ports: true,
            plugged: 1 << Port::D as u32,
            ..Taken::default()
        };
        // The model's master takes what is written to it.
        struct Raised<'a>(&'a Model);
        impl Registers for Raised<'_> {
            fn read(&self, o: u32) -> Option<u32> {
                Some(self.0.get(o) | if o == MASTER { FROM_SOUTH } else { 0 })
            }
        }
        impl Write for Raised<'_> {
            fn write(&self, o: u32, v: u32) {
                self.0.write(o, v);
            }
        }
        assert_eq!(take(&Raised(&m)), Some(taken));
        assert_eq!(m.get(SOUTH + MASK), u32::MAX);
        listen(&m, &ports);
        assert_eq!(m.get(SOUTH + MASK), !lines);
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
