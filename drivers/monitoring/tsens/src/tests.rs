// SPDX-License-Identifier: BSD-2-Clause
//! The registers of a Radxa Dragon Q8B, and what no board shows on request.

extern crate std;

use std::collections::BTreeSet;
use std::string::String;
use std::vec::Vec;

use crate::hw::{Alarm, CHECKS, CRITICAL, NAMES, SENSORS, Watch, ZERO_C_TO_K};
use crate::hw::{cpu, decode, enabled, name, status, temperature};

const DUMP: &str =
    include_str!("../../../../docs/hardware/radxa-dragon-q8b/dumps/freebsd/qcpeek-out.txt");

/// The dump's lines of controller `n`, without its name.
fn lines(n: usize) -> impl Iterator<Item = &'static str> {
    let head = std::format!("tsens{n}: ");
    DUMP.lines()
        .filter_map(move |l| l.strip_prefix(head.as_str()))
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap()
}

/// Every sensor of the board reads as the dump's own arithmetic has it, and
/// the sensors that are on are those it has registers for.
#[test]
fn the_boards_registers() {
    let mut total = 0;
    for (n, names) in NAMES.iter().enumerate() {
        let ctrl = lines(n).find_map(|l| l.split_once("ctrl ")).unwrap().1;
        let on = enabled(hex(ctrl));
        let mut seen = 0u16;
        for l in lines(n).filter(|l| l.starts_with('s')) {
            let w: Vec<&str> = l.split_whitespace().collect();
            let sensor: usize = w[0][1..].parse().unwrap();
            let tenths: i32 = w[5].replace('.', "").parse().unwrap();
            assert_eq!(decode(hex(w[1])), Some(tenths + ZERO_C_TO_K), "{l}");
            seen |= 1 << sensor;
            total += 1;
        }
        assert_eq!(on, seen, "controller {n}");
        assert_eq!(
            names.sensors.len(),
            usize::try_from(on.count_ones()).unwrap()
        );
    }
    assert_eq!(total, 46);
}

#[test]
fn below_zero_and_no_reading() {
    // -0.1 and -204.8 °C, 204.7 °C.
    assert_eq!(decode(0x0020_0fff), Some(ZERO_C_TO_K - 1));
    assert_eq!(decode(0x0020_0800), Some(ZERO_C_TO_K - 2048));
    assert_eq!(decode(0x0020_07ff), Some(ZERO_C_TO_K + 2047));
    // Not finished, and no register there.
    assert_eq!(decode(0x0000_012d), None);
    assert_eq!(decode(u32::MAX), None);
}

#[test]
fn a_controller_that_is_off_has_no_sensors() {
    assert_eq!(enabled(0x9d61_fff8), 0);
    assert_eq!(enabled(u32::MAX), 0);
    assert_eq!(enabled(0), 0);
    assert_eq!(enabled(0b1010_0001), 0b10100);
}

/// A measurement under way is waited for, not for ever.
#[test]
fn an_unfinished_measurement_is_read_again() {
    let mut reads = 0;
    let t = temperature(3, |at| {
        assert_eq!(at, status(3));
        reads += 1;
        if reads < 3 { 0 } else { 0x0020_012d }
    });
    assert_eq!((t, reads), (Some(301 + ZERO_C_TO_K), 3));
    let mut reads = 0;
    assert_eq!(
        temperature(0, |_| {
            reads += 1;
            0
        }),
        None
    );
    assert_eq!(reads, 10);
    assert_eq!(temperature(SENSORS, |_| panic!("no such sensor")), None);
}

/// The names are the devicetree's, and each once.
#[test]
fn names_are_the_firmwares() {
    let dts = include_str!("../../../../docs/hardware/radxa-dragon-q8b/dumps/dt/live.dts");
    let mut all = BTreeSet::new();
    for c in &NAMES {
        // The controller's handle, which the zones refer to.
        let (_, node) = dts
            .split_once(&std::format!("thermal-sensor@{:x} {{", c.base))
            .unwrap();
        let (_, handle) = node.split_once("phandle = <").unwrap();
        let handle = handle.split_once('>').unwrap().0;
        for n in 0..SENSORS {
            let sensors = std::format!("thermal-sensors = <{handle} {n:#04x}>;");
            let zone: Option<String> = dts.split_once(&sensors).map(|(before, _)| {
                let (head, _) = before.rsplit_once("-thermal {").unwrap();
                head.rsplit_once(char::is_whitespace).unwrap().1.into()
            });
            assert_eq!(name(c.base, n), zone.as_deref(), "{:#x} {n}", c.base);
            assert!(zone.is_none_or(|z| all.insert(z)));
        }
    }
    assert_eq!(all.len(), 43);
    let cpus = |n: u32| all.iter().filter(|s| cpu(s) == Some(n)).count();
    assert!((0..8).all(|n| cpus(n) == 2) && cpus(8) == 0);
    assert_eq!(cpu("cluster0"), None);
    assert_eq!(name(0x1000, 0), None);
}

#[test]
fn a_critical_temperature_must_hold() {
    let mut w = Watch::default();
    let hot = Some(CRITICAL);
    assert_eq!(w.check(1, Some(CRITICAL - 1)), None);
    assert_eq!(w.check(1, hot), Some(Alarm::Warn));
    // Another sensor's readings are its own.
    assert_eq!(w.check(2, hot), Some(Alarm::Warn));
    assert_eq!(w.check(1, hot), None);
    // It cooled: from the start again.
    assert_eq!(w.check(1, Some(CRITICAL - 1)), None);
    assert_eq!(w.check(1, hot), Some(Alarm::Warn));
    // A failed reading neither counts nor clears.
    assert_eq!(w.check(1, None), None);
    assert_eq!(w.check(1, hot), None);
    assert_eq!(w.check(1, hot), Some(Alarm::PowerOff));
    // Once, however long it lasts.
    assert!((0..1000).all(|_| w.check(1, hot).is_none()));
    assert_eq!(CHECKS, 3);
    assert_eq!(w.check(SENSORS, hot), None);
}
