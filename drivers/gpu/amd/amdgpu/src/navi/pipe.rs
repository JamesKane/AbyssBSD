// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The pipe a picture goes through, from video memory to an encoder: the
//! first of each part, as the firmware set them up (`dcn10_optc.c`,
//! `dcn20_optc.c`, `dce_clock_source.c`).
//!
//! What the firmware set and no mode changes stays, so its values are read
//! before anything is stopped ([`Found`]), and every mode starts from them.
//! The fields that say when the plane fetches are worked out as on Raphael
//! ([`modeset::plan_retimed_at`]). Where the firmware set none, for want of a
//! monitor, they start from a mode it sets with one ([`Found::fresh`]).

use kms_check::Mode;

use crate::rdna2::flip;
use crate::rdna2::modeset::{self, Baseline, Error};
use crate::rdna2::timing::Timing;
use crate::regs::Window;

/// The display hub's reference clock: half of the crystal's 100 MHz
/// (`DCHUBBUB_GLOBAL_TIMER_CNTL` divides by 2).
const REFERENCE_KHZ: u64 = 50_000;
/// The clock a pixel clock is a ratio of.
pub(super) const RATIO_KHZ: u32 = 730_000;

const RATIO_ENABLE: usize = 0x500;
const RATIO_PHASE: usize = 0x504;
const RATIO_WHOLE: usize = 0x508;
/// `VTG0_CONTROL`: elsewhere than Raphael's.
const VERTICAL: usize = 0xe7a0;
const PLANE: usize = modeset::DCHUBP_CNTL;
const OUTPUT_CLOCK: usize = 0x1_3530;
const INPUT_STATE: usize = 0x1_3e28;
const INPUT_CLOCK: usize = 0x1_3e3c;
const SOURCES: usize = modeset::ODM_DATA_SOURCE;
const GENERATOR: usize = modeset::OTG_CONTROL;
const GENERATOR_CLOCK: usize = modeset::OTG_CLOCK_CONTROL;
/// `OTG0_OTG_STATUS`: bit 0 is the vertical blank.
const STATUS: usize = 0x1_4024;
const UPDATE: usize = modeset::VUPDATE_PARAM;
const READY: usize = 0x1_4124;
/// `HUBPREQ0_PREFETCH_SETTINGS`: in its top byte the time to fetch a frame's
/// first lines ahead, in quarters of a line.
const PREFETCH: usize = 0xec20;
/// `OTG0_OTG_GLOBAL_SYNC_STATUS`: bit 0 has a frame's start interrupt.
const EVENTS: usize = 0x1_4128;

/// The registers worth a line in the log.
pub const STATE: &[(&str, usize)] = &[
    ("DENTIST_DISPCLK_CNTL", super::clocks::DIVIDERS),
    ("DPPCLK_DTO_CTRL", 0x5d8),
    ("OTG0_PIXEL_RATE_CNTL", RATIO_ENABLE),
    ("DP_DTO0_PHASE", RATIO_PHASE),
    ("DP_DTO0_MODULO", RATIO_WHOLE),
    ("VTG0_CONTROL", VERTICAL),
    ("HUBP0_DCHUBP_CNTL", PLANE),
    ("HUBPREQ0_DCSURF_PRIMARY_SURFACE_ADDRESS", 0xeb28),
    ("HUBPREQ0_DCSURF_PRIMARY_SURFACE_ADDRESS_HIGH", 0xeb2c),
    ("OPP_PIPE0_OPP_PIPE_CONTROL", OUTPUT_CLOCK),
    ("DPG0_DPG_CONTROL", 0x1_3450),
    ("ODM0_OPTC_INPUT_GLOBAL_CONTROL", INPUT_STATE),
    ("ODM0_OPTC_DATA_SOURCE_SELECT", SOURCES),
    ("ODM0_OPTC_INPUT_CLOCK_CONTROL", INPUT_CLOCK),
    ("OTG0_OTG_CONTROL", GENERATOR),
    ("OTG0_OTG_STATUS_POSITION", 0x1_4028),
    ("OTG0_OTG_STATUS_FRAME_COUNT", 0x1_4030),
    ("OTG0_OTG_CLOCK_CONTROL", GENERATOR_CLOCK),
];

fn change<W: Window + ?Sized>(w: &W, at: usize, mask: u32, value: u32) {
    w.write32(at, w.read32(at) & !mask | value);
}

/// The pipe as the firmware left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    baseline: Baseline,
    ready: u32,
    /// The line of the blanking at which the pipe starts a frame.
    start: u32,
    prefetch: u32,
    /// The surface's pitch register, as the console's needs it.
    pub pitch: u32,
    pub pixel_khz: u32,
    /// The picture's size, and the mode's totals.
    pub size: (u32, u32, u32, u32),
}

/// The width of a line of the console's surface where the firmware showed
/// nothing, as the pitch register has it.
pub(super) const FRESH_PITCH: u32 = 2560 - 1;

impl Found {
    /// The pipe as a firmware sets it up for 2560x1440 at 60 Hz, the scaler
    /// left out, for a card whose firmware found no monitor.
    #[must_use]
    pub const fn fresh() -> Self {
        const SIZE: u32 = 0x05a0_0a00;
        const ACROSS: u32 = 0x0070_0a70;
        const DOWN: u32 = 0x0026_05c6;
        Self {
            // As `modeset::BASELINE` has them.
            baseline: Baseline([
                0xa9f,
                ACROSS,
                0x0020_0000,
                0,
                0x5c8,
                DOWN,
                0x0005_0000,
                0,
                0x0001_4e5e,
                0x0001_e641,
                0x0026_0017,
                0x1136,
                0x0140_02a8,
                0xd,
                SIZE,
                SIZE,
                SIZE,
                ACROSS,
                DOWN,
                0x0a00_05a0,
                FRESH_PITCH,
                0,
                0,
                0,
                0x10,
                0,
            ]),
            ready: 0x12c,
            start: 0xd,
            prefetch: 0x2808_0000,
            pitch: FRESH_PITCH,
            pixel_khz: 241_500,
            size: (2560, 1440, 2720, 1481),
        }
    }

    /// Reads it. `None` if no mode was ever set.
    pub fn read<W: Window + ?Sized>(w: &W) -> Option<Self> {
        let (phase, whole) = (w.read32(RATIO_PHASE), w.read32(RATIO_WHOLE));
        let khz = u64::from(phase) * u64::from(RATIO_KHZ) / u64::from(whole.max(1));
        let pixel_khz = u32::try_from(khz).ok().filter(|k| *k > 0)?;
        let timing = Timing::read(w);
        // A blanking that ends after it starts is none.
        let sane = |r: u32| r & 0x7fff > r >> 16 & 0x7fff;
        (sane(timing.0[1]) && sane(timing.0[5])).then_some(())?;
        Some(Self {
            baseline: modeset::snapshot(w),
            ready: w.read32(READY),
            start: w.read32(modeset::VSTARTUP_PARAM) & 0x3ff,
            prefetch: w.read32(PREFETCH),
            pitch: w.read32(flip::SURFACE_PITCH),
            pixel_khz,
            size: timing.size(),
        })
    }

    /// Whether `mode` is the one the firmware set.
    #[must_use]
    pub fn is(&self, mode: &Mode) -> bool {
        // The sync's polarity may be the firmware's own.
        Timing::from_mode(mode).is_ok_and(|t| t.size() == self.size)
            && mode.clock_khz.abs_diff(self.pixel_khz) <= self.pixel_khz / 1000
    }
}

/// Whether the timing generator counts.
pub fn is_running<W: Window + ?Sized>(w: &W) -> bool {
    w.read32(GENERATOR) & 1 << 16 != 0
}

/// Forgets that the pipe ran out of pixels.
pub fn clear_dry<W: Window + ?Sized>(w: &W) {
    const CLEAR: u32 = 1 << 12;
    const PLANE_CLEAR: u32 = 1 << 31;
    for (at, bit) in [(INPUT_STATE, CLEAR), (PLANE, PLANE_CLEAR)] {
        change(w, at, bit, bit);
        change(w, at, bit, 0);
    }
}

/// Whether the pipe ran out of pixels since [`clear_dry`].
pub fn ran_dry<W: Window + ?Sized>(w: &W) -> bool {
    w.read32(INPUT_STATE) & 1 << 10 != 0
}

/// Stops the pipe at the end of its frame (`optc1_disable_crtc`).
///
/// # Errors
///
/// [`Error::StopTimeout`] after 100 ms.
pub fn stop<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) -> Result<(), Error> {
    change(w, PLANE, 1, 1);
    change(w, GENERATOR, 3 << 8 | 1, 3 << 8);
    change(w, VERTICAL, 1 << 31, 0);
    if wait(w, pause_us, false) {
        return Ok(());
    }
    Err(Error::StopTimeout(w.read32(GENERATOR_CLOCK)))
}

/// Waits for the generator to be busy or not.
fn wait<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32), busy: bool) -> bool {
    (0..100).any(|_| {
        (w.read32(GENERATOR_CLOCK) & 1 << 16 != 0) == busy || {
            pause_us(1000);
            false
        }
    })
}

/// Sets the stopped pipe to `mode` (`optc1_program_timing`,
/// `dcn3_program_pix_clk`), one pixel of the surface for each of the mode's,
/// unless it is the firmware's own mode, which is as it was.
///
/// # Errors
///
/// [`Error::Timing`]: nothing has changed then.
pub fn set<W: Window + ?Sized>(w: &W, found: &Found, mode: &Mode) -> Result<(), Error> {
    let timing = Timing::from_mode(mode).map_err(Error::Timing)?;
    change(w, PLANE, 1, 1);
    modeset::apply(w, &modeset::plan_restore(w, &found.baseline));
    w.write32(READY, found.ready);
    w.write32(PREFETCH, found.prefetch);
    if !found.is(mode) {
        modeset::apply(w, &modeset::plan_retimed_at(w, mode, REFERENCE_KHZ)?);
        // These two last as long whatever the pixels' rate.
        let scaled = |pixels: u32, most: u32| {
            let n = u64::from(pixels) * u64::from(mode.clock_khz);
            let n = n.div_ceil(u64::from(found.pixel_khz.max(1)));
            u32::try_from(n).unwrap_or(most).min(most)
        };
        let update = w.read32(UPDATE);
        let width = scaled(update >> 16 & 0x3ff, 0x3ff);
        change(w, UPDATE, 0x3ff << 16, width << 16);
        w.write32(READY, scaled(found.ready & 0xffff, 0xffff));
        begin_earlier(w, found, mode);
    }

    // The frame counts from the blanking's start; the pipe starts so many
    // lines before its end, which may be in the frame before.
    let blanking = timing.0[5];
    let (start, end) = (blanking & 0x7fff, blanking >> 16 & 0x7fff);
    let early = (w.read32(modeset::VSTARTUP_PARAM) & 0x3ff).saturating_sub(end + 1);
    w.write32(VERTICAL, start << 16 | early);
    // A `DisplayPort` frame's start.
    change(w, GENERATOR, 3 << 12, 1 << 12);

    w.write32(RATIO_PHASE, mode.clock_khz.saturating_mul(1000));
    w.write32(RATIO_WHOLE, RATIO_KHZ * 1000);
    change(w, RATIO_ENABLE, 1 << 4, 1 << 4);
    Ok(())
}

/// Gives the fetch of a frame's first lines the time it has in the firmware's
/// mode, where the lines are shorter than there: more of them.
fn begin_earlier<W: Window + ?Sized>(w: &W, found: &Found, mode: &Mode) {
    let start = found.start;
    // Between the pipe's start and the fetch, in quarters of a line.
    let lead = (4 * start).saturating_sub(found.prefetch >> 24);
    let longer = |n: u32| {
        let lines = u64::from(n) * u64::from(found.size.2) * u64::from(mode.clock_khz);
        let line = u64::from(mode.htotal.max(1)) * u64::from(found.pixel_khz.max(1));
        u32::try_from(lines.div_ceil(line)).unwrap_or(n).max(n)
    };
    let blank = u32::from(mode.vtotal.saturating_sub(mode.vdisplay));
    let start = longer(start).min(blank.saturating_sub(1)).min(0x3ff);
    let fetch = (4 * start).saturating_sub(longer(lead)).clamp(4, 0xff);
    change(w, modeset::VSTARTUP_PARAM, 0x3ff, start);
    change(w, PREFETCH, 0xff << 24, fetch << 24);
}

/// Has a frame's start interrupt.
pub fn tell_frames<W: Window + ?Sized>(w: &W) {
    const CLEAR: u32 = 1 << 4;
    w.write32(EVENTS, CLEAR | 1);
}

/// Shows the surface at GPU address `address` from the next frame, its lines
/// `pitch` pixels apart ([`fits`]).
pub fn present<W: Window + ?Sized>(w: &W, address: u64, pitch: u32) {
    flip_to(w, address, pitch.saturating_sub(1));
}

/// Shows the console's surface again, at `address`.
pub fn present_console<W: Window + ?Sized>(w: &W, found: &Found, address: u64) {
    flip_to(w, address, found.pitch);
}

fn flip_to<W: Window + ?Sized>(w: &W, address: u64, pitch: u32) {
    if w.read32(flip::SURFACE_PITCH) != pitch {
        w.write32(flip::SURFACE_PITCH, pitch);
    }
    flip::flip(w, address);
}

/// Whether a surface of rows at `offset` of video memory can be shown: the
/// rows, `pitch` bytes apart, `width` pixels of four bytes long.
#[must_use]
pub fn fits(offset: u64, pitch: u32, width: u32) -> bool {
    offset.is_multiple_of(4096)
        && pitch.is_multiple_of(ROW_BYTES)
        && pitch / 4 >= width
        && pitch / 4 <= 0x4000
}

/// Rows start at multiples of this.
pub const ROW_BYTES: u32 = 256;

/// Whether a buffer is of rows, by what the program that made it said
/// (`drm_amdgpu_gem_metadata`: flags, then the tiling word, whose low bits
/// are the swizzle mode and the place of the compression's data).
#[must_use]
pub fn is_rows(metadata: &[u8]) -> bool {
    const SWIZZLE_AND_COMPRESSION: u64 = 0x1fff_ffff;
    let Some(word) = metadata.get(8..16) else {
        // Nothing said.
        return true;
    };
    let word: [u8; 8] = word.try_into().unwrap_or([0xff; 8]);
    u64::from_le_bytes(word) & SWIZZLE_AND_COMPRESSION == 0
}

/// Starts the pipe, the plane still blank (`optc1_enable_optc_clock`,
/// `optc2_enable_crtc`).
///
/// # Errors
///
/// [`Error::StartTimeout`] after 100 ms.
pub fn start<W: Window + ?Sized>(w: &W, pause_us: &dyn Fn(u32)) -> Result<(), Error> {
    /// The first segment from the first pipe, and no others.
    const ONE_SOURCE: u32 = 0x00ff_f000;
    change(w, OUTPUT_CLOCK, 1, 1);
    change(w, INPUT_CLOCK, 3, 3);
    change(w, GENERATOR_CLOCK, 3, 3);
    pause_us(10);
    w.write32(SOURCES, ONE_SOURCE);
    // First, says the reference: a need of the hardware.
    change(w, VERTICAL, 1 << 31, 1 << 31);
    change(w, GENERATOR, 3 << 8 | 1, 3 << 8 | 1);
    let started = wait(w, pause_us, true);
    clear_dry(w);
    if started {
        return Ok(());
    }
    Err(Error::StartTimeout(w.read32(GENERATOR_CLOCK)))
}

/// Shows the plane, or not, from the next vertical blank: in the middle of a
/// frame it would have no pixels ready.
pub fn show<W: Window + ?Sized>(w: &W, on: bool, pause_us: &dyn Fn(u32)) {
    const IN_BLANK: u32 = 1;
    let blank = || w.read32(STATUS) & IN_BLANK != 0;
    // Its start, not some place in it: a few lines may be left there. No
    // frame is longer than 50 ms.
    for wanted in [false, true] {
        let _ = is_running(w)
            && (0..5000).any(|_| {
                blank() == wanted || {
                    pause_us(10);
                    false
                }
            });
    }
    change(w, PLANE, 1, u32::from(!on));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rdna2::timing;
    use abi::drm::{DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC};
    use core::cell::RefCell;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// The card's registers as its firmware left them
    /// (tests/corpus/z690a/abyssbsd/navi22-as-found.txt), with a generator
    /// that goes idle and busy when told.
    pub(crate) struct Card {
        pub(crate) registers: RefCell<BTreeMap<usize, u32>>,
        pub(crate) log: RefCell<Vec<(usize, u32)>>,
        pub(crate) hangs: bool,
    }

    impl Card {
        pub(crate) fn new() -> Self {
            let found = [
                (timing::H_TOTAL, 0xa9f),
                (timing::H_BLANK_START_END, 0x0070_0a70),
                (timing::H_SYNC_A, 0x0020_0000),
                (timing::V_TOTAL, 0x5c8),
                (timing::V_BLANK_START_END, 0x0026_05c6),
                (timing::V_SYNC_A, 0x0005_0000),
                (RATIO_ENABLE, 0x10),
                (RATIO_PHASE, 0x0e64_ff60),
                (RATIO_WHOLE, 0x2b82_ea80),
                (PLANE, 0x000f_0002),
                (modeset::VIEWPORT_DIMENSION, 0x05a0_0a00),
                (modeset::REF_FREQ_TO_PIX_FREQ, 0x0001_4e5e),
                (modeset::DST_DIMENSIONS, 0x0001_e641),
                (modeset::BLANK_OFFSET_0, 0x0026_0017),
                (modeset::BLANK_OFFSET_1, 0x1136),
                (modeset::VSTARTUP_PARAM, 0xd),
                (UPDATE, 0x0140_02a8),
                (READY, 0x12c),
                (SOURCES, 0x00ff_f000),
                (GENERATOR, 0x1_1301),
                (GENERATOR_CLOCK, 0x1_0103),
                (0xeb1c, 0xa00),
                (PREFETCH, 0x2808_0000),
            ];
            Self {
                registers: RefCell::new(found.into()),
                log: RefCell::default(),
                hangs: false,
            }
        }

        pub(crate) fn get(&self, at: usize) -> u32 {
            self.registers.borrow().get(&at).copied().unwrap_or(0)
        }
    }

    impl Window for Card {
        fn read32(&self, offset: usize) -> u32 {
            self.get(offset)
        }
        fn write32(&self, offset: usize, value: u32) {
            self.log.borrow_mut().push((offset, value));
            let mut r = self.registers.borrow_mut();
            r.insert(offset, value);
            if offset == GENERATOR && !self.hangs {
                let busy = value & 1;
                r.insert(GENERATOR, value & !(1 << 16) | busy << 16);
                let clock = r.entry(GENERATOR_CLOCK).or_default();
                *clock = *clock & !(1 << 16) | busy << 16;
            }
        }
    }

    pub(crate) fn mode(clock_khz: u32, h: [u16; 4], v: [u16; 4], flags: u32) -> Mode {
        Mode {
            clock_khz,
            hdisplay: h[0],
            hsync_start: h[1],
            hsync_end: h[2],
            htotal: h[3],
            vdisplay: v[0],
            vsync_start: v[1],
            vsync_end: v[2],
            vtotal: v[3],
            flags,
            ..Mode::default()
        }
    }

    pub(crate) fn firmwares() -> Mode {
        mode(
            241_500,
            [2560, 2608, 2640, 2720],
            [1440, 1443, 1448, 1481],
            DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_NVSYNC,
        )
    }

    fn full_hd() -> Mode {
        mode(
            148_500,
            [1920, 2008, 2052, 2200],
            [1080, 1084, 1089, 1125],
            DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_PVSYNC,
        )
    }

    #[test]
    fn what_the_firmware_left_is_recognised() {
        let c = Card::new();
        let found = Found::read(&c).unwrap();
        assert_eq!(found.pixel_khz, 241_500);
        assert_eq!(found.size, (2560, 1440, 2720, 1481));
        assert!(found.is(&firmwares()));
        assert!(!found.is(&full_hd()));
        assert!(c.log.borrow().is_empty());
        // A display that was never on has nothing to start from.
        c.registers.borrow_mut().clear();
        assert_eq!(Found::read(&c), None);
    }

    #[test]
    fn a_pipe_nobody_set_up_runs_the_modes_as_the_firmwares_does() {
        let by = |found: &Found, c: &Card, mode: &Mode| {
            set(c, found, mode).unwrap();
            start(c, &|_| {}).unwrap();
        };
        for mode in [firmwares(), full_hd()] {
            let theirs = Card::new();
            by(&Found::read(&theirs).unwrap(), &theirs, &mode);
            let ours = Card::new();
            ours.registers.borrow_mut().clear();
            by(&Found::fresh(), &ours, &mode);
            for (name, at) in modeset::BASELINE.iter().take(20) {
                // The capture in `Card` has not the scaler's or the pattern's.
                if theirs.get(*at) != 0 {
                    assert_eq!(ours.get(*at), theirs.get(*at), "{name}");
                }
            }
            for at in [RATIO_PHASE, RATIO_WHOLE, READY, PREFETCH, VERTICAL, SOURCES] {
                assert_eq!(ours.get(at), theirs.get(at), "{at:#x}");
            }
        }
        // A smaller surface's lines are as far apart.
        let c = Card::new();
        present_console(&c, &Found::fresh(), 0x80_0000_0000);
        assert_eq!(c.get(flip::SURFACE_PITCH), 2559);
    }

    #[test]
    fn the_firmwares_mode_comes_back_as_it_was() {
        let c = Card::new();
        let before = c.registers.borrow().clone();
        let found = Found::read(&c).unwrap();
        stop(&c, &|_| {}).unwrap();
        assert!(!is_running(&c));
        set(&c, &found, &full_hd()).unwrap();
        set(&c, &found, &firmwares()).unwrap();
        start(&c, &|_| {}).unwrap();
        assert_eq!(c.get(PLANE) & 1, 1);
        show(&c, true, &|_| {});
        assert!(is_running(&c));
        // The vertical generator's control was not in the capture; the
        // frame's first line is the blanking's.
        assert_eq!(c.get(VERTICAL), 1 << 31 | 0x5c6 << 16);
        let after = c.registers.borrow();
        for (at, value) in &before {
            assert_eq!(after.get(at), Some(value), "{at:#x}");
        }
    }

    #[test]
    fn another_mode_gets_its_ratio_and_its_times() {
        let c = Card::new();
        let found = Found::read(&c).unwrap();
        stop(&c, &|_| {}).unwrap();
        set(&c, &found, &full_hd()).unwrap();
        assert_eq!(c.get(RATIO_PHASE), 148_500_000);
        assert_eq!(c.get(RATIO_WHOLE), 730_000_000);
        assert_eq!(c.get(modeset::VIEWPORT_DIMENSION), 0x0438_0780);
        // 192 pixels, 41 lines; 2,200 pixels a line; all in ticks of 50 MHz.
        assert_eq!(c.get(modeset::BLANK_OFFSET_0), 41 << 16 | 64);
        assert_eq!(c.get(modeset::DST_DIMENSIONS), 189_629);
        // A quarter of a line, then as long as the firmware's 320 pixels
        // and 300 were.
        assert_eq!(c.get(UPDATE), 197 << 16 | 550);
        assert_eq!(c.get(READY), 185);
        // Twice in a row is the same: every mode starts from the firmware's.
        let once = c.registers.borrow().clone();
        set(&c, &found, &full_hd()).unwrap();
        assert_eq!(*c.registers.borrow(), once);
    }

    #[test]
    fn a_fast_mode_fetches_as_long_ahead_in_more_lines() {
        let c = Card::new();
        let found = Found::read(&c).unwrap();
        stop(&c, &|_| {}).unwrap();
        // The monitor's 144 Hz: a line takes 4.5 microseconds, not 11.3.
        let fast = mode(
            592_000,
            [2560, 2568, 2600, 2666],
            [1440, 1465, 1470, 1543],
            DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_NVSYNC,
        );
        set(&c, &found, &fast).unwrap();
        assert_eq!(c.get(modeset::VSTARTUP_PARAM), 33);
        assert_eq!(c.get(PREFETCH), (4 * 33 - 31) << 24 | 0x8_0000);
        // And as the firmware had it, back in its mode or a slower one.
        for mode in [full_hd(), firmwares()] {
            set(&c, &found, &mode).unwrap();
            assert_eq!(c.get(modeset::VSTARTUP_PARAM), 13);
            assert_eq!(c.get(PREFETCH), 0x2808_0000);
        }
    }

    #[test]
    fn surfaces_of_rows_are_shown_and_the_console_comes_back() {
        assert!(fits(0x1000_0000, 2560 * 4, 2560));
        assert!(!fits(0x1000_0100, 2560 * 4, 2560));
        assert!(!fits(0, 1440 * 4, 1440));
        assert!(fits(0, 5888, 1440));
        assert!(!fits(0, 1280 * 4, 1920));
        // Nothing said; rows for a display; a swizzle mode; compressed rows.
        assert!(is_rows(&[]));
        let said = |word: u64| [&[0; 8][..], &word.to_le_bytes()].concat();
        assert!(is_rows(&said(1 << 63)));
        assert!(!is_rows(&said(27)));
        assert!(!is_rows(&said(1 << 5)));

        let c = Card::new();
        let found = Found::read(&c).unwrap();
        present(&c, 0x80_1000_0000, 2560);
        assert_eq!(c.get(0xeb1c), 2559);
        assert_eq!(flip::surface(&c), 0x80_1000_0000);
        present_console(&c, &found, 0x80_0000_0000);
        assert_eq!((c.get(0xeb1c), flip::surface(&c)), (0xa00, 0x80_0000_0000));
    }

    #[test]
    fn a_mode_with_no_timing_changes_nothing() {
        let c = Card::new();
        let found = Found::read(&c).unwrap();
        let bad = Mode {
            htotal: 100,
            ..full_hd()
        };
        assert!(matches!(set(&c, &found, &bad), Err(Error::Timing(_))));
        assert!(c.log.borrow().is_empty());
    }

    #[test]
    fn a_generator_that_does_not_answer_is_reported() {
        let c = Card {
            hangs: true,
            ..Card::new()
        };
        assert_eq!(stop(&c, &|_| {}), Err(Error::StopTimeout(0x1_0103)));
    }
}
