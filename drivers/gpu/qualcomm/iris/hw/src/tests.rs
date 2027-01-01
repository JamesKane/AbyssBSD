// SPDX-License-Identifier: BSD-2-Clause
//! A video clock controller that answers as the specification says, and a codec that must
//! not be read before it has power and clocks.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::power::{self, Io, Reg, Stuck};

const PLL_MODE: Reg = Reg::Clock(0x42C);
const PLL_L: Reg = Reg::Clock(0x430);
const PLL_USER: Reg = Reg::Clock(0x438);
const PLL_RUN: Reg = Reg::Clock(0x464);
const PLL_ALPHA: Reg = Reg::Clock(0x46C);
const SOURCE_COMMAND: Reg = Reg::Clock(0xB94);
const SOURCE_CONFIG: Reg = Reg::Clock(0xB98);
const CONTROLLER_DOMAIN: Reg = Reg::Clock(0xBF8);
const CONTROLLER_CLOCK: Reg = Reg::Clock(0xC34);
const CORE_DOMAIN: Reg = Reg::Clock(0xD18);
const CORE_CLOCK: Reg = Reg::Clock(0xD34);
const VERSION: Reg = Reg::Video(0xB_0000);
const REGISTER_BUS_CLOCK: Reg = Reg::Global(0x04);
const BUS_CLOCK: Reg = Reg::Global(0x10);
const REGISTER_REFERENCE_CLOCK: Reg = Reg::Global(0x28);

/// The hardware as boot firmware leaves it: both domains collapsed, every clock off, the
/// PLL in reset.
struct Fake {
    regs: RefCell<BTreeMap<Reg, u32>>,
    writes: RefCell<Vec<(Reg, u32)>>,
    /// A domain that never comes on, by its register.
    dead_domain: Cell<Option<Reg>>,
    locks: Cell<bool>,
}

impl Fake {
    fn new() -> Self {
        let regs = BTreeMap::from([
            (CONTROLLER_DOMAIN, 1),
            (CORE_DOMAIN, 1),
            (BUS_CLOCK, 1 << 31),
            (CONTROLLER_CLOCK, 1 << 31),
            (CORE_CLOCK, 1 << 31),
        ]);
        Self {
            regs: RefCell::new(regs),
            writes: RefCell::new(Vec::new()),
            dead_domain: Cell::new(None),
            locks: Cell::new(true),
        }
    }

    fn get(&self, r: Reg) -> u32 {
        self.regs.borrow().get(&r).copied().unwrap_or(0)
    }

    fn put(&self, r: Reg, v: u32) {
        self.regs.borrow_mut().insert(r, v);
    }

    fn running(&self, clock: Reg) -> bool {
        self.get(clock) & (1 << 31 | 1) == 1
    }

    fn on(&self, domain: Reg) -> bool {
        self.get(domain) & 1 << 31 != 0
    }

    /// Whether the clocks' source runs: the crystal always, the PLL while it puts out.
    fn source_runs(&self) -> bool {
        self.get(SOURCE_CONFIG) == 0 || self.pll_runs()
    }

    fn pll_runs(&self) -> bool {
        let mode = self.get(PLL_MODE);
        mode & (1 << 31 | 1) == (1 << 31 | 1) && self.get(PLL_USER) & 1 != 0
    }
}

impl Io for Fake {
    fn read(&self, r: Reg) -> u32 {
        if !matches!(r, Reg::Global(_)) {
            assert!(
                self.get(REGISTER_BUS_CLOCK) & self.get(REGISTER_REFERENCE_CLOCK) & 1 != 0,
                "the video block read without its register bus clocks: the machine resets"
            );
        }
        if let Reg::Video(_) = r {
            assert!(
                self.on(CONTROLLER_DOMAIN)
                    && self.on(CORE_DOMAIN)
                    && self.running(BUS_CLOCK)
                    && self.running(CONTROLLER_CLOCK)
                    && self.running(CORE_CLOCK)
                    && self.pll_runs()
                    && self.get(SOURCE_CONFIG) == 0x101,
                "the codec read without power or a clock: the machine resets"
            );
            assert_eq!(r, VERSION);
            return power::SC8280XP_VERSION;
        }
        self.get(r)
    }

    fn write(&self, r: Reg, v: u32) {
        self.writes.borrow_mut().push((r, v));
        assert!(
            !matches!(r, Reg::Video(_)),
            "nothing of the codec is written"
        );
        if !matches!(r, Reg::Global(_)) {
            assert!(
                self.get(REGISTER_BUS_CLOCK) & self.get(REGISTER_REFERENCE_CLOCK) & 1 != 0,
                "the video block written without its register bus clocks"
            );
        }
        let mut v = v;
        match r {
            CONTROLLER_DOMAIN | CORE_DOMAIN => {
                // A domain comes on only while its clocks' source runs.
                let dead = self.dead_domain.get() == Some(r) || !self.source_runs();
                v &= !(1 << 31);
                if v & 1 == 0 && !dead {
                    v |= 1 << 31;
                }
            }
            BUS_CLOCK | CONTROLLER_CLOCK | CORE_CLOCK => {
                v &= !(1 << 31);
                if v & 1 == 0 {
                    v |= 1 << 31;
                }
            }
            PLL_MODE => {
                v &= !(1 << 31 | 1 << 13);
                if v & 1 << 14 != 0 {
                    v |= 1 << 13;
                }
                if self.locks.get() && v & 1 << 2 != 0 && self.get(PLL_RUN) == 1 {
                    v |= 1 << 31;
                }
            }
            PLL_RUN => {
                let mode = self.get(PLL_MODE) & !(1 << 31);
                let locked = self.locks.get() && v == 1 && mode & 1 << 2 != 0;
                self.put(PLL_MODE, mode | u32::from(locked) << 31);
            }
            // Taken only from a source that runs.
            SOURCE_COMMAND if self.source_runs() => v &= !1,
            _ => {}
        }
        self.put(r, v);
    }

    fn delay_us(&self, _: u32) {}

    fn barrier(&self) {}
}

#[test]
fn the_codec_comes_up_and_says_its_version() {
    let f = Fake::new();
    assert_eq!(power::up(&f), Ok(power::SC8280XP_VERSION));
    // 1599 MHz, with the domains' state kept and under the driver's control.
    assert_eq!((f.get(PLL_L), f.get(PLL_ALPHA)), (0x53, 0x4800));
    for d in [CONTROLLER_DOMAIN, CORE_DOMAIN] {
        assert_eq!(f.get(d) & (1 << 11 | 1 << 1 | 1), 1 << 11);
    }
    assert_eq!((f.get(Reg::Clock(0xC54)), f.get(Reg::Clock(0xD54))), (1, 2));
}

#[test]
fn it_goes_down_and_comes_up_again_without_a_new_multiplier() {
    let f = Fake::new();
    power::up(&f).unwrap();
    assert_eq!(power::down(&f), Ok(()));
    // The register bus clocks stay.
    assert_eq!(power::register_clocks(&f), (1, 1));
    assert!(!f.on(CONTROLLER_DOMAIN) && !f.on(CORE_DOMAIN));
    for c in [BUS_CLOCK, CONTROLLER_CLOCK, CORE_CLOCK] {
        assert!(!f.running(c));
        assert_eq!(f.get(c) & 1 << 2, 0, "left out of reset");
    }
    assert!(!f.pll_runs());
    assert_eq!(
        f.get(SOURCE_CONFIG),
        0,
        "the clocks' source is the crystal again"
    );
    f.writes.borrow_mut().clear();
    assert_eq!(power::up(&f), Ok(power::SC8280XP_VERSION));
    assert!(!f.writes.borrow().iter().any(|w| w.0 == PLL_L));
}

#[test]
fn a_pll_out_of_reset_is_told_to_take_another_multiplier() {
    let f = Fake::new();
    f.put(PLL_MODE, 1 << 2);
    f.put(PLL_L, 0x25);
    f.put(PLL_ALPHA, 0x8000);
    assert_eq!(power::up(&f), Ok(power::SC8280XP_VERSION));
    let writes = f.writes.borrow();
    let take = writes
        .iter()
        .position(|w| w.0 == PLL_MODE && w.1 & 1 << 14 != 0);
    let l = writes.iter().position(|w| *w == (PLL_L, 0x53));
    assert!(l.is_some() && take > l);
    assert_eq!(f.get(PLL_MODE) & 1 << 14, 0);
}

#[test]
fn what_does_not_come_ends_it_before_the_codec_is_read() {
    let f = Fake::new();
    f.dead_domain.set(Some(CONTROLLER_DOMAIN));
    assert_eq!(power::register_clocks(&f), (0, 0));
    assert_eq!(power::up(&f), Err(Stuck("the controller's domain")));
    assert!(!f.writes.borrow().iter().any(|w| w.0 == BUS_CLOCK));

    let f = Fake::new();
    f.locks.set(false);
    assert_eq!(power::up(&f), Err(Stuck("the PLL's lock")));
    assert_eq!(
        f.get(PLL_MODE) & 1,
        0,
        "no output from a PLL that is not locked"
    );

    let f = Fake::new();
    f.dead_domain.set(Some(CORE_DOMAIN));
    assert_eq!(power::up(&f), Err(Stuck("the core's domain")));
}
