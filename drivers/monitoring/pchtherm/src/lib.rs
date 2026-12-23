// SPDX-License-Identifier: BSD-2-Clause
//! `pchtherm`: the thermal sensor in Intel's platform controller hubs, a
//! PCI function of its own from Haswell's chipsets to Comet Lake's.
//!
//! Every node is under `dev.pchtherm.N`; temperatures are deciKelvin (the
//! `IK` format, which `sysctl` prints in Celsius):
//!
//! - `temperature`: the reading.
//! - `t0temp`, `t1temp`, `t2temp`: where throttling levels begin.
//! - `ctt`: the catastrophic trip point, where the hub cuts the power.
//! - `pmtemp`, `pmtime`: below this temperature the sensor sleeps, for so
//!   many seconds at a time.
//! - `pch_hot_level`, `tahv`, `talv`: the hot and alert levels, where the
//!   firmware uses them or left them open.
//!
//! The driver only reports. It writes one register, to turn on a sensor
//! that firmware left off and did not lock.
//!
//! Behavior reference: sys/dev/intel/pchtherm.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx, StopReason,
};
use devtree::ids::PciId;
use pci::bus::PciChild;
use regs::Bytes;
use sysctl::Number;

/// The registers, by offset.
mod reg {
    pub(super) const TEMP: usize = 0x00;
    pub(super) const TSC: usize = 0x04;
    pub(super) const TSEL: usize = 0x08;
    pub(super) const TSREL: usize = 0x0a;
    pub(super) const TSMIC: usize = 0x0c;
    pub(super) const CTT: usize = 0x10;
    pub(super) const TAHV: usize = 0x14;
    pub(super) const TALV: usize = 0x18;
    pub(super) const TSPM: usize = 0x1c;
    pub(super) const TL: usize = 0x40;
    pub(super) const TL2: usize = 0x50;
    pub(super) const PHL: usize = 0x60;
    pub(super) const PHLC: usize = 0x62;
}

/// A control register's function is on.
const ENABLE: u8 = 1;
/// A control register is locked until the next reset.
const LOCKDOWN: u8 = 0x80;

/// The parts FreeBSD knows, by device ID.
const KNOWN: [(u16, &str); 11] = [
    (0x9c24, "Haswell"),
    (0x8c24, "Haswell"),
    (0x9ca4, "Wildcat Point"),
    (0x9d31, "Skylake PCH"),
    (0xa131, "Skylake PCH 100"),
    (0x9df9, "CannonLake-LP"),
    (0xa379, "CannonLake-H"),
    (0x02f9, "CometLake-LP"),
    (0x06f9, "CometLake-H"),
    (0xa1b1, "Lewisburg"),
    (0x8d24, "Wellsburg"),
];

const PCI_IDS: [PciId; KNOWN.len()] = {
    let mut ids = [PciId::device(0x8086, 0); KNOWN.len()];
    let mut i = 0;
    while i < KNOWN.len() {
        ids[i] = PciId::device(0x8086, KNOWN[i].0);
        i += 1;
    }
    ids
};

/// A temperature field (half degrees from -50 °C) in deciKelvin
/// (`PCHTHERM_TEMP_TO_IK`).
#[must_use]
pub fn deci_kelvin(field: u32) -> i32 {
    i32::try_from(field & 0x1ff).unwrap_or(0) * 5 + 2231
}

/// Where a temperature is: a 16-bit register, or a field of the
/// throttling levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    Register(usize),
    Level(u32),
}

/// One sysctl leaf.
type Leaf = (&'static str, &'static str, Source);

/// What the registers held when the driver attached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Setup {
    tsel: u8,
    tsc: u8,
    tsrel: u8,
    tsmic: u8,
    tspm: u16,
    tl: u32,
    tl2: u16,
    phlc: u16,
    tahv: u16,
    talv: u16,
}

impl Setup {
    fn read(regs: &MmioGrant<Bytes>) -> Self {
        Self {
            tsel: regs.read8(reg::TSEL),
            tsc: regs.read8(reg::TSC),
            tsrel: regs.read8(reg::TSREL),
            tsmic: regs.read8(reg::TSMIC),
            tspm: regs.read16(reg::TSPM),
            tl: regs.read32(reg::TL),
            tl2: regs.read16(reg::TL2),
            phlc: regs.read16(reg::PHLC),
            tahv: regs.read16(reg::TAHV),
            talv: regs.read16(reg::TALV),
        }
    }

    /// How long the sensor sleeps, in seconds.
    fn sleep_seconds(&self) -> u32 {
        1 << ((self.tspm >> 9) & 7)
    }

    /// The temperatures to show: not a hot level that is on, nor levels
    /// that are locked and unset, as FreeBSD has it.
    fn leaves(&self) -> Vec<Leaf> {
        let mut v = alloc::vec![
            (
                "pmtemp",
                "Thermal sensor idle temperature",
                Source::Register(reg::TSPM),
            ),
            ("t0temp", "T0 temperature", Source::Level(0)),
            ("t1temp", "T1 temperature", Source::Level(10)),
            ("t2temp", "T2 temperature", Source::Level(20)),
        ];
        let mut add = |shown: bool, name, descr, at| {
            if shown {
                v.push((name, descr, Source::Register(at)));
            }
        };
        let open = self.tsel & LOCKDOWN == 0;
        add(
            self.phlc & 1 == 0,
            "pch_hot_level",
            "PCH Hot level Temperature",
            reg::PHL,
        );
        add(true, "temperature", "Current temperature", reg::TEMP);
        add(
            open || self.tahv != 0,
            "tahv",
            "Alert High temperature",
            reg::TAHV,
        );
        add(
            open || self.talv != 0,
            "talv",
            "Alert Low temperature",
            reg::TALV,
        );
        add(
            self.tsc & LOCKDOWN == 0 || self.tsc & ENABLE != 0,
            "ctt",
            "Catastrophic Trip Point",
            reg::CTT,
        );
        v
    }

    /// The `bootverbose` lines.
    fn report(&self) -> Vec<String> {
        let state = |what: &str, v: u8| {
            let locked = if v & LOCKDOWN != 0 { "Locked" } else { "" };
            let on = if v & ENABLE != 0 { "En" } else { "Dis" };
            alloc::format!("{what} {locked} {on}able")
        };
        alloc::vec![
            state("Catastrophic Power Down", self.tsc),
            state("SMBus report", self.tsrel),
            state("SMI on alert", self.tsmic),
            flags(
                "TSPM:",
                u32::from(self.tspm >> 13),
                &["Lock", "DTSS0EN", "DSSOC0"],
            ),
            alloc::format!("MAX Thermal Sensor Shutdown Time {}s", self.sleep_seconds()),
            flags("Throttling", self.tl >> 29, &["Lock", "TT13EN", "TTEN"]),
            flags("TL2 flag", u32::from(self.tl2 >> 14), &["Lock", "PMCTEN"]),
        ]
    }
}

/// `what` with `v` in octal and the names of its set bits, the highest
/// first (`printf`'s `%b`).
fn flags(what: &str, v: u32, names: &[&str]) -> String {
    let set: Vec<&str> = names
        .iter()
        .rev()
        .enumerate()
        .filter(|(bit, _)| v & (1 << bit) != 0)
        .map(|(_, n)| *n)
        .rev()
        .collect();
    if set.is_empty() {
        return alloc::format!("{what} {v:o}");
    }
    alloc::format!("{what} {v:o}<{}>", set.join(","))
}

/// `pchthermN`.
#[derive(Debug)]
pub struct PchTherm {
    regs: Arc<MmioGrant<Bytes>>,
    /// `None` if there is no sensor to read.
    setup: Option<Setup>,
    unit: u32,
}

/// Turns the sensor on if it is off. The error is why it cannot be read.
fn enable(regs: &MmioGrant<Bytes>, say: &dyn Fn(&str)) -> Result<(), &'static str> {
    let on = regs.read8(reg::TSEL);
    if on & ENABLE != 0 {
        return Ok(());
    }
    if on & LOCKDOWN != 0 {
        return Err("Sensor not available");
    }
    say("Enabling Sensor");
    regs.write8(reg::TSEL, ENABLE);
    if regs.read8(reg::TSEL) & ENABLE == 0 {
        return Err("Sensor enable failed");
    }
    Ok(())
}

impl Driver for PchTherm {
    const NAME: &'static str = "pchtherm";
    const IDS: Ids = Ids::Pci(&PCI_IDS);

    fn describe(ident: &Ident) -> String {
        let part = match ident {
            Ident::Pci(i, _, _) => KNOWN.iter().find(|k| k.0 == i.device),
            _ => None,
        };
        alloc::format!("{} Thermal Subsystem", part.map_or("Intel PCH", |k| k.1))
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let child = cx.bus_data_arc::<PciChild>().ok_or(AttachError::Decline)?;
        child.enable_memory();
        let regs = cx.mmio_bytes(0)?;
        let unit = cx.unit();
        let say = |line: &str| bus::manager().log(format_args!("pchtherm{unit}: {line}"));
        let setup = match enable(&regs, &say) {
            Ok(()) => Some(Setup::read(&regs)),
            Err(why) => {
                say(why);
                None
            }
        };
        if let Some(s) = setup.filter(|_| bus::bootverbose()) {
            s.report().iter().for_each(|l| say(l));
        }
        Ok(Self {
            regs: Arc::new(regs),
            setup,
            unit,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let Some(setup) = self.setup else {
            return Ok(());
        };
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, self.unit) else {
                return;
            };
            for (name, descr, from) in setup.leaves() {
                let regs = Arc::clone(&self.regs);
                let read = move || {
                    deci_kelvin(match from {
                        Source::Register(at) => u32::from(regs.read16(at)),
                        Source::Level(shift) => regs.read32(reg::TL) >> shift,
                    })
                };
                let _ = t.add_query(
                    node,
                    Number::Auto,
                    name,
                    descr,
                    ctltype::INT | ctlflag::RD | ctlflag::MPSAFE,
                    "IK",
                    read_only(move || read().to_ne_bytes()),
                );
            }
            let _ = t.add_query(
                node,
                Number::Auto,
                "pmtime",
                "Thermal sensor idle duration",
                ctltype::UINT | ctlflag::RD | ctlflag::MPSAFE,
                "IU",
                read_only(move || setup.sleep_seconds().to_ne_bytes()),
            );
        });
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {}
}

/// A leaf that can only be read.
fn read_only(f: impl Fn() -> [u8; 4] + Send + Sync + 'static) -> sysctl::QueryFn {
    Arc::new(move |written, out| {
        if written.is_some() {
            return Err(Errno::EPERM);
        }
        out.extend_from_slice(&f());
        Ok(())
    })
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<PchTherm>();

#[cfg(test)]
mod tests {
    use super::*;

    /// A temperature in tenths of a degree Celsius, as a register field.
    fn field(tenths: u32) -> u32 {
        (tenths + 500) / 5
    }

    /// The Dell OptiPlex 3060's, put together from what FreeBSD 15.2
    /// printed and showed there (tests/corpus/opt3060/freebsd).
    fn dell() -> Setup {
        Setup {
            tsel: 0x81,
            tsc: 0x81,
            tsrel: 0x01,
            tsmic: 0x80,
            tspm: 6 << 13 | 5 << 9 | u16::try_from(field(500)).unwrap(),
            tl: 5 << 29 | field(1140) << 20 | field(1110) << 10 | field(1080),
            tl2: 2 << 14,
            phlc: 1,
            tahv: 0,
            talv: 0,
        }
    }

    #[test]
    fn a_verbose_boot_says_what_freebsds_does() {
        let recorded = include_str!("../../../../tests/corpus/opt3060/freebsd/dmesg.boot.txt");
        let theirs: Vec<&str> = recorded
            .lines()
            .filter_map(|l| l.strip_prefix("pchtherm0: "))
            .filter(|l| !l.starts_with('<'))
            .collect();
        assert_eq!(dell().report(), theirs);
    }

    #[test]
    fn the_nodes_are_freebsds() {
        let recorded = include_str!("../../../../tests/corpus/opt3060/freebsd/sysctl-a.txt");
        let mut theirs: Vec<&str> = recorded
            .lines()
            .filter_map(|l| l.strip_prefix("dev.pchtherm.0."))
            .filter(|l| !l.starts_with('%'))
            .filter_map(|l| l.split(':').next())
            .collect();
        let mut ours: Vec<&str> = dell().leaves().iter().map(|l| l.0).collect();
        ours.push("pmtime");
        ours.sort_unstable();
        theirs.sort_unstable();
        assert_eq!(ours, theirs);
        assert_eq!(dell().sleep_seconds(), 32);
    }

    #[test]
    fn levels_left_open_or_set_are_shown() {
        let names = |s: Setup| -> Vec<&str> { s.leaves().iter().map(|l| l.0).collect() };
        let open = names(Setup {
            tsel: ENABLE,
            phlc: 0,
            ..dell()
        });
        for n in ["tahv", "talv", "pch_hot_level"] {
            assert!(open.contains(&n), "{n}");
        }
        let set = names(Setup {
            tahv: 0x120,
            ..dell()
        });
        assert!(set.contains(&"tahv") && !set.contains(&"talv"));
        // A trip point that is locked and off.
        assert!(
            !names(Setup {
                tsc: LOCKDOWN,
                ..dell()
            })
            .contains(&"ctt")
        );
    }

    #[test]
    fn a_field_is_half_degrees_from_minus_fifty() {
        assert_eq!(deci_kelvin(0), 2731 - 500);
        assert_eq!(deci_kelvin(field(520)), 2731 + 520);
        // The bits above the field are other things.
        assert_eq!(deci_kelvin(0xfe00 | field(1200)), 2731 + 1200);
    }
}
