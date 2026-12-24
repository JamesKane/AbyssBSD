// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The display engine's state, read back from its registers: what firmware
//! left running. Nothing here writes.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use crate::Registers;
use crate::regs::{self, pipe, plane, transcoder};
use crate::vbt::Port;

/// The crystal the clocks come from, in kHz (`skl_dpll0_update`).
const REFERENCE_KHZ: u32 = 24_000;

/// A pipe: the part that composes a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pipe {
    A,
    B,
    C,
}

impl Pipe {
    pub const ALL: [Self; 3] = [Self::A, Self::B, Self::C];

    /// Its letter.
    #[must_use]
    pub const fn letter(self) -> char {
        match self {
            Self::A => 'A',
            Self::B => 'B',
            Self::C => 'C',
        }
    }

    pub(crate) const fn offset(self) -> u32 {
        self as u32 * regs::PIPE_STRIDE
    }
}

/// How a transcoder sends the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Hdmi,
    Dvi,
    DisplayPort,
    /// Several monitors on one connector.
    DisplayPortMultiStream,
    Other(u8),
}

/// Active and total size in one direction, and the sync pulse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub active: u32,
    pub total: u32,
    pub sync_start: u32,
    pub sync_end: u32,
}

impl Span {
    /// The registers hold each number less one.
    const fn from_registers(total: u32, sync: u32) -> Self {
        Self {
            active: (total & 0xffff) + 1,
            total: (total >> 16) + 1,
            sync_start: (sync & 0xffff) + 1,
            sync_end: (sync >> 16) + 1,
        }
    }
}

/// A plane that is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    /// 0 for the first.
    pub index: u8,
    pub control: u32,
    pub width: u32,
    pub height: u32,
    /// Bytes from a line to the next, for a linear or X-tiled surface.
    pub pitch: u32,
    /// Its address in the global address space.
    pub surface: u32,
    /// Its part of the display buffer, in blocks.
    pub buffer: (u32, u32),
}

/// A pipe that is on, with what feeds it and what it feeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub pipe: Pipe,
    /// `None` when the port field names none this chip has.
    pub port: Option<Port>,
    pub mode: Mode,
    pub horizontal: Span,
    pub vertical: Span,
    /// Whether the horizontal and the vertical sync pulses are high.
    pub sync_high: (bool, bool),
    pub bits_per_component: u8,
    pub pll: Option<u8>,
    /// The clock of the port, in kHz; for HDMI at 8 bits, the pixel clock.
    pub clock_khz: Option<u32>,
    pub planes: Vec<Plane>,
    pub cursor: bool,
}

/// The whole of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// The display's own clock, in kHz; the crystal's when its PLL is off.
    pub cdclk_khz: u32,
    /// Whether the second power well is on, without which only pipe A's
    /// own registers answer.
    pub power_well_2: bool,
    pub active: Vec<Active>,
    /// Ports whose hot-plug line is up. Something is plugged in; a monitor
    /// has still to answer.
    pub connected: Vec<Port>,
}

/// Reads the state; `None` if a register is outside the window.
pub fn read(r: &impl Registers) -> Option<State> {
    let power_well_2 = power_well(r, 15)?;
    let mut active = Vec::new();
    if power_well_2 {
        for p in Pipe::ALL {
            active.extend(read_pipe(r, p)?);
        }
    }
    let present = r.read(regs::SDEISR)?;
    let connected = Port::ALL
        .into_iter()
        .filter(|&p| present & hotplug_bit(p) != 0)
        .collect();
    Some(State {
        cdclk_khz: cdclk(r)?,
        power_well_2,
        active,
        connected,
    })
}

/// Whether something is plugged into `port`, by its hot-plug line.
pub fn plugged(r: &impl Registers, port: Port) -> Option<bool> {
    let lines = r.read(regs::SDEISR)?;
    // All ones: the device is gone.
    Some(lines != u32::MAX && lines & hotplug_bit(port) != 0)
}

/// The port's bit in the south display's interrupt registers.
pub(crate) const fn hotplug_bit(p: Port) -> u32 {
    match p {
        Port::A => 1 << 24,
        Port::B => 1 << 21,
        Port::C => 1 << 22,
        Port::D => 1 << 23,
        Port::E => 1 << 25,
    }
}

/// Whether power well `index` is on.
fn power_well(r: &impl Registers, index: u32) -> Option<bool> {
    Some(r.read(regs::HSW_PWR_WELL_CTL2)? & (1 << (index * 2)) != 0)
}

/// Whether the display clock's PLL runs at 8640 MHz, for the link rates 1080
/// and 2160, and not at 8100.
pub(crate) fn fast_clock_pll(r: &impl Registers) -> Option<bool> {
    Some(matches!((r.read(regs::DPLL_CTRL1)? >> 1) & 7, 4 | 5))
}

/// The display clock in kHz (`skl_get_cdclk`).
pub fn cdclk(r: &impl Registers) -> Option<u32> {
    const ENABLED_AND_LOCKED: u32 = 3 << 30;
    if r.read(regs::LCPLL1_CTL)? & ENABLED_AND_LOCKED != ENABLED_AND_LOCKED {
        return Some(REFERENCE_KHZ);
    }
    let fast = fast_clock_pll(r)?;
    Some(match ((r.read(regs::CDCLK_CTL)? >> 26) & 3, fast) {
        (0, false) => 450_000,
        (0, true) => 432_000,
        (1, _) => 540_000,
        (2, false) => 337_500,
        (2, true) => 308_571,
        (_, false) => 675_000,
        (_, true) => 617_143,
    })
}

fn read_pipe(r: &impl Registers, p: Pipe) -> Option<Option<Active>> {
    const ENABLE: u32 = 1 << 31;
    let at = |reg: u32| r.read(reg + p.offset());
    // The internal panel's transcoder can feed from any pipe; no machine
    // here has one, so only a pipe's own transcoder is read.
    if at(transcoder::CONF)? & ENABLE == 0 {
        return Some(None);
    }
    let function = at(transcoder::DDI_FUNC_CTL)?;
    let port = Port::ALL
        .into_iter()
        .find(|p| p.index() == (function >> 28) & 7);
    let mode = match (function >> 24) & 7 {
        0 => Mode::Hdmi,
        1 => Mode::Dvi,
        2 => Mode::DisplayPort,
        3 => Mode::DisplayPortMultiStream,
        n => Mode::Other(u8::try_from(n).unwrap_or(u8::MAX)),
    };
    let bits_per_component = match (function >> 20) & 7 {
        0 => 8,
        1 => 10,
        2 => 6,
        3 => 12,
        _ => 0,
    };
    let pll = match port {
        Some(port) => port_pll(r.read(regs::DPLL_CTRL2)?, port),
        None => None,
    };
    let clock_khz = port.and_then(|port| pixel_clock(r, p, port));
    let mut planes = Vec::new();
    for index in 0..3u8 {
        planes.extend(read_plane(r, p, index)?);
    }
    Some(Some(Active {
        pipe: p,
        port,
        mode,
        horizontal: Span::from_registers(at(transcoder::HTOTAL)?, at(transcoder::HSYNC)?),
        vertical: Span::from_registers(at(transcoder::VTOTAL)?, at(transcoder::VSYNC)?),
        sync_high: (function & (1 << 16) != 0, function & (1 << 17) != 0),
        bits_per_component,
        pll,
        clock_khz,
        planes,
        cursor: at(pipe::CURSOR_CTL)? & 0x27 != 0,
    }))
}

/// The PLL a port's clock comes from, unless the clock is off.
fn port_pll(control: u32, port: Port) -> Option<u8> {
    let n = port.index();
    (control & (1 << (n + 15)) == 0)
        .then(|| u8::try_from((control >> (n * 3 + 1)) & 3).unwrap_or(0))
}

/// The clock `port` gets, in kHz.
fn port_clock(r: &impl Registers, port: Port) -> Option<u32> {
    pll_clock(r, port_pll(r.read(regs::DPLL_CTRL2)?, port)?)?
}

/// The clock of the pixels `pipe` sends to `port`, in kHz. Over DisplayPort it
/// is a part of the link's.
pub(crate) fn pixel_clock(r: &impl Registers, pipe: Pipe, port: Port) -> Option<u32> {
    let khz = port_clock(r, port)?;
    let at = |reg: u32| r.read(reg + pipe.offset());
    if !matches!((at(transcoder::DDI_FUNC_CTL)? >> 24) & 7, 2 | 3) {
        return Some(khz);
    }
    let (m, n) = (at(transcoder::LINK_M)?, at(transcoder::LINK_N)?);
    let khz = (u64::from(khz) * u64::from(m) + u64::from(n) / 2).checked_div(u64::from(n))?;
    u32::try_from(khz).ok()
}

/// PLL `id`'s output for a port in kHz: `None` inside for settings with no
/// meaning.
fn pll_clock(r: &impl Registers, id: u8) -> Option<Option<u32>> {
    let control = r.read(regs::DPLL_CTRL1)? >> (u32::from(id) * 6);
    // PLL 0 is the display clock's, and has no dividers of its own.
    if id > 0 && control & (1 << 5) != 0 {
        let at = u32::from(id - 1) * 8;
        let first = r.read(regs::DPLL1_CFGCR1 + at)?;
        let second = r.read(regs::DPLL1_CFGCR2 + at)?;
        return Some(hdmi_clock(first, second));
    }
    Some(Some(match (control >> 1) & 7 {
        0 => 540_000,
        1 => 270_000,
        2 => 162_000,
        3 => 324_000,
        4 => 216_000,
        5 => 432_000,
        _ => return Some(None),
    }))
}

/// A PLL's clock from its dividers (`skl_ddi_wrpll_get_freq`), in kHz.
#[must_use]
pub fn hdmi_clock(first: u32, second: u32) -> Option<u32> {
    let p = match (second >> 2) & 7 {
        0 => 1,
        1 => 2,
        2 => 3,
        // 5 is a mistake some firmware makes for 4, which hardware forgives.
        4 | 5 => 7,
        _ => return None,
    };
    let q = if second & (1 << 7) != 0 {
        (second >> 8) & 0xff
    } else {
        1
    };
    let k = match (second >> 5) & 3 {
        0 => 5,
        1 => 2,
        2 => 3,
        _ => 1,
    };
    let oscillator =
        (first & 0x1ff) * REFERENCE_KHZ + ((first >> 9) & 0x7fff) * REFERENCE_KHZ / 0x8000;
    oscillator.checked_div(p * q * k * 5)
}

fn read_plane(r: &impl Registers, p: Pipe, index: u8) -> Option<Option<Plane>> {
    const ENABLE: u32 = 1 << 31;
    let at = |reg: u32| r.read(reg + p.offset() + u32::from(index) * plane::STRIDE_PLANE);
    let control = at(plane::CTL)?;
    if control & ENABLE == 0 {
        return Some(None);
    }
    let size = at(plane::SIZE)?;
    let buffer = at(plane::BUF_CFG)?;
    // The stride's unit is 64 bytes, or a tile's width.
    let unit = if (control >> 10) & 7 == 0 { 64 } else { 512 };
    Some(Some(Plane {
        index,
        control,
        width: (size & 0xffff) + 1,
        height: (size >> 16) + 1,
        pitch: (at(plane::STRIDE)? & 0xfff) * unit,
        surface: at(plane::SURF)? & 0xffff_f000,
        // The end is the last block, inclusive.
        buffer: (buffer & 0xfff, ((buffer >> 16) & 0xfff) + 1),
    }))
}

impl State {
    /// The state in words, a line for each thing.
    #[must_use]
    pub fn describe(&self) -> String {
        let mut o = String::new();
        let _ = writeln!(o, "display clock {} kHz", self.cdclk_khz);
        if !self.power_well_2 {
            let _ = writeln!(o, "power well 2 is off: no output runs");
        }
        for a in &self.active {
            let _ = write!(
                o,
                "pipe {}: {}x{} (total {}x{}), {:?} on port {}, {} bits a component",
                a.pipe.letter(),
                a.horizontal.active,
                a.vertical.active,
                a.horizontal.total,
                a.vertical.total,
                a.mode,
                a.port.map_or('?', Port::letter),
                a.bits_per_component,
            );
            if let (Some(pll), Some(khz)) = (a.pll, a.clock_khz) {
                let _ = write!(o, ", PLL {pll} at {khz} kHz");
            }
            let _ = writeln!(o, "{}", if a.cursor { ", cursor" } else { "" });
            for l in &a.planes {
                let _ = writeln!(
                    o,
                    "  plane {}: {}x{}, {} bytes a line, at {:#x}, control {:#010x}, \
                     buffer blocks {}-{}",
                    l.index + 1,
                    l.width,
                    l.height,
                    l.pitch,
                    l.surface,
                    l.control,
                    l.buffer.0,
                    l.buffer.1,
                );
            }
        }
        let _ = write!(o, "hot-plug lines up on ports:");
        for p in &self.connected {
            let _ = write!(o, " {}", p.letter());
        }
        o.push_str(if self.connected.is_empty() {
            " none\n"
        } else {
            "\n"
        });
        o
    }
}

/// Every register worth keeping from a machine, in order: the clocks and
/// ports, then each pipe's if their power is on.
pub fn registers(power_well_2: bool) -> impl Iterator<Item = u32> {
    const FIXED: [u32; 21] = [
        regs::SKL_FUSE_STATUS,
        regs::FUSE_STRAP,
        regs::FPGA_DBG,
        regs::DISP_ARB_CTL,
        regs::DBUF_CTL,
        regs::HSW_PWR_WELL_CTL1,
        regs::HSW_PWR_WELL_CTL2,
        regs::DC_STATE_EN,
        regs::CDCLK_CTL,
        regs::LCPLL1_CTL,
        regs::LCPLL2_CTL,
        regs::WRPLL_CTL1,
        regs::WRPLL_CTL2,
        regs::SKL_DFSM,
        regs::DPLL_CTRL1,
        regs::DPLL_CTRL2,
        regs::DPLL_STATUS,
        regs::SFUSE_STRAP,
        regs::SDEISR,
        regs::PCH_PORT_HOTPLUG,
        regs::PCH_RAWCLK_FREQ,
    ];
    const PIPE: [u32; 14] = [
        transcoder::HTOTAL,
        transcoder::HBLANK,
        transcoder::HSYNC,
        transcoder::VTOTAL,
        transcoder::VBLANK,
        transcoder::VSYNC,
        pipe::SRC,
        transcoder::DDI_FUNC_CTL,
        transcoder::CONF,
        pipe::DSL,
        pipe::MISC,
        pipe::FRAME_COUNT,
        pipe::CURSOR_CTL,
        pipe::CURSOR_BUF_CFG,
    ];
    const PLANE: [u32; 9] = [
        plane::CTL,
        plane::STRIDE,
        plane::POS,
        plane::SIZE,
        plane::SURF,
        plane::OFFSET,
        plane::SURF_LIVE,
        plane::WM_TRANS,
        plane::BUF_CFG,
    ];
    let dividers = (0..6).map(|n| regs::DPLL1_CFGCR1 + n * 4);
    let ports = (0..5).map(|n| regs::DDI_BUF_CTL_A + n * 0x100);
    let clocks = (0..3).map(|n| regs::TRANS_CLK_SEL_A + n * 4);
    let pipes = Pipe::ALL
        .into_iter()
        .filter(move |_| power_well_2)
        .flat_map(|p| {
            let planes = (0..3).flat_map(|n| {
                let levels = (0..8).map(|l| plane::WM + l * 4);
                PLANE
                    .into_iter()
                    .chain(levels)
                    .map(move |reg| reg + n * plane::STRIDE_PLANE)
            });
            PIPE.into_iter()
                .chain(planes)
                .map(move |reg| reg + p.offset())
        });
    FIXED
        .into_iter()
        .chain(dividers)
        .chain(ports)
        .chain(clocks)
        .chain(pipes)
        .chain(link_registers(power_well_2))
}

/// What a port sends besides the picture, and how strongly.
fn link_registers(power_well_2: bool) -> impl Iterator<Item = u32> {
    let level =
        |port: u32| regs::SIGNAL_LEVELS_A + port * regs::LEVELS_STRIDE + regs::HDMI_LEVEL * 8;
    let levels = (0..5).flat_map(move |p| [level(p), level(p) + 4]);
    let chicken = (0..4).map(|n| regs::CHICKEN_TRANS_A + n * 4);
    let lines = (0..3).map(|n| regs::LINE_TIME_A + n * 4);
    let pipes = (0..3).filter(move |_| power_well_2).flat_map(|n| {
        let matrix = [0, 4, 8, 12, 16, 20, 24, 32, 36, 40, 48, 52, 56]
            .into_iter()
            .map(move |at| regs::MATRIX_A + at + n * 0x100);
        let packet = (0..8).map(|w| transcoder::PICTURE_PACKET + w * 4);
        let own = [transcoder::MULTIPLIER, transcoder::PACKETS]
            .into_iter()
            .chain(packet)
            .chain([pipe::BOTTOM_COLOUR])
            .map(move |reg| reg + n * regs::PIPE_STRIDE);
        matrix.chain([regs::GAMMA_MODE_A + n * 0x800]).chain(own)
    });
    [regs::TX_BOOST]
        .into_iter()
        .chain(levels)
        .chain(chicken)
        .chain(lines)
        .chain(pipes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::vec;

    struct Model(BTreeMap<u32, u32>);

    impl Registers for Model {
        fn read(&self, offset: u32) -> Option<u32> {
            Some(self.0.get(&offset).copied().unwrap_or(0))
        }
    }

    /// 1920x1080 at 148.5 MHz over HDMI on port B, from PLL 1, as firmware
    /// sets the `OptiPlex` 3060 up.
    fn hdmi() -> Model {
        Model(BTreeMap::from([
            (regs::HSW_PWR_WELL_CTL2, 0x5000_0000),
            (regs::LCPLL1_CTL, 0xc000_0000),
            (regs::DPLL_CTRL1, 1 << 11 | 2 << 1 | 1),
            (regs::CDCLK_CTL, 3 << 26),
            // Port B from PLL 1.
            (regs::DPLL_CTRL2, 1 << 4),
            // 8910 MHz: 371.25 times the crystal, over 2, 2, 3 and 5.
            (regs::DPLL1_CFGCR1, 1 << 31 | 0x2000 << 9 | 371),
            (regs::DPLL1_CFGCR2, 2 << 8 | 1 << 7 | 2 << 5 | 1 << 2),
            (transcoder::CONF, 0xc000_0000),
            (transcoder::DDI_FUNC_CTL, 0x9000_0000),
            (transcoder::HTOTAL, 2199 << 16 | 1919),
            (transcoder::HSYNC, 2051 << 16 | 2007),
            (transcoder::VTOTAL, 1124 << 16 | 1079),
            (transcoder::VSYNC, 1088 << 16 | 1083),
            (plane::CTL, 0x8400_0000),
            (plane::SIZE, 1079 << 16 | 1919),
            (plane::STRIDE, 120),
            (plane::BUF_CFG, 445 << 16),
            (regs::SDEISR, 1 << 21),
        ]))
    }

    #[test]
    fn firmwares_hdmi_mode() {
        let s = read(&hdmi()).unwrap();
        assert_eq!(s.cdclk_khz, 675_000);
        assert_eq!(s.connected, vec![Port::B]);
        let [a] = &s.active[..] else {
            panic!("{:?}", s.active)
        };
        assert_eq!(
            (a.pipe, a.port, a.mode),
            (Pipe::A, Some(Port::B), Mode::Hdmi)
        );
        assert_eq!((a.pll, a.clock_khz), (Some(1), Some(148_500)));
        assert_eq!((a.horizontal.active, a.horizontal.total), (1920, 2200));
        assert_eq!((a.vertical.active, a.vertical.total), (1080, 1125));
        assert_eq!((a.vertical.sync_start, a.vertical.sync_end), (1084, 1089));
        let [p] = a.planes[..] else {
            panic!("{:?}", a.planes)
        };
        assert_eq!((p.width, p.height, p.pitch), (1920, 1080, 7680));
        assert_eq!(p.buffer, (0, 446));
    }

    /// The registers of the machine itself, as our driver read them.
    #[test]
    fn the_captured_registers() {
        const CAPTURE: &str =
            include_str!("../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt");
        let hex = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
        let m = CAPTURE.lines().map(|l| {
            let (offset, value) = l.split_once(' ').unwrap();
            (hex(offset), hex(value))
        });
        let m = Model(m.collect());
        assert!(registers(true).all(|r| m.0.contains_key(&r)));
        assert_eq!(
            read(&m).unwrap().describe(),
            "display clock 675000 kHz\n\
             pipe A: 1920x1080 (total 2200x1125), Hdmi on port B, 8 bits a component, \
             PLL 1 at 148500 kHz\n\
             \x20 plane 1: 1920x1080, 7680 bytes a line, at 0x0, control 0x84000000, \
             buffer blocks 0-446\n\
             hot-plug lines up on ports: B D\n"
        );
    }

    #[test]
    fn nothing_is_read_behind_a_power_well_that_is_off() {
        let mut m = hdmi();
        m.0.insert(regs::HSW_PWR_WELL_CTL2, 0x1000_0000);
        let s = read(&m).unwrap();
        assert!(!s.power_well_2 && s.active.is_empty());
        assert!(registers(false).all(|r| !(0x6_0000..0x6_4000).contains(&r) && r >> 16 != 7));
    }

    #[test]
    fn a_clock_that_is_off_or_senseless() {
        assert_eq!(cdclk(&Model(BTreeMap::new())), Some(24_000));
        assert_eq!(port_pll(1 << 16 | 1 << 4, Port::B), None);
        // No such divider, and a quotient of zero.
        assert_eq!(hdmi_clock(371, 3 << 2), None);
        assert_eq!(hdmi_clock(371, 1 << 7), None);
    }

    #[test]
    fn the_list_is_aligned_and_without_repeats() {
        let mut all: Vec<_> = registers(true).collect();
        let n = all.len();
        assert!(all.iter().all(|r| r % 4 == 0 && *r < crate::gtt::TABLE));
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
