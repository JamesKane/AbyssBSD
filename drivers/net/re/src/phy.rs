// SPDX-License-Identifier: BSD-2-Clause
//! The chip's internal PHY, as FreeBSD's `rgephy` drives it under `re`
//! (`MIIF_PHYPRIV0`): an "RTL8251", revision 0. The link, its speed and
//! duplex come from the chip's own `GMEDIASTAT`; only whether negotiation
//! is done, and the pause agreed on, from the PHY. This model needs none
//! of the DSP code, nor the power-down before negotiating, that older ones
//! do.
//!
//! Behavior reference: sys/dev/mii/rgephy.c, mii_physubr.c.

pub use mii::{Mii, PhyError, PhyId, Speed, Status, anar, bmcr, bmsr, reg};

use crate::regs::media;

/// `MII_OUI_REALTEK` and `MII_MODEL_REALTEK_RTL8251`.
pub const OUI_REALTEK: u32 = 0x0000_e04c;
pub const MODEL_RTL8251: u16 = 0;

/// The PHY: its ID and abilities.
#[derive(Clone, Copy, Debug)]
pub struct Phy {
    pub id: PhyId,
    /// `mii_capabilities`.
    bmsr: u16,
}

impl Phy {
    /// Probes the PHY (`rgephy_attach`); the negotiation resets it.
    ///
    /// # Errors
    ///
    /// No PHY answers.
    pub fn attach(m: &impl Mii) -> Result<Self, PhyError> {
        let (id, bmsr) = mii::probe(m)?;
        Ok(Self { id, bmsr })
    }

    /// `mii_phy_reset`, and powered up and connected to the MAC after it.
    fn reset(m: &impl Mii) -> Result<(), PhyError> {
        m.write(reg::BMCR, bmcr::RESET | bmcr::ISO)
            .ok_or(PhyError::Io)?;
        let mut v = 0;
        for _ in 0..100 {
            v = m.read(reg::BMCR).ok_or(PhyError::Io)?;
            if v & bmcr::RESET == 0 {
                break;
            }
            m.delay_us(1000);
        }
        v &= !(bmcr::PDOWN | bmcr::ISO);
        if m.read(reg::BMCR).ok_or(PhyError::Io)? != v {
            m.write(reg::BMCR, v).ok_or(PhyError::Io)?;
        }
        m.delay_us(1000);
        Ok(())
    }

    /// Negotiates the link anew (`rgephy_mii_phy_auto`): every ability
    /// advertised, pause not, as the default medium does not ask for it.
    ///
    /// # Errors
    ///
    /// An access failed.
    pub fn autonegotiate(&self, m: &impl Mii) -> Result<(), PhyError> {
        Self::reset(m)?;
        // `rgephy_loop`: until the old link is gone.
        for _ in 0..15000 {
            if m.read(reg::BMSR).ok_or(PhyError::Io)? & bmsr::LINK == 0 {
                break;
            }
            m.delay_us(10);
        }
        Self::reset(m)?;
        m.write(reg::ANAR, anar::of(self.bmsr))
            .ok_or(PhyError::Io)?;
        m.delay_us(1000);
        m.write(reg::GTCR, mii::GTCR_ADV).ok_or(PhyError::Io)?;
        m.delay_us(1000);
        m.write(reg::BMCR, bmcr::AUTOEN | bmcr::STARTNEG)
            .ok_or(PhyError::Io)?;
        m.delay_us(100);
        Ok(())
    }

    /// The link (`rgephy_status`), `gmediastat` being the chip's
    /// register.
    ///
    /// # Errors
    ///
    /// An access failed.
    pub fn status(&self, m: &impl Mii, gmediastat: u8) -> Result<Status, PhyError> {
        if gmediastat & media::LINK == 0 {
            return Ok(Status::Down);
        }
        let bmsr = m.read(reg::BMSR).ok_or(PhyError::Io)?;
        let bmcr = m.read(reg::BMCR).ok_or(PhyError::Io)?;
        if bmcr & bmcr::ISO != 0 || bmcr & bmcr::AUTOEN != 0 && bmsr & bmsr::ACOMP == 0 {
            return Ok(Status::Down);
        }
        let speed = if gmediastat & media::M1000 != 0 {
            Speed::Thousand
        } else if gmediastat & media::M100 != 0 {
            Speed::Hundred
        } else if gmediastat & media::M10 != 0 {
            Speed::Ten
        } else {
            return Ok(Status::Down);
        };
        let full_duplex = gmediastat & media::FDX != 0;
        let (tx_pause, rx_pause) = if full_duplex {
            mii::flow(
                m.read(reg::ANAR).ok_or(PhyError::Io)?,
                m.read(reg::ANLPAR).ok_or(PhyError::Io)?,
            )
        } else {
            (false, false)
        };
        let master = speed == Speed::Thousand
            && m.read(reg::GTSR).ok_or(PhyError::Io)? & mii::GTSR_MASTER != 0;
        Ok(Status::Up {
            speed,
            full_duplex,
            tx_pause,
            rx_pause,
            master,
        })
    }
}

/// When a PHY without a link negotiates again (`rgephy_service`'s
/// `MII_TICK`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retry {
    ticks: u32,
}

impl Retry {
    /// A second passed with the link there or not; whether to negotiate
    /// again now.
    pub const fn tick(&mut self, link: bool) -> bool {
        if link {
            self.ticks = 0;
            return false;
        }
        self.ticks += 1;
        if self.ticks <= mii::ANEGTICKS_GIGE {
            return false;
        }
        self.ticks = 0;
        true
    }
}
