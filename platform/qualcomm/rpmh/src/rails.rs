// SPDX-License-Identifier: BSD-2-Clause
//! The power rails votes are taken for, without hardware: what the Command DB says of each,
//! and what was last asked of it.
//!
//! A rail is only ever raised. The power manager keeps one vote a rail for this system, and
//! boot firmware's, which holds the display's rail up, cannot be read back: a lower vote would
//! replace it (docs/hardware/radxa-dragon-q8b/vpu.md §3).

use qcom_cmddb::{Kind, Levels, Table};

use crate::hw::Command;

/// A rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    /// The memories' rail.
    Mx,
    /// The multimedia blocks' rail: the display, the video codec and its clock controller.
    Mmcx,
}

impl Rail {
    pub const ALL: [Self; 2] = [Self::Mx, Self::Mmcx];

    /// Its name in the Command DB.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mx => "mx.lvl",
            Self::Mmcx => "mmcx.lvl",
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// Why a rail is not raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The Command DB does not list it as a rail.
    NoRail,
    /// It has no level that high.
    NoLevel,
}

/// A rail the Command DB lists.
#[derive(Clone, Copy, Debug)]
struct Known {
    addr: u32,
    levels: Levels,
    /// The index last sent.
    sent: Option<usize>,
}

/// The rails, and what was asked of each.
#[derive(Clone, Copy, Debug)]
pub struct Rails([Option<Known>; 2]);

impl Rails {
    /// The rails `table` lists. One listed with another accelerator's address is left out, so
    /// that a level is never written to something that is no rail.
    #[must_use]
    pub fn new(table: &Table<'_>) -> Self {
        Self(Rail::ALL.map(|r| {
            let found = table.find(r.name())?;
            (found.kind() == Kind::Arc).then(|| Known {
                addr: found.addr,
                levels: found.levels(),
                sent: None,
            })
        }))
    }

    /// The address and levels of `rail`, lowest first.
    #[must_use]
    pub fn known(&self, rail: Rail) -> Option<(u32, Levels)> {
        self.0[rail.index()].map(|k| (k.addr, k.levels))
    }

    /// The level last asked of `rail`.
    #[must_use]
    pub fn asked(&self, rail: Rail) -> Option<u16> {
        let k = self.0[rail.index()]?;
        k.levels.as_slice().get(k.sent?).copied()
    }

    /// What to send so that `rail` is at `level` or above: the command and the index it asks
    /// for, or nothing where what was sent before is enough.
    pub fn raise(&self, rail: Rail, level: u16) -> Result<Option<(Command, usize)>, Refused> {
        let k = self.0[rail.index()].ok_or(Refused::NoRail)?;
        let index = k.levels.at_least(level).ok_or(Refused::NoLevel)?;
        if k.sent.is_some_and(|s| s >= index) {
            return Ok(None);
        }
        let data = u32::try_from(index).map_err(|_| Refused::NoLevel)?;
        Ok(Some((Command { addr: k.addr, data }, index)))
    }

    /// Notes that `index` was sent for `rail` and answered.
    pub fn sent(&mut self, rail: Rail, index: usize) {
        if let Some(k) = &mut self.0[rail.index()] {
            k.sent = Some(index);
        }
    }
}
