// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The mode set, against what the `OptiPlex` 3060's firmware left.

use std::vec::Vec;

use super::*;
use crate::model::Model;
use crate::packet::Shape;

const CAPTURE: &str =
    include_str!("../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt");
const B: Transmitter = Transmitter {
    port: Port::B,
    level: Some(8),
    boost: None,
};

fn full_hd() -> Setup {
    let span = |active, sync_start, sync_end, total| Span {
        active,
        total,
        sync_start,
        sync_end,
    };
    Setup {
        to: B,
        pixel_khz: 148_500,
        horizontal: span(1920, 2008, 2052, 2200),
        vertical: span(1080, 1084, 1089, 1125),
        sync_high: (true, true),
        limited: false,
        picture: Some(Packet::picture(0, Shape::Wide, false)),
        vendor: None,
        sink: None,
        sound: None,
    }
}

fn machine() -> Model {
    Model::from_capture(CAPTURE)
}

/// What is the planes', or counts by itself.
fn not_ours(reg: u32) -> bool {
    let own = reg & 0xf_0fff;
    // The packets' contents differ from firmware's: that says less.
    matches!(own, 0x7_0000 | 0x7_0040 | 0x7_0080..0x7_0500 | 0x6_0220..0x6_0240)
        // The port's power, which firmware asks for in its own register.
        || reg == regs::HSW_PWR_WELL_CTL2
}

#[test]
fn firmwares_mode_gives_firmwares_registers() {
    let m = machine();
    assert!(runs(&m, Pipe::A, &full_hd()));
    let half = Setup {
        pixel_khz: 74_250,
        ..full_hd()
    };
    assert!(!runs(&m, Pipe::A, &half) && !half.same_timings(&full_hd()));
    assert!(disable(&m, Pipe::A, &|_| ()));
    assert!(!runs(&m, Pipe::A, &full_hd()));
    let off = display::read(&m).unwrap();
    assert_eq!(off.active, []);
    assert_eq!(m.get(regs::LCPLL2_CTL) >> 31, 0);
    // The display's own clock runs on.
    assert_eq!(off.cdclk_khz, display::read(&machine()).unwrap().cdclk_khz);

    enable(&m, Pipe::A, &full_hd(), &|_| ()).unwrap();
    assert!(runs(&m, Pipe::A, &full_hd()));
    let before = machine();
    let differ: Vec<_> = display::registers(true)
        .filter(|r| !not_ours(*r) && m.get(*r) != before.get(*r))
        .map(|r| std::format!("{r:#x}: {:#x}, was {:#x}", m.get(r), before.get(r)))
        .collect();
    assert_eq!(differ, Vec::<std::string::String>::new());
}

#[test]
fn the_order_that_keeps_the_pipe_fed() {
    let m = machine();
    disable(&m, Pipe::A, &|_| ());
    let at = |log: &[(u32, u32)], what: &dyn Fn(u32, u32) -> bool| {
        log.iter().position(|(o, v)| what(*o, *v)).unwrap()
    };
    let on = |v: u32| v >> 31 != 0;
    let log = m.take_log();
    let planes = at(&log, &|o, v| o == 0x7_0180 && v == 0);
    let pipe = at(&log, &|o, v| o == 0x7_0008 && !on(v));
    let buffer = at(&log, &|o, v| o == 0x6_4100 && !on(v));
    let pll = at(&log, &|o, v| o == regs::LCPLL2_CTL && !on(v));
    assert!(planes < pipe && pipe < buffer && buffer < pll);

    enable(&m, Pipe::A, &full_hd(), &|_| ()).unwrap();
    let log = m.take_log();
    let dividers = at(&log, &|o, _| o == regs::DPLL1_CFGCR2);
    let pll = at(&log, &|o, v| o == regs::LCPLL2_CTL && on(v));
    let clock = at(&log, &|o, _| o == regs::DPLL_CTRL2);
    let timings = at(&log, &|o, _| o == 0x6_0000);
    let pipe = at(&log, &|o, v| o == 0x7_0008 && on(v));
    let buffer = at(&log, &|o, v| o == 0x6_4100 && on(v));
    assert!(dividers < pll && pll < clock && clock < timings);
    assert!(timings < pipe && pipe < buffer);
}

#[test]
fn another_port_pipe_and_kind() {
    let m = machine();
    let setup = Setup {
        to: Transmitter {
            port: Port::D,
            level: Some(8),
            boost: Some(7),
        },
        pixel_khz: 25_200,
        sync_high: (false, false),
        limited: true,
        picture: None,
        ..full_hd()
    };
    // Beside port B, which goes on.
    enable(&m, Pipe::B, &setup, &|_| ()).unwrap();
    let state = display::read(&m).unwrap();
    assert_eq!(state.active.len(), 2);
    let (a, d) = (&state.active[0], &state.active[1]);
    assert_eq!((a.port, a.pll), (Some(Port::B), Some(1)));
    assert_eq!((d.port, d.pll), (Some(Port::D), Some(2)));
    assert_eq!(d.mode, display::Mode::Dvi);
    assert_eq!(d.sync_high, (false, false));
    assert!(d.clock_khz.unwrap().abs_diff(25_200) < 5);
    // The boost of B, and D's own.
    assert_eq!(m.get(regs::TX_BOOST), 1 << 11 | 7 << 17);
    assert_eq!(m.get(0x6_4e00 + 3 * 0x60 + 72), 0x8000_3015);
    // The matrix, by the reference's numbers.
    assert_eq!(m.get(0x4_9110), 0xdb0 << 16);
    assert_eq!(m.get(0x4_9118), 0xdb0);
    assert_eq!(m.get(0x4_9140), 0x100);
    assert_eq!(m.get(0x6_1200) & crate::packet::ALL, 0);
    // One goes, the other stays.
    assert!(disable(&m, Pipe::A, &|_| ()));
    let state = display::read(&m).unwrap();
    assert_eq!(state.active.first(), Some(d));
    assert_eq!(state.active.len(), 1);
}

#[test]
fn what_cannot_be_leaves_it_off() {
    let m = machine();
    disable(&m, Pipe::A, &|_| ());
    let refused = |s: &Setup| enable(&m, Pipe::A, s, &|_| ()).unwrap_err();
    let with = |f: &dyn Fn(&mut Setup)| {
        let mut s = full_hd();
        f(&mut s);
        s
    };
    m.take_log();
    assert_eq!(refused(&with(&|s| s.pixel_khz = 24_999)), Error::Clock);
    assert_eq!(refused(&with(&|s| s.pixel_khz = 300_001)), Error::Clock);
    assert_eq!(refused(&with(&|s| s.pixel_khz = 0)), Error::Clock);
    assert_eq!(refused(&with(&|s| s.horizontal.active = 0)), Error::Clock);
    assert_eq!(refused(&with(&|s| s.vertical.total = 9000)), Error::Clock);
    assert_eq!(m.take_log(), []);
    m.stuck.set(true);
    m.set(regs::DPLL_STATUS, 1);
    assert_eq!(refused(&full_hd()), Error::NotLocked);
    assert_eq!(m.get(regs::LCPLL2_CTL) >> 31, 0);
    assert_eq!(display::read(&m).unwrap().active, []);
    for id in 1..4 {
        m.set(pll_control(id), ENABLE);
    }
    assert_eq!(refused(&full_hd()), Error::NoPll);
}
