// SPDX-License-Identifier: BSD-2-Clause
//! Votes for the buses' bandwidth, without hardware: what a path through the SoC's buses asks of
//! each bus clock manager it crosses (SC8280XP specification 03 §4.3; Iris specification 01 §2).
//!
//! The power manager keeps one vote a manager for this system, each write replaces the last,
//! and boot firmware's cannot be read back. Most managers on the video codec's paths carry the
//! CPUs' and the display's traffic too, and a vote worked out from the codec's needs alone would
//! lower what holds those up: so only [`VIDEO_OWN`] is ever sent, the one manager that the codec
//! alone uses. On the Radxa Dragon Q8B the codec's registers answer with the votes as firmware
//! leaves them (docs/hardware/radxa-dragon-q8b/vpu.md).

use alloc::vec::Vec;

use qcom_cmddb::{Kind, Table};

use crate::hw::Command;

/// What a path asks of one manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The bandwidth, as a port of this width in bytes and this many channels carries it.
    Port {
        manager: &'static str,
        width: u32,
        channels: u32,
    },
    /// Bits of a mask, while the path carries anything.
    Mask { manager: &'static str, bits: u16 },
}

/// The path by which the CPUs reach the video codec's registers.
pub const VIDEO_REGISTERS: &[Ask] = &[
    Ask::Port {
        manager: "SH2",
        width: 32,
        channels: 2,
    },
    Ask::Port {
        manager: "CN0",
        width: 16,
        channels: 1,
    },
    Ask::Port {
        manager: "CN1",
        width: 4,
        channels: 1,
    },
];

/// The path by which the video codec reaches memory.
pub const VIDEO_MEMORY: &[Ask] = &[
    Ask::Port {
        manager: "MM1",
        width: 32,
        channels: 1,
    },
    Ask::Port {
        manager: "MM1",
        width: 32,
        channels: 2,
    },
    Ask::Port {
        manager: "SH0",
        width: 16,
        channels: 8,
    },
    Ask::Port {
        manager: "MC0",
        width: 4,
        channels: 8,
    },
    Ask::Mask {
        manager: "ACV",
        bits: 1 << 3,
    },
];

/// The part of [`VIDEO_MEMORY`] that no other device shares: the display goes through another
/// manager of the multimedia bus.
pub const VIDEO_OWN: &[Ask] = &[
    Ask::Port {
        manager: "MM1",
        width: 32,
        channels: 1,
    },
    Ask::Port {
        manager: "MM1",
        width: 32,
        channels: 2,
    },
];

/// A bus clock manager, as the Command DB has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manager {
    pub addr: u32,
    /// What one step of a vote stands for.
    pub unit: u32,
    pub width: u16,
    /// The clock domain whose managers change together.
    pub domain: u8,
}

impl Manager {
    /// The manager `name`, if the table has it as one, with a unit.
    #[must_use]
    pub fn find(table: &Table<'_>, name: &str) -> Option<Self> {
        let r = table.find(name).filter(|r| r.kind() == Kind::Bcm)?;
        let (unit, width) = r.bcm().filter(|&(unit, _)| unit != 0)?;
        Some(Self {
            addr: r.addr,
            unit,
            width,
            domain: *r.data.get(6)?,
        })
    }
}

/// The largest value of either half of a vote.
const MOST: u64 = 0x3FFF;
/// A command's word: the last of its clock domain, and not empty.
const COMMIT: u32 = 1 << 30;
const VALID: u32 = 1 << 29;

/// The two halves of the vote that a port's share of `average` and `peak` (kB/s) is at `m`.
#[must_use]
pub fn halves(average: u64, peak: u64, width: u32, channels: u32, m: &Manager) -> (u16, u16) {
    let (width, channels) = (u64::from(width.max(1)), u64::from(channels.max(1)));
    let half = |kbps: u64, over: u64| {
        let share = (kbps.saturating_mul(u64::from(m.width))).div_ceil(over);
        let steps = share.saturating_mul(1000).div_ceil(u64::from(m.unit));
        // At most 14 bits.
        steps.min(MOST) as u16
    };
    (half(average, width * channels), half(peak, width))
}

/// A manager the Command DB lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unknown(pub &'static str);

/// The commands that vote `average` and `peak` (kB/s) along `path`: one a manager, the
/// largest of what its ports ask, in the order of the clock domains, the last of each marked.
///
/// # Errors
/// The first manager that `find` does not know.
pub fn commands(
    path: &[Ask],
    average: u64,
    peak: u64,
    find: &dyn Fn(&str) -> Option<Manager>,
) -> Result<Vec<Command>, Unknown> {
    // The manager and the two halves of its vote.
    let mut votes: Vec<(Manager, u16, u16)> = Vec::new();
    for ask in path {
        let (name, x, y) = match *ask {
            Ask::Port {
                manager,
                width,
                channels,
            } => {
                let m = find(manager).ok_or(Unknown(manager))?;
                let (x, y) = halves(average, peak, width, channels, &m);
                (manager, x, y)
            }
            Ask::Mask { manager, bits } => {
                let carries = average != 0 || peak != 0;
                (manager, 0, if carries { bits } else { 0 })
            }
        };
        let m = find(name).ok_or(Unknown(name))?;
        match votes.iter_mut().find(|v| v.0.addr == m.addr) {
            Some(v) => (v.1, v.2) = (v.1.max(x), v.2.max(y)),
            None => votes.push((m, x, y)),
        }
    }
    votes.sort_by_key(|v| v.0.domain);
    let n = votes.len();
    Ok((0..n)
        .map(|i| {
            let (m, x, y) = votes[i];
            let last = votes
                .get(i + 1)
                .is_none_or(|next| next.0.domain != m.domain);
            let mut data = u32::from(x) << 14 | u32::from(y);
            if x != 0 || y != 0 {
                data |= VALID;
            }
            if last {
                data |= COMMIT;
            }
            Command { addr: m.addr, data }
        })
        .collect())
}
