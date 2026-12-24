// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Turning a pipe on and off over HDMI or DVI (`hsw_crtc_enable`,
//! `hsw_crtc_disable`, `intel_ddi.c`): a PLL makes the pixel clock, the port
//! and the transcoder take it from there, the transcoder makes the timings,
//! and the port's buffer drives the wires. Off is the same backwards.
//!
//! The planes are the caller's: they go on after the pipe. The waits are a
//! function of the caller's too, for a panic can spin but not sleep.

use crate::display::{self, Pipe, Span};
use crate::packet::Packet;
use crate::regs::{self, pipe, transcoder};
use crate::vbt::Port;
use crate::watermark::Share;
use crate::{Registers, Write, plane, pll};

const ENABLE: u32 = 1 << 31;
/// The pipe runs, whatever was asked of it last.
const RUNNING: u32 = 1 << 30;
/// The colours the matrix makes: 16 to 235 instead of 0 to 255.
const LIMITED_SCALE: u32 = (235 - 16) << 4;
const LIMITED_OFFSET: u32 = 16 << 4;
/// Where no plane is, the matrix applies too.
const BOTTOM_MATRIX: u32 = 1 << 30;
/// The port field and the mode field of a transcoder's function.
const FUNCTION_PORT: u32 = 7 << 28;
const FUNCTION_MODE: u32 = 7 << 24;
const FUNCTION_DVI: u32 = 1 << 24;

/// The transmitter's settings for HDMI, by signal level (`_skl_trans_hdmi`),
/// each with the boost it wants.
const LEVELS: [(u32, u32, u8); 11] = [
    (0x0000_0018, 0xac, 0),
    (0x0000_5012, 0x9d, 0),
    (0x0000_7011, 0x88, 0),
    (0x0000_0018, 0xa1, 0),
    (0x0000_0018, 0x98, 0),
    (0x0000_4013, 0x88, 0),
    (0x8000_6012, 0xcd, 1),
    (0x0000_0018, 0xdf, 0),
    (0x8000_3015, 0xcd, 1),
    (0x8000_3015, 0xc0, 1),
    (0x8000_0018, 0xc0, 1),
];
/// The one for a table that names none.
const LEVEL_DEFAULT: usize = 8;

/// How a port's transmitter is to be set, by the board's maker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transmitter {
    pub port: Port,
    /// `None`: the usual one.
    pub level: Option<u8>,
    /// More current than the level's own.
    pub boost: Option<u8>,
}

/// What a pipe is to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Setup {
    pub to: Transmitter,
    pub pixel_khz: u32,
    pub horizontal: Span,
    pub vertical: Span,
    /// Whether the horizontal and the vertical sync pulses are high.
    pub sync_high: (bool, bool),
    /// Colours go from 16 to 235, as a television takes them. The planes
    /// must go through the matrix then.
    pub limited: bool,
    /// What the picture is; `None` for a DVI monitor, which takes no packets.
    pub picture: Option<Packet>,
    /// More of the same, for the modes the first cannot name.
    pub vendor: Option<Packet>,
}

/// Why a mode was not set. The pipe is off then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The GPU is gone.
    Gone,
    /// No divider makes that clock.
    Clock,
    /// Every PLL is in use.
    NoPll,
    /// The PLL did not lock.
    NotLocked,
    /// The port got no power.
    NoPower,
}

/// The slowest and the fastest pixel clock over HDMI, in kHz.
pub const SLOWEST_KHZ: u32 = 25_000;
pub const FASTEST_KHZ: u32 = 300_000;

const fn port_at(base: u32, port: Port) -> u32 {
    base + port.index() * 0x100
}

/// The register that turns PLL `id` on.
const fn pll_control(id: u32) -> u32 {
    match id {
        1 => regs::LCPLL2_CTL,
        2 => regs::WRPLL_CTL1,
        _ => regs::WRPLL_CTL2,
    }
}

fn change(w: &(impl Registers + Write), at: u32, clear: u32, set: u32) -> Option<()> {
    w.write(at, w.read(at)? & !clear | set);
    Some(())
}

/// Waits up to `limit` microseconds, in steps of `step`, for `done`.
fn wait(limit: u32, step: u32, pause_us: &dyn Fn(u32), done: impl Fn() -> Option<bool>) -> bool {
    for _ in 0..=limit / step {
        match done() {
            Some(true) => return true,
            Some(false) => pause_us(step),
            None => return false,
        }
    }
    false
}

/// Whether `pipe` sends `setup`'s timings to its port now, whatever it says
/// of the colours.
#[must_use]
pub fn runs(r: &impl Registers, pipe: Pipe, setup: &Setup) -> bool {
    let at = |reg: u32| r.read(reg + pipe.offset());
    at(transcoder::CONF).is_some_and(|c| c & ENABLE != 0)
        // HDMI or DVI: the picture is the same.
        && at(transcoder::DDI_FUNC_CTL)
            .is_some_and(|f| (f ^ setup.function()) & !FUNCTION_DVI == 0)
        && setup
            .timings()
            .into_iter()
            .all(|(reg, value)| at(reg) == Some(value))
        && display::port_clock(r, setup.to.port).is_some_and(|khz| setup.near(khz))
}

/// Whether `pipe`'s planes are to go through its matrix, as the last mode set
/// left it.
#[must_use]
pub fn limited(r: &impl Registers, pipe: Pipe) -> bool {
    r.read(pipe::BOTTOM_COLOUR + pipe.offset())
        .is_some_and(|c| c & BOTTOM_MATRIX != 0)
}

impl Setup {
    /// Whether the two are the same timings on the same port, whatever is
    /// said of the colours.
    #[must_use]
    pub fn same_timings(&self, other: &Self) -> bool {
        (self.function() ^ other.function()) & !FUNCTION_DVI == 0
            && self.timings() == other.timings()
            && self.near(other.pixel_khz)
    }

    /// Whether `khz` is its clock: two modes can differ in no more.
    fn near(&self, khz: u32) -> bool {
        self.pixel_khz.abs_diff(khz) <= self.pixel_khz / 1000
    }

    /// The transcoder's function: the port, the kind of link and the sync
    /// pulses, at 8 bits a colour.
    fn function(&self) -> u32 {
        ENABLE
            | self.to.port.index() << 28
            | if self.picture.is_none() {
                FUNCTION_DVI
            } else {
                0
            }
            | u32::from(self.sync_high.1) << 17
            | u32::from(self.sync_high.0) << 16
    }

    fn timings(&self) -> [(u32, u32); 7] {
        let (h, v) = (&self.horizontal, &self.vertical);
        let pair = |last: u32, first: u32| (last - 1) << 16 | (first - 1);
        [
            (transcoder::HTOTAL, pair(h.total, h.active)),
            (transcoder::HBLANK, pair(h.total, h.active)),
            (transcoder::HSYNC, pair(h.sync_end, h.sync_start)),
            (transcoder::VTOTAL, pair(v.total, v.active)),
            (transcoder::VBLANK, pair(v.total, v.active)),
            (transcoder::VSYNC, pair(v.sync_end, v.sync_start)),
            (pipe::SRC, pair(h.active, v.active)),
        ]
    }

    fn valid(&self) -> bool {
        let span = |s: &Span, most: u32| {
            (1..=s.sync_start).contains(&s.active)
                && s.sync_start <= s.sync_end
                && s.sync_end <= s.total
                && s.total <= most
        };
        (SLOWEST_KHZ..=FASTEST_KHZ).contains(&self.pixel_khz)
            && span(&self.horizontal, 8192)
            && span(&self.vertical, 8192)
    }
}

/// Turns `pipe`, which is off, on with no plane showing.
///
/// # Errors
///
/// [`Error`]; the pipe is off then.
pub fn enable(
    w: &(impl Registers + Write),
    pipe: Pipe,
    setup: &Setup,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    if !setup.valid() {
        return Err(Error::Clock);
    }
    let dividers = pll::hdmi(setup.pixel_khz).ok_or(Error::Clock)?;
    let id = free_pll(w)?;
    let done = start_pll(w, id, dividers, pause_us)
        .and_then(|()| start_port_clock(w, setup.to.port, id, pause_us));
    if let Err(e) = done {
        stop_clocks(w, setup.to.port, Some(id));
        return Err(e);
    }
    configure(w, pipe, setup).ok_or(Error::Gone)?;

    let at = |reg: u32| reg + pipe.offset();
    w.write(at(transcoder::DDI_FUNC_CTL), setup.function());
    w.write(at(transcoder::CONF), ENABLE);
    let _ = w.read(at(transcoder::CONF));
    start_port(w, &setup.to, pause_us).ok_or(Error::Gone)
}

/// The first PLL that is off, of those that are not the display clock's.
fn free_pll(r: &impl Registers) -> Result<u32, Error> {
    for id in 1..4 {
        if r.read(pll_control(id)).ok_or(Error::Gone)? & ENABLE == 0 {
            return Ok(id);
        }
    }
    Err(Error::NoPll)
}

/// `skl_ddi_pll_enable`.
fn start_pll(
    w: &(impl Registers + Write),
    id: u32,
    dividers: pll::Dividers,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    const LOCK_US: u32 = 5000;
    /// Settings of its own, and dividers of its own.
    const OVERRIDE: u32 = 1 << 0;
    const HDMI: u32 = 1 << 5;
    change(
        w,
        regs::DPLL_CTRL1,
        0x3f << (id * 6),
        (OVERRIDE | HDMI) << (id * 6),
    )
    .ok_or(Error::Gone)?;
    let _ = w.read(regs::DPLL_CTRL1);
    let at = (id - 1) * 8;
    w.write(regs::DPLL1_CFGCR1 + at, dividers.first);
    w.write(regs::DPLL1_CFGCR2 + at, dividers.second);
    let _ = w.read(regs::DPLL1_CFGCR2 + at);
    change(w, pll_control(id), 0, ENABLE).ok_or(Error::Gone)?;
    let locked = || Some(w.read(regs::DPLL_STATUS)? & 1 << (id * 8) != 0);
    if wait(LOCK_US, 50, pause_us, locked) {
        Ok(())
    } else {
        Err(Error::NotLocked)
    }
}

/// The request bit of a port's power; its state is the bit below.
const fn port_power(port: Port) -> u32 {
    let well = match port {
        Port::A | Port::E => 1,
        Port::B => 2,
        Port::C => 3,
        Port::D => 4,
    };
    2 << (well * 2)
}

/// Feeds `port` from PLL `id`, and gives its wires power.
fn start_port_clock(
    w: &(impl Registers + Write),
    port: Port,
    id: u32,
    pause_us: &dyn Fn(u32),
) -> Result<(), Error> {
    const POWER_US: u32 = 1000;
    let n = port.index();
    change(
        w,
        regs::DPLL_CTRL2,
        1 << (n + 15) | 3 << (n * 3 + 1),
        id << (n * 3 + 1) | 1 << (n * 3),
    )
    .ok_or(Error::Gone)?;
    let request = port_power(port);
    change(w, regs::HSW_PWR_WELL_CTL2, 0, request).ok_or(Error::Gone)?;
    let powered = || Some(w.read(regs::HSW_PWR_WELL_CTL2)? & request >> 1 != 0);
    if wait(POWER_US, 10, pause_us, powered) {
        Ok(())
    } else {
        Err(Error::NoPower)
    }
}

/// All that must be right before the pipe runs.
fn configure(w: &(impl Registers + Write), pipe: Pipe, setup: &Setup) -> Option<()> {
    let n = pipe as u32;
    let at = |reg: u32| reg + pipe.offset();
    w.write(
        regs::TRANS_CLK_SEL_A + n * 4,
        (setup.to.port.index() + 1) << 29,
    );
    let packets = at(transcoder::PACKETS);
    change(w, packets, crate::packet::ALL, 0)?;
    for (p, first, on) in [
        (
            setup.picture,
            transcoder::PICTURE_PACKET,
            crate::packet::PICTURE,
        ),
        (
            setup.vendor,
            transcoder::VENDOR_PACKET,
            crate::packet::VENDOR,
        ),
    ] {
        let Some(p) = p else { continue };
        // Every word there is room for, for its check to be right.
        for (reg, word) in (at(first)..).step_by(4).zip(p.words()) {
            w.write(reg, word);
        }
        change(w, packets, 0, on)?;
    }

    // 8 bits a colour, no dithering.
    w.write(at(pipe::MISC), 0);
    for (reg, value) in setup.timings() {
        w.write(at(reg), value);
    }
    w.write(at(transcoder::VSYNC_SHIFT), 0);
    w.write(at(transcoder::MULTIPLIER), 0);
    // The frame starts at the first line of blanking.
    change(w, regs::CHICKEN_TRANS_A + n * 4, 3 << 27, 0)?;
    w.write(at(transcoder::CONF), 0);

    colours(w, pipe, setup.limited);
    // How long a line takes, in eighths of a microsecond.
    let line = (setup.horizontal.total * 8000).div_ceil(setup.pixel_khz);
    w.write(regs::LINE_TIME_A + n * 4, line.min(0x1ff));
    Some(())
}

/// The matrix, for limited colours, and black where no plane is.
fn colours(w: &impl Write, pipe: Pipe, limited: bool) {
    let n = pipe as u32;
    let matrix = regs::MATRIX_A + n * 0x100;
    if limited {
        // Offsets before; the diagonal, two to a register; offsets after.
        for (at, value) in [
            (0x20, 0),
            (0x24, 0),
            (0x28, 0),
            (0, LIMITED_SCALE << 16),
            (4, 0),
            (8, LIMITED_SCALE),
            (0xc, 0),
            (0x10, 0),
            (0x14, LIMITED_SCALE << 16),
            (0x30, LIMITED_OFFSET),
            (0x34, LIMITED_OFFSET),
            (0x38, LIMITED_OFFSET),
        ] {
            w.write(matrix + at, value);
        }
    }
    w.write(
        pipe::BOTTOM_COLOUR + pipe.offset(),
        if limited { BOTTOM_MATRIX } else { 0 },
    );
    w.write(regs::GAMMA_MODE_A + n * 0x800, 0);
    // The last: it makes the rest take effect.
    w.write(regs::MATRIX_MODE_A + n * 0x100, 0);
}

/// Sets the transmitter and turns it on (`intel_enable_ddi_hdmi`).
fn start_port(
    w: &(impl Registers + Write),
    to: &Transmitter,
    pause_us: &dyn Fn(u32),
) -> Option<()> {
    let n = to.port.index();
    let level = to.level.map_or(LEVEL_DEFAULT, usize::from);
    let (first, second, own) = *LEVELS.get(level).unwrap_or(&LEVELS[LEVEL_DEFAULT]);
    let at = regs::SIGNAL_LEVELS_A + n * regs::LEVELS_STRIDE + regs::HDMI_LEVEL * 8;
    let boosted = if to.boost.is_some() { ENABLE } else { 0 };
    w.write(at, first | boosted);
    w.write(at + 4, second);
    let boost = u32::from(to.boost.unwrap_or(own));
    let (field, none) = (8 + 3 * n, 1 << (23 + n));
    change(
        w,
        regs::TX_BOOST,
        7 << field | none,
        if boost == 0 { none } else { boost << field },
    )?;

    // Workaround 1143: the bits are in the register of a transcoder, but
    // are the port's.
    let (chicken, bits) = match to.port {
        Port::A => (3, 3 << 18),
        Port::B => (0, 3 << 18),
        Port::C => (1, 3 << 18),
        Port::D => (2, 3 << 18),
        Port::E => (0, 3 << 16),
    };
    let chicken = regs::CHICKEN_TRANS_A + chicken * 4;
    change(w, chicken, 0, bits)?;
    let _ = w.read(chicken);
    pause_us(1);
    change(w, chicken, bits, 0)?;

    // What firmware says of the lanes' order stays.
    change(w, port_at(regs::DDI_BUF_CTL_A, to.port), 0, ENABLE)?;
    // It tells nothing of when it is on.
    pause_us(600);
    Some(())
}

/// Turns `pipe` off with all that feeds it and all it feeds, whoever set it
/// up. Whether it is known to have stopped reading memory.
pub fn disable(w: &(impl Registers + Write), pipe: Pipe, pause_us: &dyn Fn(u32)) -> bool {
    const STOP_US: u32 = 100_000;
    let at = |reg: u32| reg + pipe.offset();
    for index in 0..3 {
        plane::hide(w, pipe, index);
    }
    plane::hide_cursor(w, pipe, &Share::default());
    let conf = at(transcoder::CONF);
    let Some(function) = w.read(at(transcoder::DDI_FUNC_CTL)) else {
        // Gone, and with it all it did.
        return true;
    };
    let _ = change(w, conf, ENABLE, 0);
    let stopped = wait(STOP_US, 1000, pause_us, || {
        Some(w.read(conf)? & RUNNING == 0)
    });
    w.write(
        at(transcoder::DDI_FUNC_CTL),
        function & !(ENABLE | FUNCTION_PORT | FUNCTION_MODE),
    );
    let _ = change(w, at(transcoder::PACKETS), crate::packet::ALL, 0);
    w.write(regs::TRANS_CLK_SEL_A + pipe as u32 * 4, 0);

    let port = Port::ALL
        .into_iter()
        .find(|p| function & ENABLE != 0 && p.index() == (function >> 28) & 7);
    if let Some(port) = port {
        const IDLE: u32 = 1 << 7;
        let buffer = port_at(regs::DDI_BUF_CTL_A, port);
        let _ = change(w, buffer, ENABLE, 0);
        wait(16, 1, pause_us, || Some(w.read(buffer)? & IDLE != 0));
        let id = w
            .read(regs::DPLL_CTRL2)
            .map(|c| (c >> (port.index() * 3 + 1)) & 3);
        stop_clocks(w, port, id);
    }
    stopped
}

/// Takes the power and the clock from `port`, and stops PLL `id` unless it
/// is the display clock's or another port's too.
fn stop_clocks(w: &(impl Registers + Write), port: Port, id: Option<u32>) {
    let _ = change(w, regs::HSW_PWR_WELL_CTL2, port_power(port), 0);
    let _ = change(w, regs::DPLL_CTRL2, 0, 1 << (port.index() + 15));
    let (Some(id), Some(clocks)) = (id.filter(|id| *id != 0), w.read(regs::DPLL_CTRL2)) else {
        return;
    };
    let others = Port::ALL.into_iter().any(|p| {
        let n = p.index();
        // Its clock is on, and from there, and it is on itself.
        clocks & 1 << (n + 15) == 0
            && (clocks >> (n * 3 + 1)) & 3 == id
            && w.read(port_at(regs::DDI_BUF_CTL_A, p))
                .is_some_and(|b| b & ENABLE != 0)
    });
    if !others {
        let _ = change(w, pll_control(id), ENABLE, 0);
        let _ = w.read(pll_control(id));
    }
}

#[cfg(test)]
#[path = "modeset_tests.rs"]
mod tests;
