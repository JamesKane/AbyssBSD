// SPDX-License-Identifier: BSD-2-Clause
//! A port over its registers: clocks and resets, the PHY and its management
//! bus, the SerDes at each speed, the MAC, its queues, and the interrupt mask.
//!
//! [`Regs`] is a register window and a microsecond delay; [`Sfr`] the chip's
//! registers in the first port's window, which both ports change, and which go
//! with that port's driver.
//!
//! **A block whose clock is off or that is held in reset must not be touched:**
//! the access ends in an SError, which is fatal. [`Port::clocks_on`] comes
//! before everything else here.
//!
//! Behavior reference: the `tc956x` specification (01 to 03). At 1000 Mb/s and
//! below SGMII negotiates in band, as the earlier FreeBSD port of the board
//! runs it (docs/hardware/radxa-dragon-q8b/ethernet-tc956x.md §1).

use nicwatch::responding;

use crate::regs as r;
use crate::ring::{DESC_BYTES, LAST_DESC, axi};

/// A port's register window.
pub trait Regs {
    fn read32(&self, off: usize) -> u32;
    fn write32(&self, off: usize, v: u32);
    fn delay_us(&self, us: u32);
}

/// The chip-wide registers. `None` once the first port's driver is gone.
pub trait Sfr {
    fn read(&self, off: usize) -> Option<u32>;
    /// Changes the bits of `mask` to `v`'s, whole with respect to the other
    /// port, and done at the device before this returns.
    fn update(&self, off: usize, mask: u32, v: u32) -> Option<()>;
}

/// Why a hardware operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwError {
    /// The first port, which has the chip's registers, has no driver.
    NoChip,
    /// Registers read all ones: the device left the bus.
    NotResponding,
    /// The MAC's reset did not finish.
    Reset,
    /// The management bus stayed busy.
    Mdio,
    /// No QCA8081 answers.
    NoPhy,
    /// The SerDes, or the coding sublayer, did not come up.
    Serdes,
}

/// A link's speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    M10,
    M100,
    M1000,
    M2500,
}

impl Speed {
    /// The interface mode (`SP_SEL`).
    const fn mode(self) -> u32 {
        match self {
            Self::M2500 => 4,
            Self::M1000 => 5,
            Self::M100 => 6,
            Self::M10 => 7,
        }
    }

    /// The MAC's speed (`SS`).
    const fn mac(self) -> u32 {
        match self {
            Self::M2500 => 2,
            Self::M1000 => 3,
            Self::M100 => 4,
            Self::M10 => 7,
        }
    }

    const fn mii_ctrl(self) -> u16 {
        match self {
            Self::M2500 | Self::M1000 => r::MII_CTRL_1000FD,
            Self::M100 => r::MII_CTRL_100FD,
            Self::M10 => r::MII_CTRL_10FD,
        }
    }
}

/// What a port reports of its link: `None` is down. Only full duplex is
/// offered: the MAC has nothing else.
pub type LinkState = Option<Speed>;

/// The link a PHY status word says.
#[must_use]
pub fn link_of(status: u16) -> LinkState {
    if status & r::PHY_ST_RESOLVED_UP != r::PHY_ST_RESOLVED_UP {
        return None;
    }
    match status >> 7 & 7 {
        0 => Some(Speed::M10),
        1 => Some(Speed::M100),
        2 => Some(Speed::M1000),
        4 => Some(Speed::M2500),
        _ => None,
    }
}

/// The multicast filter's hash words for `groups`.
#[must_use]
pub fn multicast_hash(groups: &[[u8; 6]]) -> [u32; 2] {
    let mut h = [0u32; 2];
    for g in groups {
        let bit = !net::ether::crc32_be(g) >> 26;
        h[(bit / 32) as usize] |= 1 << (bit % 32);
    }
    h
}

/// What a port runs at until its PHY says.
pub const FIRST_SPEED: Speed = Speed::M2500;

/// Maps the host's memory where the MAC's DMA looks for it ([`r::AXI_HOST`]),
/// through the function's first window.
pub fn map_host(bar0: &impl Regs) {
    for entry in 0..4 {
        let at = r::TAMAP + entry * r::TAMAP_ENTRY;
        // Off while its other words change.
        for off in [0x00, 0x04, 0x08, 0x0c, 0x10] {
            bar0.write32(at + off, 0);
        }
    }
    bar0.write32(r::TAMAP + 4, (r::AXI_HOST >> 32) as u32);
    bar0.write32(r::TAMAP, r::TAMAP_ON_64G);
    let _ = bar0.read32(r::TAMAP);
}

/// A port.
#[derive(Debug)]
pub struct Port<R: Regs, S: Sfr> {
    regs: R,
    sfr: S,
    /// 0 or 1: the PCI function.
    port: usize,
}

impl<R: Regs, S: Sfr> Port<R, S> {
    /// Port `port` (its low bit counts).
    pub const fn new(regs: R, sfr: S, port: u8) -> Self {
        let port = (port & 1) as usize;
        Self { regs, sfr, port }
    }

    fn rd(&self, off: usize) -> u32 {
        self.regs.read32(r::XGMAC + self.port * r::XGMAC_PORT + off)
    }

    fn wr(&self, off: usize, v: u32) {
        self.regs
            .write32(r::XGMAC + self.port * r::XGMAC_PORT + off, v);
    }

    fn msigen(&self, off: usize, v: u32) {
        self.regs
            .write32(r::MSIGEN + self.port * r::MSIGEN_PORT + off, v);
    }

    fn chip(&self, off: usize, mask: u32, v: u32) -> Result<(), HwError> {
        self.sfr.update(off, mask, v).ok_or(HwError::NoChip)
    }

    /// Polls `done` every `step` microseconds, up to `tries` times.
    fn poll(&self, tries: u32, step: u32, mut done: impl FnMut() -> bool) -> bool {
        for _ in 0..tries {
            if done() {
                return true;
            }
            self.regs.delay_us(step);
        }
        done()
    }

    fn reset_reg(&self) -> usize {
        [r::NRSTCTRL0, r::NRSTCTRL1][self.port]
    }

    /// Clocks the port and its interrupt generator, and takes them out of
    /// reset (02 §7, step 1). Not the other way about at any time: the
    /// generator is both ports'.
    ///
    /// # Errors
    ///
    /// [`HwError::NoChip`]: nothing of the port may be touched.
    pub fn clocks_on(&self) -> Result<(), HwError> {
        let (clk, bits) = if self.port == 0 {
            (r::NCLKCTRL0, r::CLK_PORT)
        } else {
            (r::NCLKCTRL1, r::CLK_PORT | r::CLK_PORT1_REF)
        };
        self.chip(r::NCLKCTRL0, r::MSIGEN_BIT, r::MSIGEN_BIT)?;
        self.chip(clk, bits, bits)?;
        self.chip(r::NRSTCTRL0, r::MSIGEN_BIT, 0)?;
        self.chip(self.reset_reg(), r::RST_MAC | r::RST_PMA | r::RST_XPCS, 0)?;
        self.regs.delay_us(10);
        Ok(())
    }

    /// Whether the device answers.
    #[must_use]
    pub fn responding(&self) -> bool {
        responding(self.rd(r::VERSION))
    }

    /// The station address the firmware left in the MAC, which any reset of it
    /// clears.
    #[must_use]
    pub fn mac_address(&self) -> [u8; 6] {
        let (lo, hi) = (self.rd(r::ADDR0_LOW), self.rd(r::ADDR0_HIGH));
        let (l, h) = (lo.to_le_bytes(), hi.to_le_bytes());
        [l[0], l[1], l[2], l[3], h[0], h[1]]
    }

    fn set_mac_address(&self, a: [u8; 6]) {
        let hi = u32::from(u16::from_le_bytes([a[4], a[5]]));
        self.wr(r::ADDR0_HIGH, hi | r::ADDR_ENABLE);
        self.wr(r::ADDR0_LOW, u32::from_le_bytes([a[0], a[1], a[2], a[3]]));
    }

    /// Resets the MAC and its DMA, which has then stopped, and gives it its
    /// address back.
    ///
    /// # Errors
    ///
    /// [`HwError::Reset`] if it does not finish, and the DMA may still run.
    pub fn reset(&self, a: [u8; 6]) -> Result<(), HwError> {
        self.wr(r::DMA_MODE, r::DMA_SWR);
        let done = self.poll(1000, 100, || self.rd(r::DMA_MODE) & r::DMA_SWR == 0);
        if !done {
            return Err(if self.responding() {
                HwError::Reset
            } else {
                HwError::NotResponding
            });
        }
        self.set_mac_address(a);
        Ok(())
    }

    // The management bus (02 §3).

    fn mdio(&self, c45: bool, phy: u8, addr: u32, cmd: u32) -> Result<u16, HwError> {
        let idle = || self.rd(r::MDIO_DATA) & r::MDIO_BUSY == 0;
        if !self.poll(1000, 10, idle) {
            return Err(HwError::Mdio);
        }
        let bit = 1u32 << phy;
        let c22 = self.rd(r::MDIO_C22P);
        self.wr(r::MDIO_C22P, if c45 { c22 & !bit } else { c22 | bit });
        self.wr(r::MDIO_ADDR, addr | u32::from(phy) << 16);
        self.wr(r::MDIO_DATA, r::MDIO_BUSY | cmd);
        if !self.poll(1000, 10, idle) {
            return Err(HwError::Mdio);
        }
        Ok((self.rd(r::MDIO_DATA) & 0xffff) as u16)
    }

    fn phy_read(&self, reg: u8) -> Result<u16, HwError> {
        self.mdio(false, r::PHY, u32::from(reg), r::MDIO_READ)
    }

    fn phy_write(&self, reg: u8, v: u16) -> Result<(), HwError> {
        let cmd = r::MDIO_WRITE | r::MDIO_SKIP_ADDR | u32::from(v);
        self.mdio(false, r::PHY, u32::from(reg), cmd).map(drop)
    }

    /// Changes the bits of `mask` in a clause 45 register to `v`'s.
    fn mmd_update(&self, phy: u8, mmd: u8, reg: u16, mask: u16, v: u16) -> Result<(), HwError> {
        let addr = u32::from(mmd) << 21 | u32::from(reg);
        let old = self.mdio(true, phy, addr, r::MDIO_READ)?;
        let new = u32::from(old & !mask | v & mask);
        self.mdio(true, phy, addr, r::MDIO_WRITE | new).map(drop)
    }

    // The PHY (01 §4, 03 §5).

    /// Holds the PHY in reset, or lets it go. It wants 10 ms held, and 50 ms
    /// after that before anything speaks to it.
    ///
    /// # Errors
    ///
    /// [`HwError::NoChip`].
    pub fn phy_reset(&self, hold: bool) -> Result<(), HwError> {
        let pin = 1u32 << self.port;
        self.chip(r::GPIOO0, pin, if hold { 0 } else { pin })?;
        self.chip(r::GPIOE0, pin, 0)
    }

    /// Sets the reset PHY up for 2.5 Gb/s and starts negotiating.
    ///
    /// # Errors
    ///
    /// [`HwError::NoPhy`] if it is not a QCA8081.
    pub fn phy_init(&self) -> Result<(), HwError> {
        let id = (
            self.phy_read(mii::reg::PHYIDR1)?,
            self.phy_read(mii::reg::PHYIDR2)?,
        );
        if (id.0, id.1 & 0xfff0) != (r::PHY_ID1, r::PHY_ID2) {
            return Err(HwError::NoPhy);
        }
        for (mmd, reg, mask, v) in r::PHY_SETUP {
            self.mmd_update(r::PHY, mmd, reg, mask, v)?;
        }
        self.phy_write(r::PHY_DBG_ADDR, 0x3100)?;
        self.phy_write(r::PHY_DBG_DATA, 0x928e)?;
        self.phy_write(mii::reg::ANAR, r::PHY_ANAR)?;
        self.phy_write(mii::reg::GTCR, r::PHY_GTCR)?;
        let negotiate = mii::bmcr::AUTOEN | mii::bmcr::STARTNEG;
        self.phy_write(mii::reg::BMCR, negotiate)
    }

    /// Powers the PHY down: the other end sees the link go.
    pub fn phy_off(&self) {
        let _ = self.phy_write(mii::reg::BMCR, mii::bmcr::PDOWN);
    }

    /// The link as the PHY has it now, and whether it held since this was last
    /// asked (the standard status register remembers a loss).
    ///
    /// # Errors
    ///
    /// [`HwError::Mdio`].
    pub fn link(&self) -> Result<(LinkState, bool), HwError> {
        let held = self.phy_read(mii::reg::BMSR)? & mii::bmsr::LINK != 0;
        Ok((link_of(self.phy_read(r::PHY_STATUS)?), held))
    }

    // The SerDes and the coding sublayer (03 §2 to §4).

    fn xpcs(&self, csr: u32) -> usize {
        self.wr(r::XPCS + r::XPCS_PAGE, csr >> 8);
        r::XPCS + ((csr & 0xff) as usize) * 4
    }

    fn xpcs_read(&self, csr: u32) -> u16 {
        let at = self.xpcs(csr);
        (self.rd(at) & 0xffff) as u16
    }

    fn xpcs_update(&self, csr: u32, mask: u16, v: u16) {
        let new = self.xpcs_read(csr) & !mask | v & mask;
        let at = self.xpcs(csr);
        self.wr(at, u32::from(new));
    }

    /// Runs the SerDes at `speed`: its mode first, as it cannot lock in the
    /// one it has from reset, then its own reset and set-up.
    fn serdes(&self, speed: Speed) -> Result<(), HwError> {
        let ctl = r::NEMACCTL + 4 * self.port;
        self.chip(ctl, r::EMAC_MODE, r::EMAC_BASE | speed.mode())?;
        self.chip(self.reset_reg(), r::RST_PMA, r::RST_PMA)?;
        self.wr(r::PMA + r::PMA_CML, 0);
        for i in 0..r::PMA_SLICES {
            self.wr(r::PMA + r::PMA_REFCK_EN + i * r::PMA_REFCK_STEP, 0);
            self.wr(r::PMA + r::PMA_REFCK_TERM + i * r::PMA_REFCK_STEP, 0);
            let common = r::PMA_COMMON + i * r::PMA_COMMON_STEP;
            self.wr(r::PMA + common, r::PMA_CLK_REF_I);
        }
        // At the device before the reset goes, which is another window. The
        // MAC is read, not the block that is held in reset.
        let _ = self.rd(r::VERSION);
        self.chip(self.reset_reg(), r::RST_PMA, 0)?;
        let mut there = true;
        let up = self.poll(10_000, 100, || {
            let v = self.sfr.read(ctl);
            there = v.is_some();
            v.is_none_or(|v| v & r::EMAC_INIT_DONE != 0)
        });
        match (there, up) {
            (false, _) => Err(HwError::NoChip),
            (true, false) => Err(HwError::Serdes),
            (true, true) => Ok(()),
        }
    }

    fn coding(&self, speed: Speed) -> Result<(), HwError> {
        let fast = if speed == Speed::M2500 { r::EN_2_5G } else { 0 };
        if self.xpcs_read(r::PCS_STAT2) & r::PCS_STAT2_10GBR != 0 {
            self.xpcs_update(r::PCS_CTRL2, r::PCS_TYPE_SEL, 4);
        }
        let mask = r::PCS_USXG_EN | r::EN_2_5G | r::PCS_VR_RST;
        self.xpcs_update(r::PCS_DIG_CTRL1, mask, fast | r::PCS_VR_RST);
        let done = || self.xpcs_read(r::PCS_DIG_CTRL1) & r::PCS_VR_RST == 0;
        if !self.poll(500, 100, done) {
            return Err(HwError::Serdes);
        }
        let mask = r::EN_2_5G | r::MII_AUTO_SW;
        if speed == Speed::M2500 {
            self.xpcs_update(r::MII_AN_CTRL, r::MII_AN_MODE, 0);
            self.xpcs_update(r::MII_DIG_CTRL1, mask, r::EN_2_5G);
            self.xpcs_update(r::MII_CTRL, 0xffff, speed.mii_ctrl());
        } else {
            self.xpcs_update(r::MII_AN_CTRL, r::MII_AN_MODE, r::MII_AN_SGMII);
            self.xpcs_update(r::MII_DIG_CTRL1, mask, r::MII_AUTO_SW);
            self.xpcs_update(r::MII_CTRL, 0xffff, speed.mii_ctrl() | r::MII_CTRL_AN);
        }
        Ok(())
    }

    /// Runs what is between the MAC and the PHY at `speed`. Before the MAC's
    /// reset too, which needs its clocks to finish.
    ///
    /// # Errors
    ///
    /// [`HwError::Serdes`] if it does not come up.
    pub fn set_serdes(&self, speed: Speed) -> Result<(), HwError> {
        self.serdes(speed)?;
        self.coding(speed)
    }

    fn set_mac_speed(&self, speed: Speed) {
        let v = speed.mac() << r::TX_SS_SHIFT | r::TX_JD | r::TX_TE;
        self.wr(r::TX_CONFIG, v);
    }

    /// The link came up at `speed`: runs at it, starts the PHY's own buffers
    /// afresh (nothing passes otherwise), and pauses as both ends agreed.
    ///
    /// # Errors
    ///
    /// As [`Self::set_serdes`], and [`HwError::Mdio`].
    pub fn link_up(&self, speed: Speed) -> Result<(), HwError> {
        self.set_serdes(speed)?;
        self.set_mac_speed(speed);
        let (reg, run) = (r::PHY_SERDES_FIFO, r::PHY_SERDES_FIFO_RUN);
        self.mmd_update(r::PHY_SERDES, r::MMD_PMA, reg, run, 0)?;
        self.regs.delay_us(1000);
        self.mmd_update(r::PHY_SERDES, r::MMD_PMA, reg, run, run)?;
        let partner = self.phy_read(mii::reg::ANLPAR)?;
        let (send, obey) = mii::flow(r::PHY_ANAR, partner);
        self.wr(r::TX_FLOW, if send { r::TX_FLOW_ON } else { 0 });
        self.wr(r::RX_FLOW, if obey { r::RX_FLOW_ON } else { 0 });
        Ok(())
    }

    /// The link went down: the PHY's buffers start afresh.
    ///
    /// # Errors
    ///
    /// [`HwError::Mdio`].
    pub fn link_down(&self) -> Result<(), HwError> {
        self.mmd_update(r::PHY, r::MMD_PCS, r::PHY_PCS_FIFO, 3, 0)?;
        self.mmd_update(r::PHY, r::MMD_PCS, r::PHY_PCS_FIFO, 3, 3)
    }

    // The MAC (02 §7).

    /// Sets the reset MAC up with the rings at these bus addresses, and starts
    /// it at the speed the SerDes was first set to. No interrupt reaches the
    /// CPU before [`Self::unmask`].
    pub fn start(&self, tx_bus: u64, rx_bus: u64, rx_tail: usize) {
        self.wr(r::DMA_MODE, r::DMA_INTM);
        self.wr(r::DMA_SYSBUS, r::DMA_SYSBUS_ON);
        self.wr(r::VLAN_TAG, 0);
        self.wr(r::VLAN_INCL, 0);
        self.wr(r::TXQ0_MODE, r::TXQ0_ON);
        self.wr(r::RXQ0_MODE, r::RXQ0_ON);
        self.wr(r::RXQ0_FLOW, r::RXQ0_LEVELS);
        self.wr(r::RXQ_DMA_MAP0, 0);
        self.wr(r::RXQ_CTRL0, 2);
        self.wr(r::CH_CONTROL, r::CH_PBLX8);
        for (reg, bus) in [(r::CH_TX_RING, tx_bus), (r::CH_RX_RING, rx_bus)] {
            let (lo, hi) = axi(bus);
            self.wr(reg, hi);
            self.wr(reg + 4, lo);
        }
        let last = LAST_DESC;
        self.wr(r::CH_TX_LEN, last);
        self.wr(r::CH_RX_LEN, last | r::CH_RX_OWRQ);
        self.wr(r::CH_STATUS, 0xffff);
        self.wr(r::CH_INT_EN, r::CH_INT_ON);
        self.mask();
        for i in 0..8 {
            self.msigen(r::MSI_VECT_SET0 + 4 * i, 0);
        }
        self.msigen(r::MSI_MASK_SET, u32::MAX);
        self.msigen(r::MSI_OUT_EN, r::MSI_TX0_RX0);
        // The descriptors are in memory before the DMA looks.
        hal::dma::doorbell_barrier();
        self.wr(r::CH_TX_CONTROL, r::CH_TX_ON);
        self.wr(r::CH_RX_CONTROL, r::CH_RX_ON | r::CH_RX_BUF_2K);
        self.rx_tail(rx_bus, rx_tail);
        self.wr(r::RX_CONFIG, r::RX_ACS_CST_IPC | r::RX_RE);
        self.set_mac_speed(FIRST_SPEED);
    }

    /// Stops the MAC: nothing more is sent, received or written to memory
    /// once this returns `Ok`.
    ///
    /// # Errors
    ///
    /// As [`Self::reset`].
    pub fn stop(&self, a: [u8; 6]) -> Result<(), HwError> {
        self.mask();
        self.msigen(r::MSI_OUT_EN, 0);
        let clear = |off: usize, bit: u32| self.wr(off, self.rd(off) & !bit);
        clear(r::RX_CONFIG, r::RX_RE);
        clear(r::CH_TX_CONTROL, r::CH_START);
        clear(r::CH_RX_CONTROL, r::CH_START);
        clear(r::TX_CONFIG, r::TX_TE);
        self.reset(a)
    }

    /// Programs the receive filter.
    pub fn set_filter(&self, promisc: bool, allmulti: bool, groups: &[[u8; 6]]) {
        let h = multicast_hash(groups);
        self.wr(r::HASH_TAB, h[0]);
        self.wr(r::HASH_TAB + 4, h[1]);
        let mut f = r::PF_HMC;
        if promisc {
            f |= r::PF_PR;
        }
        if allmulti {
            f |= r::PF_PM;
        }
        self.wr(r::PACKET_FILTER, f);
    }

    /// Holds the port's interrupt back.
    pub fn mask(&self) {
        self.msigen(r::MSI_MASK_SET, 1);
    }

    /// Lets it through again. A cause that is still there, or came meanwhile,
    /// interrupts now.
    pub fn unmask(&self) {
        self.msigen(r::MSI_MASK_CLR, 1);
    }

    /// What the DMA has to say, cleared as it is read.
    pub fn ack(&self) -> u32 {
        let st = self.rd(r::CH_STATUS);
        if responding(st) {
            self.wr(r::CH_STATUS, st & 0xffff);
        }
        st
    }

    fn tail(&self, reg: usize, ring: u64, i: usize) {
        hal::dma::doorbell_barrier();
        self.wr(reg, axi(ring + (i * DESC_BYTES) as u64).0);
    }

    /// Gives the MAC the transmit descriptors before `i`.
    pub fn tx_tail(&self, ring: u64, i: usize) {
        self.tail(r::CH_TX_TAIL, ring, i);
    }

    /// Gives the MAC the receive descriptors before `i`.
    pub fn rx_tail(&self, ring: u64, i: usize) {
        self.tail(r::CH_RX_TAIL, ring, i);
    }
}
