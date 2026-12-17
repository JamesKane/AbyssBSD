// SPDX-License-Identifier: BSD-2-Clause
//! What every Ethernet PHY shares (IEEE 802.3 clause 22, FreeBSD's
//! `miibus`): the standard registers, the PHY's identity, finding one on
//! the bus, and the pause both ends of a link agreed on. Each network
//! driver's own `phy` module holds what its PHY does differently, as
//! FreeBSD's `brgphy` and `rgephy` do. Shared by `bge` and `re`.
//!
//! Behavior reference: sys/dev/mii/mii.c, mii_physubr.c, mii.h.

#![no_std]
#![forbid(unsafe_code)]

/// The standard registers (`mii.h`).
pub mod reg {
    pub const BMCR: u8 = 0x00;
    pub const BMSR: u8 = 0x01;
    pub const PHYIDR1: u8 = 0x02;
    pub const PHYIDR2: u8 = 0x03;
    pub const ANAR: u8 = 0x04;
    pub const ANLPAR: u8 = 0x05;
    /// `MII_100T2CR`, gigabit's control.
    pub const GTCR: u8 = 0x09;
    /// `MII_100T2SR`, gigabit's status.
    pub const GTSR: u8 = 0x0a;
}

/// Basic mode control.
pub mod bmcr {
    pub const RESET: u16 = 0x8000;
    pub const AUTOEN: u16 = 0x1000;
    pub const PDOWN: u16 = 0x0800;
    pub const ISO: u16 = 0x0400;
    pub const STARTNEG: u16 = 0x0200;
}

/// Basic mode status.
pub mod bmsr {
    pub const LINK: u16 = 0x0004;
    pub const ACOMP: u16 = 0x0020;
    pub const EXTSTAT: u16 = 0x0100;
    /// `BMSR_MEDIAMASK`: the 10/100 abilities.
    pub const MEDIAMASK: u16 = 0xfe00;
}

/// Autonegotiation advertisement.
pub mod anar {
    pub const CSMA: u16 = 0x0001;
    pub const PAUSE_SYM: u16 = 0x0400;
    pub const PAUSE_ASYM: u16 = 0x0800;

    /// The advertisement of every 10/100 ability in `bmsr`
    /// (`BMSR_MEDIA_TO_ANAR | ANAR_CSMA`).
    #[must_use]
    pub const fn of(bmsr: u16) -> u16 {
        (bmsr & super::bmsr::MEDIAMASK) >> 6 | CSMA
    }
}

/// `GTCR`: advertise 1000 full and half duplex.
pub const GTCR_ADV: u16 = 0x0300;
/// `GTSR`: this end is the link's clock master.
pub const GTSR_MASTER: u16 = 0x4000;

/// Ticks (seconds) without a link before a gigabit PHY negotiates again
/// (`MII_ANEGTICKS_GIGE`).
pub const ANEGTICKS_GIGE: u32 = 17;

/// MII register access.
pub trait Mii {
    /// Reads a register; `None` if the access failed.
    fn read(&self, reg: u8) -> Option<u16>;
    /// Writes a register.
    fn write(&self, reg: u8, v: u16) -> Option<()>;
    /// Waits.
    fn delay_us(&self, us: u32);
}

/// The PHY's ID (`mii_oui`, `MII_MODEL`, `MII_REV`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhyId {
    pub oui: u32,
    pub model: u16,
    pub rev: u16,
}

impl PhyId {
    /// From `PHYIDR1` and `PHYIDR2` (`mii_oui`: the 22 OUI bits, each
    /// byte bit-reversed).
    #[must_use]
    pub fn of(id1: u16, id2: u16) -> Self {
        let h = u32::from(id1) << 6 | u32::from(id2) >> 10;
        let mut oui = 0u32;
        for i in 0..3 {
            let b = ((h >> (8 * i)) & 0xff) as u8;
            oui |= u32::from(b.reverse_bits()) << (8 * i);
        }
        Self {
            oui,
            model: (id2 & 0x03f0) >> 4,
            rev: id2 & 0xf,
        }
    }
}

/// A link's speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Ten,
    Hundred,
    Thousand,
}

/// What a PHY driver's status reports (`mii_media_status`, `mii_media_active`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Negotiating, or no link.
    Down,
    /// Up.
    Up {
        speed: Speed,
        full_duplex: bool,
        tx_pause: bool,
        rx_pause: bool,
        master: bool,
    },
}

/// What went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhyError {
    /// No PHY answers (`mii_attach`: BMSR 0, all ones, or no media).
    Absent,
    /// An access failed.
    Io,
}

/// Finds the PHY `m` reaches (`mii_attach`): its identity, and its
/// abilities (`BMSR`).
///
/// # Errors
///
/// [`PhyError::Absent`] if nothing answers, or it has no media.
pub fn probe(m: &impl Mii) -> Result<(PhyId, u16), PhyError> {
    let bmsr = m.read(reg::BMSR).ok_or(PhyError::Io)?;
    if bmsr == 0 || bmsr == 0xffff || bmsr & (bmsr::EXTSTAT | bmsr::MEDIAMASK) == 0 {
        return Err(PhyError::Absent);
    }
    let id1 = m.read(reg::PHYIDR1).ok_or(PhyError::Io)?;
    let id2 = m.read(reg::PHYIDR2).ok_or(PhyError::Io)?;
    Ok((PhyId::of(id1, id2), bmsr))
}

/// The pause both sides agreed on (`mii_phy_flowstatus`, 802.3 Annex
/// 28B): (we send pause frames, we obey them).
#[must_use]
pub fn flow(anar: u16, anlpar: u16) -> (bool, bool) {
    let (pc, asp) = (anar::PAUSE_SYM, anar::PAUSE_ASYM);
    if anar & pc != 0 && anlpar & pc != 0 {
        return (true, true);
    }
    if anar & pc == 0 && anar & asp != 0 && anlpar & pc != 0 && anlpar & asp != 0 {
        return (true, false);
    }
    if anar & pc != 0 && anar & asp != 0 && anlpar & pc == 0 && anlpar & asp != 0 {
        return (false, true);
    }
    (false, false)
}
