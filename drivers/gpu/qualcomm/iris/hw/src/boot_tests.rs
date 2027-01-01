// SPDX-License-Identifier: BSD-2-Clause
//! A codec whose firmware answers as the specification says, or does not.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::boot::{self, Failed, Interrupt, Memory};
use crate::power::{Io, Reg, Stuck};

const INIT: Reg = Reg::Video(0xA_0048);
const STATUS: Reg = Reg::Video(0xA_004C);
const INTERRUPT_MASK: Reg = Reg::Video(0xB_0010);
const CORE_DOMAIN: Reg = Reg::Clock(0xD18);
const CORE_CLOCK: Reg = Reg::Clock(0xD34);
const CONTROLLER_DOMAIN: Reg = Reg::Clock(0xBF8);
const SOURCE_COMMAND: Reg = Reg::Clock(0xB94);

/// What the firmware does when it is started.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Firmware {
    Runs,
    Fails,
    Silent,
}

struct Fake {
    regs: RefCell<BTreeMap<Reg, u32>>,
    writes: RefCell<Vec<(Reg, u32)>>,
    firmware: Cell<Firmware>,
    /// A handshake that is never answered, by its status register.
    deaf: Cell<Option<Reg>>,
}

impl Fake {
    fn new(firmware: Firmware) -> Self {
        // Powered, with every interrupt masked.
        let regs = BTreeMap::from([
            (INTERRUPT_MASK, 0xF),
            (CORE_DOMAIN, 1 << 31),
            (CONTROLLER_DOMAIN, 1 << 31),
            (CORE_CLOCK, 1),
        ]);
        Self {
            regs: RefCell::new(regs),
            writes: RefCell::new(Vec::new()),
            firmware: Cell::new(firmware),
            deaf: Cell::new(None),
        }
    }

    fn get(&self, r: Reg) -> u32 {
        self.regs.borrow().get(&r).copied().unwrap_or(0)
    }

    fn put(&self, r: Reg, v: u32) {
        self.regs.borrow_mut().insert(r, v);
    }

    fn at(&self, r: Reg) -> usize {
        let w = self.writes.borrow();
        w.iter().position(|x| x.0 == r).unwrap_or(usize::MAX)
    }
}

impl Io for Fake {
    fn read(&self, r: Reg) -> u32 {
        self.get(r)
    }

    fn write(&self, r: Reg, v: u32) {
        self.writes.borrow_mut().push((r, v));
        let mut v = v;
        // A request, and where its answer shows.
        let answers = [
            (Reg::Video(0x1_F000), Reg::Video(0x1_F004), 3),
            (Reg::Video(0xE_0004), Reg::Video(0xE_0008), 1),
            (Reg::Video(0xB_0080), Reg::Video(0xB_0084), 1),
        ];
        for (ask, answer, bits) in answers {
            if r == ask && self.deaf.get() != Some(answer) {
                self.put(answer, v & bits);
            }
        }
        match r {
            INIT if v == 1 => {
                // It needs its queues and its failure buffer first.
                assert_eq!(self.get(Reg::Video(0xA_0050)), 1);
                assert_ne!(self.get(Reg::Video(0xA_005C)), 0);
                self.put(
                    STATUS,
                    match self.firmware.get() {
                        Firmware::Runs => 1,
                        Firmware::Fails => 2,
                        Firmware::Silent => 0,
                    },
                );
            }
            // A domain is on unless collapsed, a clock's request is taken at once.
            CORE_DOMAIN | CONTROLLER_DOMAIN => {
                v = v & !(1 << 31) | u32::from(v & 1 == 0) << 31;
            }
            SOURCE_COMMAND => v &= !1,
            _ => {}
        }
        self.put(r, v);
    }

    fn delay_us(&self, _: u32) {}
    fn barrier(&self) {}
}

const MEMORY: Memory = Memory {
    queues: 0x2580_0000,
    queues_bytes: 0x30_1000,
    failure: 0x25B0_1000,
};

#[test]
fn the_firmware_is_started_last_and_told_where_its_memory_is() {
    let f = Fake::new(Firmware::Runs);
    assert_eq!(boot::start(&f, &MEMORY), Ok(()));
    let w = f.writes.borrow();
    assert_eq!(w.last(), Some(&(INIT, 1)));
    let wrote = |r: Reg| w.iter().find(|x| x.0 == r).map(|x| x.1);
    assert_eq!(wrote(Reg::Video(0xA_0064)), Some(0x2580_0000));
    assert_eq!(wrote(Reg::Video(0xA_0068)), Some(0x30_1000));
    assert_eq!(wrote(Reg::Video(0xA_0054)), Some(0x2580_0000));
    // With the kind of the host's processors in its low bit.
    assert_eq!(wrote(Reg::Video(0xA_005C)), Some(0x25B0_1001));
    // Only the message's and the watchdog's interrupts are let through.
    assert_eq!(wrote(INTERRUPT_MASK), Some(0x3));
    assert_eq!(wrote(Reg::Video(0xB_0004)), Some(0));
    assert_eq!(wrote(Reg::Video(0xB_0024)), Some(0));
    assert_eq!(wrote(Reg::Video(0xA_0148)), Some(1));
    assert_eq!(wrote(Reg::Video(0xA_0168)), Some(0));
    drop(w);

    boot::hand_over(&f);
    assert_eq!(f.get(CORE_DOMAIN) & 2, 2);
    boot::ring(&f);
    assert_eq!(f.get(Reg::Video(0xA_0150)), 1 << 16);
}

#[test]
fn a_firmware_that_does_not_run_is_told_apart() {
    let f = Fake::new(Firmware::Fails);
    assert_eq!(boot::start(&f, &MEMORY), Err(Failed::Status(2)));
    let f = Fake::new(Firmware::Silent);
    assert_eq!(boot::start(&f, &MEMORY), Err(Failed::Silent(0)));
}

#[test]
fn what_the_interrupt_is_for() {
    let f = Fake::new(Firmware::Runs);
    let quiet = Interrupt {
        messages: false,
        failed: false,
    };
    assert_eq!(boot::interrupt(&f), quiet);
    f.put(Reg::Video(0xB_000C), 1 << 2);
    let got = boot::interrupt(&f);
    assert!(got.messages && !got.failed);
    assert_eq!(f.writes.borrow().last(), Some(&(Reg::Video(0xA_001C), 1)));
    // Each of the three signs of a firmware that failed.
    f.put(Reg::Video(0xB_000C), 1 << 3);
    assert!(boot::interrupt(&f).failed);
    f.put(Reg::Video(0xB_000C), 0);
    f.put(Reg::Video(0xC_0010), 1 << 4);
    assert!(boot::interrupt(&f).failed);
    f.put(Reg::Video(0xC_0010), 0);
    f.put(STATUS, 0x41);
    assert!(boot::interrupt(&f).failed);
}

#[test]
fn the_reason_for_a_failure_is_text_after_a_length() {
    let buffer = b"\x10\0\0\0Err_Fatal\x01 at 3\0junk";
    let mut out = [0u8; 64];
    let n = boot::reason(buffer.len(), &|at| buffer[at], &mut out);
    assert_eq!(&out[..n], b"Err_Fatal. at 3");
    // No longer than there is room for, nor than the buffer.
    let mut out = [0u8; 3];
    assert_eq!(boot::reason(buffer.len(), &|at| buffer[at], &mut out), 3);
    assert_eq!(boot::reason(6, &|at| buffer[at], &mut [0u8; 64]), 2);
}

#[test]
fn the_buses_are_stopped_before_what_clocks_them() {
    let f = Fake::new(Firmware::Runs);
    boot::start(&f, &MEMORY).unwrap();
    boot::hand_over(&f);
    f.writes.borrow_mut().clear();
    assert_eq!(boot::stop(&f), Ok(()));
    // The core's domain is the driver's again before anything else is written.
    assert_eq!(f.writes.borrow()[0].0, CORE_DOMAIN);
    assert_eq!(f.writes.borrow()[0].1 & 2, 0);
    let order = [
        Reg::Video(0x1_F000),
        Reg::Video(0xA_0160),
        CORE_CLOCK,
        Reg::Video(0xA_0168),
        Reg::Video(0xE_0004),
        Reg::Video(0xB_0080),
        Reg::Video(0xB_0078),
        Reg::Video(0xC_0034),
        Reg::Video(0xC_0038),
        SOURCE_COMMAND,
        CONTROLLER_DOMAIN,
    ];
    for pair in order.windows(2) {
        assert!(f.at(pair[0]) < f.at(pair[1]), "{pair:?}");
    }
    assert_eq!(f.get(CORE_DOMAIN) >> 31, 0);
    assert_eq!(f.get(CONTROLLER_DOMAIN) >> 31, 0);
    assert_eq!(f.get(Reg::Video(0xA_0168)), 3);
}

#[test]
fn a_bus_that_does_not_stop_is_reported_and_the_power_still_goes() {
    let f = Fake::new(Firmware::Runs);
    boot::start(&f, &MEMORY).unwrap();
    f.deaf.set(Some(Reg::Video(0xB_0084)));
    assert_eq!(boot::stop(&f), Err(Stuck("the processor's bus going idle")));
    assert_eq!(f.get(CONTROLLER_DOMAIN) >> 31, 0);
    // A core that is off already has no bus to reset.
    let f = Fake::new(Firmware::Runs);
    f.put(Reg::Video(0xB_0188), 2);
    assert_eq!(boot::stop(&f), Ok(()));
    assert_eq!(f.at(Reg::Video(0x1_F000)), usize::MAX);
}
