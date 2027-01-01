// SPDX-License-Identifier: BSD-2-Clause
//! The frequencies of the graphics core and of its management unit on the SC8280XP, and the
//! votes for the power rails that go with each (02 §7): what the frequency table sent to the
//! unit is made of.
//!
//! The unit votes for the rails itself. The host only tells it, for each frequency, which of a
//! rail's levels to ask for, by the index the power manager takes; the levels a rail has come
//! from the Command DB.

use alloc::vec::Vec;

use crate::hfi::Level;

/// A frequency and the least level of its main rail that carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub hz: u32,
    pub level: u16,
}

const fn point(hz: u32, level: u16) -> Point {
    Point { hz, level }
}

/// The graphics core's frequencies on the SC8280XP, with off first (02 §7.2).
pub const SC8280XP_GX: [Point; 9] = [
    point(0, 0),
    point(270_000_000, 64),
    point(410_000_000, 128),
    point(500_000_000, 192),
    point(547_000_000, 224),
    point(606_000_000, 256),
    point(640_000_000, 320),
    point(655_000_000, 384),
    point(690_000_000, 416),
];

/// The management unit's own.
pub const SC8280XP_CX: [Point; 3] = [point(0, 0), point(200_000_000, 48), point(500_000_000, 128)];

/// The names, in the Command DB, of the core's main rail, of the rail that follows it, and of
/// the unit's two.
pub const GX_RAIL: &str = "gfx.lvl";
pub const GX_FOLLOWER: &str = "mx.lvl";
pub const CX_RAIL: &str = "cx.lvl";
pub const CX_FOLLOWER: &str = "mx.lvl";

/// The rails' levels and the bus resources' addresses as the Command DB of the Radxa Dragon
/// Q8B gives them (02 §7.1), for a machine whose Command DB cannot be read.
pub const Q8B_GFX: [u16; 9] = [0, 64, 128, 192, 224, 256, 320, 384, 416];
pub const Q8B_CX: [u16; 9] = [0, 16, 64, 128, 192, 256, 384, 416, 480];
pub const Q8B_MX: [u16; 10] = [0, 16, 128, 192, 224, 256, 320, 384, 416, 480];
pub const Q8B_BUS: crate::hfi::BusResources = crate::hfi::BusResources {
    memory: [0x0005_0004, 0x0005_0000, 0x0005_00AC],
    config: 0x0005_003C,
};

/// Why a table of votes cannot be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A rail without levels.
    NoLevels,
    /// The main rail has no level high enough for this frequency.
    TooHigh(u32),
}

/// The vote for a frequency that needs `level` of the rail with the levels `main`, whose
/// follower has the levels `follower` (02 §7.1): the main rail's first level that is no lower,
/// with its index, and the index of the follower's first such level, or of its highest.
pub fn vote(level: u16, main: &[u16], follower: &[u16]) -> Option<u32> {
    let p = main.iter().position(|&l| l >= level)?;
    let s = follower
        .iter()
        .position(|&l| l >= level)
        .or(follower.len().checked_sub(1))?;
    // A rail has sixteen levels at most.
    let (p8, s8) = (u8::try_from(p).ok()?, u8::try_from(s).ok()?);
    Some(u32::from(main[p]) << 16 | u32::from(s8) << 8 | u32::from(p8))
}

/// The table's entries for `points`.
pub fn levels(points: &[Point], main: &[u16], follower: &[u16]) -> Result<Vec<Level>, Error> {
    if main.is_empty() || follower.is_empty() {
        return Err(Error::NoLevels);
    }
    points
        .iter()
        .map(|p| {
            Ok(Level {
                vote: vote(p.level, main, follower).ok_or(Error::TooHigh(p.hz))?,
                khz: p.hz / 1000,
            })
        })
        .collect()
}
