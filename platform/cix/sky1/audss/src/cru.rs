// SPDX-License-Identifier: BSD-2-Clause
//! The audio clock and reset unit's registers (clean-room `sky1-audio`
//! specification 01): which bit gates each of its 41 clock outputs, what
//! rate each runs at, and its 16 block resets. Pure: the drivers apply it
//! to the shared register window through [`Cru`].

/// `INFO_HIFI0`: bit 0 runs the signal processor's core clock.
pub const HIFI0: usize = 0x00;
/// `INFO_CLK_GATE`: 1 runs a clock, 0 gates it (§1.1.1).
pub const CLK_GATE: usize = 0x10;
/// `INFO_CLK_DIV`: power-of-two dividers (§1.1.2).
pub const CLK_DIV: usize = 0x14;
/// `INFO_CLK_MUX`: the serial audio ports' clock sources (§1.1.3).
pub const CLK_MUX: usize = 0x18;
/// `INFO_MCLK`: the five master-clock outputs (§1.1.4).
pub const MCLK: usize = 0x70;
/// `SW_RST`: block resets, active low (§1.4).
pub const SW_RST: usize = 0x78;

/// Clock outputs, IDs 0 … 40 (§1.2.2).
pub const OUTPUTS: u32 = 41;
/// Block resets, lines 0 … 15 (§1.4).
pub const RESETS: u32 = 16;

/// The register word a clock's gate is in and its bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Gate {
    /// The register's offset.
    pub offset: usize,
    /// The bit.
    pub bit: u32,
}

/// How an output is switched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// It always runs.
    Always,
    /// It runs while its gate bit is set.
    Gated(Gate),
}

const fn gated(offset: usize, bit: u32) -> Option<Switch> {
    Some(Switch::Gated(Gate { offset, bit }))
}

/// Output `id`'s switch, or `None` for no such output. Several outputs share
/// a bit (both of the HDA's, both of an I2S port's), and gating the bit
/// stops all of them, so the driver counts enables per bit.
#[must_use]
pub const fn gate_of(id: u32) -> Option<Switch> {
    match id {
        0..=2 | 4 | 5 => Some(Switch::Always),
        3 => gated(HIFI0, 0),
        6 => gated(CLK_GATE, 16),
        7 | 8 => gated(CLK_GATE, 14),
        9 => gated(CLK_GATE, 15),
        10 | 11 => gated(CLK_GATE, 10),
        12 | 13 => gated(CLK_GATE, 11),
        14 => gated(CLK_GATE, 12),
        15 => gated(CLK_GATE, 13),
        16..=25 => gated(CLK_GATE, id - 16),
        26..=35 => gated(CLK_GATE, id - 26),
        36..=40 => gated(MCLK, id - 36),
        _ => None,
    }
}

/// The six parents' rates, `audio_clk0` … `audio_clk5` (§1.2.1).
pub type Parents = [u64; 6];

/// The parents, their names in `CLKT`, and the rates the subsystem runs
/// them at (§1.2.1; Linux sets these at probe).
pub const PARENTS: [(&str, u64); 6] = [
    ("audio_clk0", 294_912_000),
    ("audio_clk1", 344_064_000),
    ("audio_clk2", 270_950_400),
    ("audio_clk3", 316_108_800),
    ("audio_clk4", 800_000_000),
    ("audio_clk5", 48_000_000),
];

/// The CRU words a rate depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    /// `INFO_CLK_DIV`.
    pub div: u32,
    /// `INFO_CLK_MUX`.
    pub mux: u32,
    /// `INFO_MCLK`.
    pub mclk: u32,
}

/// Output `id`'s rate in Hz, or `None` for no such output or a selector
/// or divider code the specification does not define.
#[must_use]
pub fn rate(id: u32, p: &Parents, s: Setting) -> Option<u64> {
    let shared = 1u64 << (s.div & 3);
    let (clk4_2, clk4_4, clk5_2) = (p[4] / 2, p[4] / 4, p[5] / 2);
    Some(match id {
        0 => clk4_2,
        1 => clk4_4,
        2 => clk5_2,
        3 => p[4] / shared,
        4 | 6 | 7 | 9 => clk4_2 / shared,
        5 | 12 | 16..=25 => clk4_4 / shared,
        8 => p[5],
        10 | 11 | 13 => clk5_2,
        14 | 15 => clk4_4,
        26..=35 => {
            let n = id - 26;
            let sel = (s.mux >> (2 * n)) & 3;
            let parent = match (n, sel) {
                (3 | 4, v) => p[v as usize],
                (_, 0) => p[0],
                (_, 1) => p[2],
                _ => return None,
            };
            parent >> ((s.div >> (2 + 2 * n)) & 3)
        }
        36..=40 => {
            let k = id - 36;
            let parent = if s.mclk >> (5 + k) & 1 == 0 {
                p[0]
            } else {
                p[2]
            };
            let by = match (s.mclk >> (10 + 3 * k)) & 7 {
                0 => 6,
                2 => 12,
                3 => 18,
                _ => return None,
            };
            parent / by
        }
        _ => return None,
    })
}

/// A block reset's bit in `SW_RST` (the line's index), or `None`.
#[must_use]
pub const fn reset_bit(line: u32) -> Option<u32> {
    if line < RESETS { Some(line) } else { None }
}

/// The CRU's words, shared with other drivers: reads, and changes of some
/// bits of a word under the owner's lock.
pub trait Cru: Send + Sync {
    /// The word at `offset`.
    fn read(&self, offset: usize) -> Option<u32>;
    /// Sets the bits of `mask` at `offset` to those of `value`.
    fn update(&self, offset: usize, mask: u32, value: u32) -> Option<()>;
}

impl Cru for bus::region::RegionHandle {
    fn read(&self, offset: usize) -> Option<u32> {
        bus::region::RegionHandle::read(self, offset).ok()
    }

    fn update(&self, offset: usize, mask: u32, value: u32) -> Option<()> {
        bus::region::RegionHandle::update(self, offset, mask, value).ok()
    }
}
