// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! Modes set by the Mac Pro's own video BIOSes (see `rom_tests`) on registers
//! that keep what is written, with a monitor on the fifth output.

use core::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use displayport::dpcd::{Caps, Rate};
use displayport::train;
use kms_check::Mode;

use super::modeset::*;
use super::outputs::outputs;
use super::outputs_tests::Desk;
use super::rom_tests::rom;
use super::survey::DISPLAY_OFFSETS;
use crate::atom;
use crate::regs::Window;
use crate::sound::Sink;
use crate::vbios::Image;

/// The controller that shows the Mac's picture.
const SIXTH: u32 = DISPLAY_OFFSETS[5];
/// Dword indices in the first controller.
const HORIZONTAL_TOTAL: u32 = 0x1b80;
const VERTICAL_TOTAL: u32 = 0x1b87;
const VERTICAL_BLANK: u32 = 0x1b8d;
const CONTROL: u32 = 0x1b9c;
const DEPTH: u32 = 0x1bf2;

struct Bench {
    desk: Desk,
    registers: RefCell<BTreeMap<u32, u32>>,
    writes: Cell<u32>,
    /// The register last read, and how many times in a row.
    polled: Cell<(u32, u32)>,
}

impl Bench {
    fn new() -> Self {
        Self {
            desk: Desk::new(1),
            registers: RefCell::default(),
            writes: Cell::new(0),
            polled: Cell::new((0, 0)),
        }
    }
    fn at(&self, index: u32) -> u32 {
        (self.registers.borrow().get(&index).copied()).unwrap_or(0)
    }
}

impl atom::Io for Bench {
    fn read(&self, index: u32) -> u32 {
        if Desk::has(index) {
            return self.desk.read(index);
        }
        let (last, times) = self.polled.get();
        let times = if last == index { times + 1 } else { 0 };
        self.polled.set((index, times));
        // Something a table waits for: every state is reached by turns.
        match times {
            0..6 => self.at(index),
            _ if times % 2 == 0 => u32::MAX,
            _ => 0,
        }
    }
    fn write(&self, index: u32, value: u32) {
        if Desk::has(index) {
            return self.desk.write(index, value);
        }
        self.polled.set((0, 0));
        self.writes.set(self.writes.get() + 1);
        self.registers.borrow_mut().insert(index, value);
    }
    fn delay_us(&self, _: u64) {}
}

impl Window for Bench {
    fn read32(&self, offset: usize) -> u32 {
        self.at(u32::try_from(offset / 4).unwrap())
    }
    fn write32(&self, offset: usize, value: u32) {
        atom::Io::write(self, u32::try_from(offset / 4).unwrap(), value);
    }
}

/// The Mac's monitor's, as the firmware set it.
fn macs() -> Mode {
    Mode {
        clock_khz: 241_500,
        hdisplay: 2560,
        hsync_start: 2608,
        hsync_end: 2640,
        htotal: 2720,
        vdisplay: 1440,
        vsync_start: 1443,
        vsync_end: 1448,
        vtotal: 1481,
        flags: abi::drm::DRM_MODE_FLAG_PHSYNC | abi::drm::DRM_MODE_FLAG_NVSYNC,
        ..Mode::default()
    }
}

fn full_hd() -> Mode {
    Mode {
        clock_khz: 148_500,
        hdisplay: 1920,
        hsync_start: 2008,
        hsync_end: 2052,
        htotal: 2200,
        vdisplay: 1080,
        vsync_start: 1084,
        vsync_end: 1089,
        vtotal: 1125,
        flags: abi::drm::DRM_MODE_FLAG_PHSYNC | abi::drm::DRM_MODE_FLAG_PVSYNC,
        ..Mode::default()
    }
}

fn on_each(check: impl Fn(&Bench, &Path<'_, Bench>)) {
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        let bench = Bench::new();
        let sink = Sink::new(&crate::sound::tests::monitor()).unwrap();
        let mut caps = [0; 16];
        caps[..4].copy_from_slice(&[0x12, 0x14, 0xc4, 1]);
        check(
            &bench,
            &Path {
                image: &image,
                registers: &bench,
                bios: &bench,
                controller: 5,
                output: outputs(&image)[4],
                receiver: Caps::parse(&caps).unwrap(),
                depth: Some(8),
                sink: Some(&sink),
            },
        );
    }
}

#[test]
fn the_macs_bioses_have_the_tables_known() {
    for name in ["vbios-gpu0.rom", "vbios-gpu1.rom"] {
        let Some(image) = rom(name) else {
            return;
        };
        assert_eq!(known(&image), Ok(()));
        let cut = |n: usize| Image::parse(image.bytes[..n].to_vec());
        for length in (0x100..image.bytes.len()).step_by(997) {
            if let Ok(cut) = cut(length) {
                let _ = known(&cut);
            }
        }
    }
}

#[test]
fn a_mode_gives_the_controller_the_timing_and_the_monitor_a_link() {
    on_each(|bench, path| {
        for (mode, totals, blank) in [
            // As the registers of the machine read in the firmware's mode.
            (macs(), (0xa9f, 0x5c8), 0x0026_05c6),
            (full_hd(), (2199, 1124), 0x0029_0461),
        ] {
            let shown = Cell::new(0);
            // As from firmware that sends another colour space.
            let conversions = [0x1a35, 0x1a58, 0x1a59, 0x1aa0, 0x1a3c, 0x1a50];
            for r in conversions {
                atom::Io::write(bench, r + SIXTH, 0x33);
            }
            let link = path
                .set(&mode, None, &|| shown.set(shown.get() + 1))
                .unwrap();
            assert_eq!(shown.get(), 1);
            let get = |r: u32| bench.at(r + SIXTH);
            assert_eq!((get(HORIZONTAL_TOTAL), get(VERTICAL_TOTAL)), totals);
            assert_eq!(get(VERTICAL_BLANK), blank, "{:x}", get(VERTICAL_BLANK));
            assert_eq!(get(CONTROL) & 1, 1);
            assert_eq!(get(DEPTH), 0x11);
            assert_eq!(conversions.map(get), [0; 6]);
            assert_eq!(get(0x1a7c), 0x3fff_ffff, "white last");
            // The ratio's one half is the pixel clock, five times in hertz;
            // the wires' clock is the generator's (0x200: an external one).
            let clocking: BTreeMap<_, _> = clocking(bench, 5).collect();
            assert_eq!(clocking[&0x154], 0x10);
            assert_eq!(clocking[&0x155], mode.clock_khz * 5_000);
            assert_eq!(clocking[&0x1987] & 0xfff, 0x500);
            // The clock's, then the third for the lanes, then none.
            assert_eq!(bench.desk.patterns.take(), [1, 3, 0]);
            let receiver = bench.desk.receiver.borrow();
            assert_eq!(receiver[0x100], link.rate.code());
            assert_eq!(receiver[0x101], link.lanes | 0x80);
            assert_eq!(receiver[0x107..0x109], [0x10, 1]);
            assert_eq!(receiver[0x600], 1, "awake");
        }
    });
}

#[test]
fn a_link_that_does_not_train_is_told_and_the_controller_runs() {
    on_each(|bench, path| {
        bench.desk.trained.set(0);
        assert_eq!(
            path.set(&full_hd(), None, &|| {}),
            Err(Error::Link(train::Error::Clock))
        );
        assert_eq!(bench.at(CONTROL + SIXTH) & 1, 1);
        assert_eq!(bench.desk.patterns.borrow().last(), Some(&0));
        // And the next time it does.
        bench.desk.trained.set(0x77);
        assert!(path.set(&full_hd(), None, &|| {}).is_ok());
    });
}

#[test]
fn what_cannot_be_set_writes_nothing() {
    on_each(|bench, path| {
        let set = |change: fn(&mut Mode)| {
            let mut mode = full_hd();
            change(&mut mode);
            assert!(!path.carries(&mode));
            path.set(&mode, None, &|| panic!("shown"))
        };
        let refused = Err(Error::Mode);
        assert_eq!(set(|m| m.clock_khz = 0), refused);
        // More than four lanes carry.
        assert_eq!(set(|m| m.clock_khz = 800_000), refused);
        assert_eq!(set(|m| m.hsync_start = 1900), refused);
        assert_eq!(set(|m| m.vtotal = 1000), refused);
        assert_eq!(set(|m| m.vsync_end = m.vsync_start), refused);
        let interlaced = |m: &mut Mode| m.flags |= abi::drm::DRM_MODE_FLAG_INTERLACE;
        assert_eq!(set(interlaced), refused);
        assert_eq!(bench.writes.get(), 0);
        assert!(bench.desk.patterns.borrow().is_empty());
    });
}

#[test]
fn an_output_turned_off_sends_its_monitor_to_sleep() {
    on_each(|bench, path| {
        let link = path.set(&macs(), None, &|| {}).unwrap();
        assert!(link.rate <= Rate::Hbr2);
        path.turn_off(&macs()).unwrap();
        assert_eq!(bench.desk.receiver.borrow()[0x600], 2);
    });
}

#[test]
fn a_picture_that_is_stopped_leaves_nothing_on() {
    on_each(|bench, path| {
        path.set(&macs(), None, &|| {}).unwrap();
        path.stop(&macs()).unwrap();
        assert_eq!(bench.at(CONTROL + SIXTH) & 1, 0);
        assert_eq!(bench.desk.receiver.borrow()[0x600], 2, "asleep");
    });
}

#[test]
fn a_gpu_that_was_reset_shows_a_mode_again() {
    on_each(|bench, path| {
        let all = outputs(path.image);
        start(path.image, bench, &all, LOWER).unwrap();
        // As when a mode has it set.
        let generator = [0x1702, 0x170e].map(|r| bench.at(r));
        assert_eq!(generator[1], 0x2a04_0100);
        assert_eq!(bench.at(CONTROL + SIXTH) & 1, 0, "nothing shows yet");
        path.set(&macs(), None, &|| {}).unwrap();
        assert_eq!(bench.at(CONTROL + SIXTH) & 1, 1);
        assert_eq!(bench.desk.receiver.borrow()[0x600], 1, "awake");
        // One output that is not known does not keep the rest from it.
        let mut strange = all[0];
        strange.encoder = 0x2101;
        bench.registers.borrow_mut().clear();
        assert_eq!(
            start(path.image, bench, &[strange], LOWER),
            Err(Error::Encoder(0x2101))
        );
        assert_eq!(bench.at(0x170e), 0x2a04_0100);
    });
}

#[test]
fn a_fast_mode_has_the_display_engine_run_faster() {
    for (pixel, engine) in [
        (241_500, 500_000),
        (402_560, 500_000),
        (434_782, 500_000),
        (434_783, 600_000),
        (592_000, 600_000),
    ] {
        assert_eq!(display_clock(pixel), engine, "{pixel}");
    }
    on_each(|bench, path| {
        let fast = Mode {
            clock_khz: 592_000,
            htotal: 2666,
            vtotal: 1543,
            ..macs()
        };
        let generator = || [0x1702, 0x170e].map(|r| bench.at(r));
        // What the firmware left there is not touched for a mode like its own.
        path.set(&macs(), None, &|| {}).unwrap();
        assert_eq!(generator(), [0, 0]);
        let link = path.set(&fast, Some(HIGHEST), &|| {}).unwrap();
        assert_eq!((link.rate, link.lanes), (Rate::Hbr2, 4));
        assert_eq!(generator(), [0xa_0082, 0x2a04_01cc]);
        assert_eq!(bench.at(0x155), 592_000 * 5_000);
        assert_eq!(bench.at(CONTROL + SIXTH) & 1, 1);
        assert_eq!(bench.desk.receiver.borrow()[0x600], 1, "awake");
        path.set(&macs(), Some(500_000), &|| {}).unwrap();
        assert_eq!(generator()[1], 0x2a04_0100);
    });
}

#[test]
fn sound_comes_with_a_mode_and_goes_with_it() {
    on_each(|bench, path| {
        // The firmware's generator keeps running for a mode like its own; the
        // table reads the ratio's one half there.
        assert!(!path.start_sound(&macs()), "no ratio yet");
        for (mode, engine) in [(macs(), LOWER), (full_hd(), HIGHEST)] {
            path.set(&mode, Some(engine), &|| {}).unwrap();
            assert!(path.is_sounding());
            // 24 MHz of 499.05 MHz, whatever the display engine's clock.
            assert_eq!((bench.at(0x170), bench.at(0x171)), (240_000, 4_990_500));
            assert_eq!(bench.at(0x16b), 5 | 1 << 4);
            path.turn_off(&mode).unwrap();
            assert!(!path.is_sounding());
        }
    });
}
