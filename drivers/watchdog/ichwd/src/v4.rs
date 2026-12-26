// SPDX-License-Identifier: BSD-2-Clause
//! Where a TCO version 4 watchdog is.
//!
//! The SMBus function (`31:4`) says which ports the timer answers on. The
//! `NO_REBOOT` bit is in the SMBus unit's own registers, which are reached
//! through the primary-to-sideband bridge (`31:1`): a window with 64 KiB for
//! each unit. Firmware hides that bridge, so that its configuration space
//! reads as ones; it still takes writes, so it is shown for as long as its
//! address is read. Some firmware locks it away for good (the MSI PRO
//! Z690-A's): then the window is where the ACPI tables put the chipset's GPIO
//! controller, whose registers are in it too. The power management function (`31:2`) is hidden on the
//! newer chipsets as well, and then its ports are where Intel's firmware
//! always puts them.
//!
//! Behavior reference: sys/dev/ichwd/ichwd.c (`ichwd_identify`,
//! `ichwd_smb_attach`).

/// The device all of them are functions of.
pub const SLOT: u8 = 31;
/// Its functions.
pub const SIDEBAND: u8 = 1;
/// See [`SIDEBAND`].
pub const POWER: u8 = 2;
/// See [`SIDEBAND`].
pub const SMBUS: u8 = 4;

/// The SMBus function's registers: the timer's ports, and whether they are
/// decoded.
const TCOBASE: u16 = 0x50;
const TCOBASE_MASK: u32 = 0xffe0;
const TCOCTL: u16 = 0x54;
const TCO_BASE_EN: u32 = 1 << 8;
/// Bytes of the timer's ports.
pub const TCO_LEN: u16 = 0x20;

/// The bridge's registers: its window, and the byte whose low bit hides it.
const SBREG_BAR: u16 = 0x10;
const HIDE: u16 = 0xe1;
/// A 64-bit memory address register, not prefetchable.
const BAR_KIND: u32 = 0b0100;
/// The SMBus unit's General Control register in the window: unit `0xc6`,
/// register `0xc`.
const GENERAL_CONTROL: u64 = 0xc6 << 16 | 0xc;

/// The window's size, to which it is aligned, and one unit's share.
const WINDOW: u64 = 1 << 28;
const UNIT: u64 = 1 << 16;
/// The chipset's GPIO controller in the ACPI tables, and the units its
/// communities are (as the Z690-A's tables have them).
pub const GPIO: &str = "INTC1056";
const GPIO_UNITS: core::ops::RangeInclusive<u64> = 0x69..=0x6e;

/// The power management function's I/O base, and where it is by default.
const PMBASE: u16 = 0x40;
const PMBASE_MASK: u32 = 0xff00;
const PMBASE_DEFAULT: u16 = 0x1800;

/// A chipset, by its SMBus function's device ID.
#[derive(Debug)]
pub struct Chipset {
    device: u16,
    /// The watchdog's description.
    pub desc: &'static str,
    /// Its power management function may be hidden, its ports at the default.
    power_hidden: bool,
}

const fn chipset(device: u16, desc: &'static str, power_hidden: bool) -> Chipset {
    Chipset {
        device,
        desc,
        power_hidden,
    }
}

/// The chipsets with a version 4 watchdog.
const CHIPSETS: &[Chipset] = &[
    chipset(0xa1a3, "Lewisburg watchdog timer", false),
    chipset(0xa223, "Lewisburg watchdog timer", false),
    chipset(0xa323, "Cannon Lake watchdog timer", true),
    chipset(0x06a3, "Comet Lake watchdog timer", true),
    chipset(0x9d23, "Sunrise Point-LP watchdog timer", false),
    chipset(0x19df, "Intel Atom C3000 watchdog timer", false),
    // Not in FreeBSD: the 600 and 700 series, one datasheet (680836).
    chipset(0x7aa3, "Alder Lake watchdog timer", true),
    chipset(0x7a23, "Raptor Lake watchdog timer", true),
];

/// Another function's configuration space.
pub trait Config {
    /// Reads the dword at `offset`; ones if the function is not there.
    fn read32(&self, offset: u16) -> u32;
    /// Writes the byte at `offset`.
    fn write8(&self, offset: u16, v: u8);
}

/// Where a watchdog's registers are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The timer's ports, [`TCO_LEN`] of them.
    pub tco: u16,
    /// The SMI registers' ports, [`crate::SMI_LEN`] of them.
    pub smi: u16,
    /// General Control, four bytes of memory.
    pub control: u64,
}

/// Why a chipset with a watchdog does not give it to us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Firmware did not turn the timer's ports on.
    Ports,
    /// The bridge did not show its window.
    Sideband,
    /// The power management function is not there, or has no ports.
    Power,
}

impl core::fmt::Display for Missing {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Ports => "firmware has not enabled its ports",
            Self::Sideband => "the sideband bridge has no address",
            Self::Power => "unable to find Power Management device",
        })
    }
}

/// The chipset whose SMBus function is `smbus`.
pub fn find(smbus: &impl Config) -> Option<&'static Chipset> {
    let id = smbus.read32(0);
    CHIPSETS
        .iter()
        .find(|c| id == u32::from(c.device) << 16 | 0x8086)
}

/// Finds the registers of `chipset`'s watchdog. `gpio` is the memory (base
/// and length) of the [`GPIO`] controller, if the tables have one.
pub fn place(
    chipset: &Chipset,
    gpio: &[(u64, u64)],
    smbus: &impl Config,
    sideband: &impl Config,
    power: &impl Config,
) -> Result<Place, Missing> {
    let port = |v: u32| u16::try_from(v).ok().filter(|&p| p != 0);
    if smbus.read32(TCOCTL) & TCO_BASE_EN == 0 {
        return Err(Missing::Ports);
    }
    let tco = port(smbus.read32(TCOBASE) & TCOBASE_MASK).ok_or(Missing::Ports)?;
    let base = if power.read32(0) != u32::MAX {
        port(power.read32(PMBASE) & PMBASE_MASK).ok_or(Missing::Power)?
    } else if chipset.power_hidden {
        PMBASE_DEFAULT
    } else {
        return Err(Missing::Power);
    };
    Ok(Place {
        tco,
        smi: base + crate::SMI_OFFSET,
        control: window(sideband)
            .or_else(|| window_of(gpio))
            .ok_or(Missing::Sideband)?
            + GENERAL_CONTROL,
    })
}

/// The address of the bridge's window, showing the bridge while it is read
/// if it is hidden.
fn window(sideband: &impl Config) -> Option<u64> {
    let hidden = sideband.read32(0) == u32::MAX;
    if hidden {
        sideband.write8(HIDE, 0);
    }
    let low = sideband.read32(SBREG_BAR);
    let high = sideband.read32(SBREG_BAR + 4);
    if hidden {
        sideband.write8(HIDE, 1);
    }
    let base = u64::from(high) << 32 | u64::from(low & !0xf);
    // All ones (no bridge) has another kind.
    (low & 0xf == BAR_KIND && base != 0).then_some(base)
}

/// The window that all of the GPIO controller's memory is in, if each part of
/// it is one of its units: the driver writes there, so nothing is guessed.
fn window_of(gpio: &[(u64, u64)]) -> Option<u64> {
    let base = gpio.first()?.0 & !(WINDOW - 1);
    let unit = |&(at, len): &(u64, u64)| {
        len == UNIT
            && at.is_multiple_of(UNIT)
            && at
                .checked_sub(base)
                .is_some_and(|off| GPIO_UNITS.contains(&(off / UNIT)))
    };
    (base != 0 && gpio.iter().all(unit)).then_some(base)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::*;

    /// A function's configuration space, which its hide bit covers.
    #[derive(Default)]
    struct Fake {
        regs: Mutex<BTreeMap<u16, u32>>,
        writes: Mutex<std::vec::Vec<(u16, u8)>>,
        /// It does not answer whatever is written.
        gone: bool,
    }

    impl Fake {
        fn new(regs: &[(u16, u32)]) -> Self {
            Self {
                regs: Mutex::new(regs.iter().copied().collect()),
                ..Self::default()
            }
        }
        fn gone() -> Self {
            Self {
                gone: true,
                ..Self::default()
            }
        }
        fn hidden(&self) -> bool {
            self.regs.lock().unwrap().get(&0xe0).copied().unwrap_or(0) & 0x100 != 0
        }
    }

    impl Config for Fake {
        fn read32(&self, offset: u16) -> u32 {
            if self.gone || self.hidden() {
                return u32::MAX;
            }
            self.regs.lock().unwrap().get(&offset).copied().unwrap_or(0)
        }
        fn write8(&self, offset: u16, v: u8) {
            self.writes.lock().unwrap().push((offset, v));
            let shift = 8 * u32::from(offset & 3);
            let mut regs = self.regs.lock().unwrap();
            let reg = regs.entry(offset & !3).or_default();
            *reg = *reg & !(0xff << shift) | u32::from(v) << shift;
        }
    }

    /// The MSI PRO Z690-A's SMBus function, as FreeBSD reads it there.
    fn z690a() -> Fake {
        Fake::new(&[(0, 0x7aa3_8086), (0x50, 0x401), (0x54, 0x101)])
    }

    /// The bridge as firmware leaves it: hidden.
    fn bridge(low: u32, high: u32) -> Fake {
        Fake::new(&[(0, 0x7aa0_8086), (0x10, low), (0x14, high), (0xe0, 0x100)])
    }

    #[test]
    fn finds_the_z690a_watchdog_and_hides_the_bridge_again() {
        let (smbus, sideband) = (z690a(), bridge(0xe000_0004, 0));
        let chipset = find(&smbus).unwrap();
        assert_eq!(chipset.desc, "Alder Lake watchdog timer");
        assert_eq!(
            place(chipset, &[], &smbus, &sideband, &Fake::gone()),
            Ok(Place {
                tco: 0x400,
                smi: 0x1830,
                control: 0xe0c6_000c,
            })
        );
        assert!(sideband.hidden());
        assert_eq!(*sideband.writes.lock().unwrap(), [(0xe1, 0), (0xe1, 1)]);
    }

    /// The Z690-A's GPIO controller, as its tables describe it.
    const Z690A_GPIO: [(u64, u64); 5] = [
        (0xe06e_0000, 0x1_0000),
        (0xe06d_0000, 0x1_0000),
        (0xe06b_0000, 0x1_0000),
        (0xe06a_0000, 0x1_0000),
        (0xe069_0000, 0x1_0000),
    ];

    #[test]
    fn a_bridge_locked_away_is_found_by_the_gpio_controller() {
        let smbus = z690a();
        let with = |gpio: &[(u64, u64)]| {
            place(
                find(&smbus).unwrap(),
                gpio,
                &smbus,
                &Fake::gone(),
                &Fake::gone(),
            )
            .map(|place| place.control)
        };
        assert_eq!(with(&Z690A_GPIO), Ok(0xe0c6_000c));
        // Anything unlike the controller's units says nothing of a window.
        for odd in [
            (0xe06e_0000, 0x1000),
            (0xe06e_1000, 0x1_0000),
            (0xe0c6_0000, 0x1_0000),
            (0xf06e_0000, 0x1_0000),
            (0xd06e_0000, 0x1_0000),
        ] {
            let mut gpio = Z690A_GPIO;
            gpio[2] = odd;
            assert_eq!(with(&gpio), Err(Missing::Sideband), "{odd:x?}");
        }
        assert_eq!(with(&[(0x6e_0000, 0x1_0000)]), Err(Missing::Sideband));
    }

    #[test]
    fn leaves_a_visible_bridge_visible() {
        let smbus = z690a();
        let sideband = Fake::new(&[(0, 0x7aa0_8086), (0x10, 0x4), (0x14, 0x40)]);
        let place = place(find(&smbus).unwrap(), &[], &smbus, &sideband, &Fake::gone()).unwrap();
        assert_eq!(place.control, 0x40_00c6_000c);
        assert!(sideband.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn reads_the_power_function_where_it_shows() {
        let smbus = Fake::new(&[(0, 0xa1a3_8086), (0x50, 0x401), (0x54, 0x100)]);
        let chipset = find(&smbus).unwrap();
        let at = |power: &Fake| {
            place(chipset, &[], &smbus, &bridge(0xfd00_0004, 0), power).map(|place| place.smi)
        };
        assert_eq!(
            at(&Fake::new(&[(0, 0xa1a1_8086), (0x40, 0x501)])),
            Ok(0x530)
        );
        assert_eq!(at(&Fake::new(&[(0, 0xa1a1_8086)])), Err(Missing::Power));
        assert_eq!(at(&Fake::gone()), Err(Missing::Power), "not known hidden");
    }

    #[test]
    fn refuses_what_firmware_did_not_set_up() {
        let chipset = find(&z690a()).unwrap();
        let try_with = |smbus: &Fake, sideband: &Fake| {
            place(chipset, &[], smbus, sideband, &Fake::gone()).unwrap_err()
        };
        let good = bridge(0xe000_0004, 0);
        for regs in [[(0x50, 0x401), (0x54, 0x1)], [(0x50, 0x1), (0x54, 0x101)]] {
            assert_eq!(try_with(&Fake::new(&regs), &good), Missing::Ports);
        }
        for sideband in [Fake::gone(), bridge(0x4, 0), bridge(0, 0)] {
            assert_eq!(try_with(&z690a(), &sideband), Missing::Sideband);
        }
    }

    #[test]
    fn knows_only_intels_smbus_functions() {
        assert!(find(&Fake::gone()).is_none());
        assert!(find(&Fake::new(&[(0, 0x7aa3_1022)])).is_none());
        for (i, a) in CHIPSETS.iter().enumerate() {
            assert!(CHIPSETS[i + 1..].iter().all(|b| b.device != a.device));
            assert!(crate::CHIPSETS.iter().all(|b| b.0 != a.device));
        }
    }
}
