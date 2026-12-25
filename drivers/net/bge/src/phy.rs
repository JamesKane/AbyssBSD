// SPDX-License-Identifier: BSD-2-Clause
//! The BCM57765's internal PHY, as FreeBSD's `miibus` and `brgphy` drive
//! it (`sys/dev/mii`): probe by ID, reset, autonegotiation, and the link's
//! speed and duplex from the auxiliary status register.
//!
//! For this PHY (OUI `BROADCOM3` 0x001be9, model 0x24) `brgphy_reset`
//! returns straight after the BMCR reset, so none of brgphy's bug fixups,
//! jumbo or WireSpeed settings apply (brgphy.c:976-981). A PHY reporting
//! another Broadcom model is driven the same way, without those settings
//! either; that is to be checked once the Mac Pro's PHY ID is captured
//! (docs/hardware/macpro.md MP0).

pub use mii::{Mii, PhyError, PhyId, Speed, Status, anar, bmcr, bmsr};

/// The registers used: the standard ones, and `brgphyreg.h`'s.
pub mod reg {
    pub use mii::reg::*;
    pub const AUXSTS: u8 = 0x19;
    pub const IMR: u8 = 0x1b;
}

/// The PHY's interrupt sources 7:0 unmasked (`brgphy_mii_phy_auto`).
const IMR_UNMASKED: u16 = 0xff00;
/// `BRGPHY_AUXSTS_LINK` and `_AN_RES`.
const AUXSTS_LINK: u16 = 0x0004;
const AUXSTS_AN_RES: u16 = 0x0700;

/// `MII_OUI_BROADCOM3` and `MII_MODEL_BROADCOM3_BCM57765`.
pub const OUI_BROADCOM3: u32 = 0x0000_1be9;
pub const MODEL_BCM57765: u16 = 0x24;

/// The PHY: its ID and abilities.
#[derive(Clone, Copy, Debug)]
pub struct Phy {
    pub id: PhyId,
    /// `mii_capabilities`: BMSR as read at attach.
    pub bmsr: u16,
}

impl Phy {
    /// Probes the PHY (`mii_attach`, mii.c:467-492) and resets it
    /// (`brgphy_attach`).
    pub fn attach(m: &impl Mii) -> Result<Self, PhyError> {
        let (id, bmsr) = mii::probe(m)?;
        let phy = Self { id, bmsr };
        phy.reset(m)?;
        Ok(phy)
    }

    /// `brgphy_reset`: BMCR reset, up to 100 ms for it to clear.
    pub fn reset(&self, m: &impl Mii) -> Result<(), PhyError> {
        m.write(reg::BMCR, bmcr::RESET).ok_or(PhyError::Io)?;
        for _ in 0..100 {
            m.delay_us(1000);
            if m.read(reg::BMCR).ok_or(PhyError::Io)? & bmcr::RESET == 0 {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Starts autonegotiation (`brgphy_mii_phy_auto`): the 10/100
    /// abilities, 1000 full and half duplex, pause only if asked (the
    /// default `auto` medium does not), and the PHY's interrupts unmasked.
    pub fn autonegotiate(&self, m: &impl Mii, pause: bool) -> Result<(), PhyError> {
        self.reset(m)?;
        let mut anar = anar::of(self.bmsr);
        if pause {
            anar |= anar::PAUSE_SYM | anar::PAUSE_ASYM;
        }
        m.write(reg::ANAR, anar).ok_or(PhyError::Io)?;
        m.write(reg::GTCR, mii::GTCR_ADV).ok_or(PhyError::Io)?;
        let _ = m.read(reg::GTCR);
        m.write(reg::BMCR, bmcr::AUTOEN | bmcr::STARTNEG)
            .ok_or(PhyError::Io)?;
        m.write(reg::IMR, IMR_UNMASKED).ok_or(PhyError::Io)?;
        Ok(())
    }

    /// The link (`brgphy_status`): down while negotiating; else speed and
    /// duplex from `AUXSTS`, read after `1000STS` (reading ANAR, ANLPAR or
    /// 1000STS after AUXSTS wedges some Broadcom PHYs).
    pub fn status(&self, m: &impl Mii) -> Result<Status, PhyError> {
        let _ = m.read(reg::BMSR).ok_or(PhyError::Io)?;
        let bmsr = m.read(reg::BMSR).ok_or(PhyError::Io)?;
        let bmcr = m.read(reg::BMCR).ok_or(PhyError::Io)?;
        if bmcr & bmcr::AUTOEN != 0 && bmsr & bmsr::ACOMP == 0 {
            return Ok(Status::Down);
        }
        let (tx_pause, rx_pause) = mii::flow(
            m.read(reg::ANAR).ok_or(PhyError::Io)?,
            m.read(reg::ANLPAR).ok_or(PhyError::Io)?,
        );
        let gtsr = m.read(reg::GTSR).ok_or(PhyError::Io)?;
        let aux = m.read(reg::AUXSTS).ok_or(PhyError::Io)?;
        if aux & AUXSTS_LINK == 0 {
            return Ok(Status::Down);
        }
        let (speed, full_duplex) = match aux & AUXSTS_AN_RES {
            0x700 => (Speed::Thousand, true),
            0x600 => (Speed::Thousand, false),
            0x500 => (Speed::Hundred, true),
            // 100BASE-T4 (0x400) as 100 half duplex, as `IFM_100_T4` is.
            0x400 | 0x300 => (Speed::Hundred, false),
            0x200 => (Speed::Ten, true),
            0x100 => (Speed::Ten, false),
            _ => return Ok(Status::Down),
        };
        Ok(Status::Up {
            speed,
            full_duplex,
            tx_pause: full_duplex && tx_pause,
            rx_pause: full_duplex && rx_pause,
            master: speed == Speed::Thousand && gtsr & mii::GTSR_MASTER != 0,
        })
    }
}
