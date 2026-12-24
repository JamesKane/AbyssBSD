// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! DisplayPort on port D, beside what the `OptiPlex` 3060's firmware left on B.

use std::vec::Vec;

use super::*;
use crate::display::{self, Pipe, Span};
use crate::model::Model;
use crate::modeset::{Setup, disable, enable, runs};

const CAPTURE: &str =
    include_str!("../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt");
const CAPS: [u8; 16] = [0x12, 0x14, 0xc4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

fn machine() -> Model {
    let m = Model::from_capture(CAPTURE);
    let mut sink = std::vec![0; 0x700];
    sink[..16].copy_from_slice(&CAPS);
    // Clock found, lanes apart, in step.
    sink[0x202..0x205].copy_from_slice(&[0x77, 0x77, 1]);
    m.sink.replace(Some(sink));
    m
}

/// 2560x1440 at 59.951 Hz, with reduced blanking.
fn setup() -> Setup {
    let span = |active, sync_start, sync_end, total| Span {
        active,
        total,
        sync_start,
        sync_end,
    };
    Setup {
        to: Transmitter {
            port: Port::D,
            level: None,
            boost: None,
        },
        pixel_khz: 241_500,
        horizontal: span(2560, 2608, 2640, 2720),
        vertical: span(1440, 1443, 1448, 1481),
        sync_high: (true, false),
        limited: false,
        picture: None,
        vendor: None,
        sink: Some(Sink {
            channel: Port::D,
            caps: Caps::parse(&CAPS).unwrap(),
            fastest: Rate::Hbr3,
        }),
        sound: None,
    }
}

#[test]
fn a_link_beside_hdmi() {
    let m = machine();
    m.take_log();
    enable(&m, Pipe::B, &setup(), &|_| ()).unwrap();
    let log = m.take_log();
    let at = |what: &dyn Fn(u32, u32) -> bool| log.iter().position(|(o, v)| what(*o, *v)).unwrap();
    // The link is up before the pipe runs.
    let trained = at(&|o, v| o == 0x6_4340 && v >> 8 & 7 == 3);
    let pipe = at(&|o, v| o == 0x7_1008 && v >> 31 != 0);
    assert!(trained < pipe);

    // Four lanes at 2.7 GHz: 10.8 Gbit/s less a fifth, for 5.8.
    let state = display::read(&m).unwrap();
    let d = &state.active[1];
    assert_eq!(
        (d.port, d.mode),
        (Some(Port::D), display::Mode::DisplayPort)
    );
    assert_eq!((d.pll, d.clock_khz), (Some(2), Some(241_500)));
    assert_eq!(m.get(0x6_1400), 0xb201_0006);
    assert_eq!(m.get(0x6_4300), 1 << 31 | 3 << 1);
    // Override, 1350 MHz.
    assert_eq!(m.get(regs::DPLL_CTRL1) >> 12 & 0x3f, 0b11);
    assert_eq!(m.get(0x6_1410), 0x21);
    // Data: 724500 of 1080000 kilobytes a second; clock: 241500 of 270000.
    let ratio = |m_at: u32, n_at: u32| f64::from(m.get(m_at) & 0xff_ffff) / f64::from(m.get(n_at));
    assert_eq!(m.get(0x6_1030) >> 25, 63);
    assert!((ratio(0x6_1030, 0x6_1034) - 724_500.0 / 1_080_000.0).abs() < 1e-6);
    assert!((ratio(0x6_1040, 0x6_1044) - 241_500.0 / 270_000.0).abs() < 1e-5);
    assert!(runs(&m, Pipe::B, &setup()));
    let sink = m.sink.borrow().clone().unwrap();
    assert_eq!(sink[0x100..0x102], [0x0a, 0x84]);
    assert_eq!((sink[0x102], sink[0x600]), (0, 1));

    // Off, and HDMI on B goes on.
    let sleeping = |us| assert!(us < 1000, "{us}");
    assert_eq!(
        holds(&m, Port::D, &setup().sink.unwrap(), &sleeping),
        Some(true)
    );
    wake(&m, &setup().sink.unwrap(), false, &|_| ());
    assert_eq!(m.sink.borrow().as_ref().unwrap()[0x600], 2);
    assert!(disable(&m, Pipe::B, &|_| ()));
    let state = display::read(&m).unwrap();
    assert_eq!(state.active.len(), 1);
    assert_eq!(state.active[0].port, Some(Port::B));
    let off = [0x6_4300, 0x6_4340, regs::WRPLL_CTL1].map(|r| m.get(r) >> 31);
    assert_eq!(off, [0; 3]);
    assert_eq!(holds(&m, Port::D, &setup().sink.unwrap(), &|_| ()), None);
}

#[test]
fn a_sink_that_goes_or_never_was() {
    let m = machine();
    // Lost messages are sent again.
    m.lost.set(4);
    enable(&m, Pipe::B, &setup(), &|_| ()).unwrap();
    disable(&m, Pipe::B, &|_| ());
    let on: Vec<_> = [0x6_4300, 0x6_4340, regs::WRPLL_CTL1, 0x7_1008].into();
    let all_off = |m: &Model| on.iter().all(|r| m.get(*r) >> 31 == 0);

    // One that never finds the clock.
    m.sink.borrow_mut().as_mut().unwrap()[0x202] = 0x07;
    let fails = |m: &Model| enable(m, Pipe::B, &setup(), &|_| ()).unwrap_err();
    assert_eq!((fails(&m), all_off(&m)), (Error::NotTrained, true));
    m.sink.replace(None);
    assert_eq!((fails(&m), all_off(&m)), (Error::NoSink, true));
    let mut too_fast = setup();
    too_fast.pixel_khz = 675_001;
    assert_eq!(enable(&m, Pipe::B, &too_fast, &|_| ()), Err(Error::Clock));
    // HDMI on B never noticed.
    assert_eq!(display::read(&m).unwrap().active.len(), 1);
}

#[test]
fn every_drive_has_a_level() {
    let mut seen: Vec<_> = (0..=2)
        .flat_map(|swing| (0..=3 - swing).map(move |emphasis| level(Drive { swing, emphasis })))
        .collect();
    seen.sort_unstable();
    assert_eq!(seen, (0..9).collect::<Vec<_>>());
}
