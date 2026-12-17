// SPDX-License-Identifier: BSD-2-Clause
//! The chip's programming, over [`Regs`].
//!
//! The configuration registers and the station address take writes only
//! while `EECMD` unlocks them ([`Chip::unlocked`]). From the 8168G on, the
//! receiver is gated (`MISC`) while the chip is set up or stopped, the
//! MACs are enabled after they are configured, and a stop drains the
//! queues instead of asking the chip to (`RL_FLAG_8168G_PLUS`).

use mii::Mii;

use crate::regs::{self as r, cmd, cplus, isr, rxcfg, txcfg};
use crate::ring;

/// Register and configuration space access.
pub trait Regs {
    fn read8(&self, off: usize) -> u8;
    fn read16(&self, off: usize) -> u16;
    fn read32(&self, off: usize) -> u32;
    fn write8(&self, off: usize, v: u8);
    fn write16(&self, off: usize, v: u16);
    fn write32(&self, off: usize, v: u32);
    fn cfg_read16(&self, off: u16) -> u16;
    fn cfg_write16(&self, off: u16, v: u16);
    fn delay_us(&self, us: u32);
}

/// `RL_TIMEOUT` and `RL_PHY_TIMEOUT`: how often a wait looks.
const TIMEOUT: u32 = 1000;
const PHY_TIMEOUT: u32 = 2000;

/// The PCI Express capability's registers: Device Control, Link
/// Capabilities, Link Control.
const DEVCTL: u16 = 0x08;
const LINKCAP: u16 = 0x0c;
const LINKCTL: u16 = 0x10;
const DEVCTL_MRRS: u16 = 0x7000;
const DEVCTL_MRRS_4096: u16 = 5 << 12;
const LINKCAP_ASPM: u16 = 0x0c00;
/// `PCIEM_LINK_CTL_ASPMC | PCIEM_LINK_CTL_ECPM`.
const LINKCTL_PM: u16 = 0x0003 | 0x0100;

/// The chip did not come out of reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetTimeout;

/// What did not drain when the chip was stopped; it is reset regardless.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Undrained {
    /// "stopping TXQ timed out!"
    pub queue: bool,
    /// "TX/RX FIFO drain timed out!"
    pub fifo: bool,
}

/// What `TXCFG` says the chip is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision(u32);

impl Revision {
    #[must_use]
    pub const fn of(txcfg: u32) -> Self {
        Self(txcfg)
    }

    /// The hardware revision (`rl_hwrev`).
    #[must_use]
    pub const fn hw(self) -> u32 {
        self.0 & txcfg::HWREV
    }

    /// As FreeBSD prints it.
    #[must_use]
    pub const fn chip(self) -> u32 {
        self.0 & 0x7c80_0000
    }

    #[must_use]
    pub const fn mac(self) -> u32 {
        self.0 & txcfg::MACREV
    }

    /// Whether this driver programs it.
    #[must_use]
    pub const fn supported(self) -> bool {
        self.hw() == r::HWREV_8168H
    }
}

/// The controller.
#[derive(Debug)]
pub struct Chip<R> {
    pub regs: R,
    /// The PCI Express capability's offset.
    expcap: u16,
}

impl<R: Regs> Chip<R> {
    pub const fn new(regs: R, expcap: u16) -> Self {
        Self { regs, expcap }
    }

    /// Runs `f` with the configuration registers unlocked.
    fn unlocked(&self, f: impl FnOnce(&R)) {
        self.regs.write8(r::EECMD, r::EEMODE_WRITECFG);
        f(&self.regs);
        self.regs.write8(r::EECMD, r::EEMODE_OFF);
    }

    #[must_use]
    pub fn revision(&self) -> Revision {
        Revision::of(self.regs.read32(r::TXCFG))
    }

    /// Whether the chip still answers on the bus.
    #[must_use]
    pub fn responding(&self) -> bool {
        self.regs.read32(r::TXCFG) != u32::MAX
    }

    /// Link power management off: it "is implicated in Tx stalls and
    /// watchdog timeouts". Whether it was on.
    pub fn disable_aspm(&self) -> bool {
        if self.regs.cfg_read16(self.expcap + LINKCAP) & LINKCAP_ASPM == 0 {
            return false;
        }
        let ctl = self.regs.cfg_read16(self.expcap + LINKCTL);
        if ctl & LINKCTL_PM == 0 {
            return false;
        }
        self.regs
            .cfg_write16(self.expcap + LINKCTL, ctl & !LINKCTL_PM);
        true
    }

    /// Tells the chip whether it signals by MSI: set for MSI, clear for
    /// MSI-X.
    pub fn set_msi(&self, on: bool) {
        self.unlocked(|g| {
            let v = g.read8(r::CFG2);
            let want = if on {
                v | r::CFG2_MSI
            } else {
                v & !r::CFG2_MSI
            };
            if want != v {
                g.write8(r::CFG2, want);
            }
        });
    }

    /// `re_reset`.
    ///
    /// # Errors
    ///
    /// [`ResetTimeout`] after 10 ms.
    pub fn reset(&self) -> Result<(), ResetTimeout> {
        self.regs.write8(r::COMMAND, cmd::RESET);
        for _ in 0..TIMEOUT {
            self.regs.delay_us(10);
            if self.regs.read8(r::COMMAND) & cmd::RESET == 0 {
                return Ok(());
            }
        }
        Err(ResetTimeout)
    }

    /// `re_attach`'s reset and what follows it: power management events
    /// on with no wake-up source armed, and the PHY taken out of the power
    /// down an earlier system's shutdown may have left it in. The station
    /// address, which the reset loads.
    ///
    /// # Errors
    ///
    /// [`ResetTimeout`].
    pub fn wake(&self) -> Result<[u8; 6], ResetTimeout> {
        self.reset()?;
        self.unlocked(|g| {
            g.write8(r::CFG1, g.read8(r::CFG1) | r::CFG1_PME);
            g.write8(r::CFG5, g.read8(r::CFG5) & r::CFG5_PME_STS);
        });
        let mut a = [0; 6];
        for (i, b) in a.iter_mut().enumerate() {
            *b = self.regs.read8(r::IDR0 + i);
        }
        let _ = self.write(0x1f, 0);
        let _ = self.write(0x0e, 0);
        Ok(a)
    }

    /// `re_init_locked`, from any state: stops and resets the chip, has
    /// `rings` fill the rings, then programs everything and starts both
    /// MACs with interrupts on. Frames of 1500 bytes' payload only.
    ///
    /// # Errors
    ///
    /// [`ResetTimeout`]; the chip is stopped.
    pub fn init(
        &self,
        lladdr: [u8; 6],
        rx_bus: u64,
        tx_bus: u64,
        filter: Filter,
        rings: impl FnOnce(),
    ) -> Result<Undrained, ResetTimeout> {
        let g = &self.regs;
        let undrained = self.stop()?;
        self.reset()?;
        rings();
        // `re_set_jumbo(sc, 0)`.
        self.unlocked(|g| {
            g.write8(r::CFG3, g.read8(r::CFG3) & !r::CFG3_JUMBO_EN0);
            g.write8(r::CFG4, g.read8(r::CFG4) & !r::CFG4_JUMBO_EN1);
        });
        let ctl = g.cfg_read16(self.expcap + DEVCTL);
        g.cfg_write16(
            self.expcap + DEVCTL,
            (ctl & !DEVCTL_MRRS) | DEVCTL_MRRS_4096,
        );
        // "We must configure the C+ register before all others."
        g.write16(
            r::CPLUS_CMD,
            cplus::PCI_MRW | cplus::RXCSUM | cplus::VLANSTRIP | cplus::MACSTAT_DIS | cplus::MAGIC,
        );
        let [a, b, c, d, e, f] = lladdr;
        self.unlocked(|g| {
            g.write32(r::IDR0, u32::from_le_bytes([a, b, c, d]));
            g.write32(r::IDR4, u32::from_le_bytes([e, f, 0, 0]));
        });
        let halves = |v: u64| ((v >> 32) as u32, (v & 0xffff_ffff) as u32);
        let (hi, lo) = halves(rx_bus);
        g.write32(r::RXLIST_HI, hi);
        g.write32(r::RXLIST_LO, lo);
        let (hi, lo) = halves(tx_bus);
        g.write32(r::TXLIST_HI, hi);
        g.write32(r::TXLIST_LO, lo);
        g.write32(r::MISC, g.read32(r::MISC) & !r::MISC_RXDV_GATED);
        g.write32(r::TXCFG, txcfg::CONFIG);
        g.write8(r::EARLY_TX_THRESH, 16);
        self.set_filter(filter);
        g.write16(r::INTRMOD, r::INTRMOD_VENDOR);
        // "RX/TX MACs should be enabled after RX/TX configuration."
        g.write8(r::COMMAND, cmd::TX_ENB | cmd::RX_ENB);
        g.write16(r::IMR, isr::ENABLED);
        g.write16(r::ISR, isr::ENABLED);
        g.write32(r::MISSEDPKT, 0);
        g.write32(r::TIMERINT, r::RX_MOD_US * r::TIMER_MHZ);
        g.write16(r::MAXRXPKTLEN, ring::SLOT_LEN);
        g.write8(r::CFG1, g.read8(r::CFG1) | r::CFG1_DRVLOAD);
        Ok(undrained)
    }

    /// `re_stop`: no more frames taken, the queues drained, both MACs off,
    /// interrupts off, and the chip reset, so it fetches no descriptor
    /// again.
    ///
    /// # Errors
    ///
    /// [`ResetTimeout`].
    pub fn stop(&self) -> Result<Undrained, ResetTimeout> {
        let g = &self.regs;
        g.write32(
            r::RXCFG,
            g.read32(r::RXCFG) & !(rxcfg::ALLPHYS | rxcfg::INDIV | rxcfg::MULTI | rxcfg::BROAD),
        );
        g.write32(r::MISC, g.read32(r::MISC) | r::MISC_RXDV_GATED);
        g.delay_us(2000);
        let wait = |n: u32, us: u32, done: &dyn Fn() -> bool| {
            for _ in 0..n {
                if done() {
                    return true;
                }
                g.delay_us(us);
            }
            false
        };
        let queue = wait(TIMEOUT, 100, &|| {
            g.read32(r::TXCFG) & txcfg::QUEUE_EMPTY != 0
        });
        g.write8(
            r::COMMAND,
            g.read8(r::COMMAND) & !(cmd::TX_ENB | cmd::RX_ENB),
        );
        let empty = r::MCU_TXFIFO_EMPTY | r::MCU_RXFIFO_EMPTY;
        let fifo = wait(TIMEOUT * 3, 20, &|| g.read8(r::MCU_CMD) & empty == empty);
        g.delay_us(1000);
        g.write16(r::IMR, 0);
        g.write16(r::ISR, 0xffff);
        self.reset()?;
        Ok(Undrained {
            queue: !queue,
            fifo: !fifo,
        })
    }

    /// `re_set_rxmode`.
    pub fn set_filter(&self, f: Filter) {
        let mut cfg = rxcfg::CONFIG | rxcfg::INDIV | rxcfg::BROAD | rxcfg::EARLYOFFV2;
        if f.promiscuous {
            cfg |= rxcfg::ALLPHYS;
        }
        if f.hash != [0; 2] {
            cfg |= rxcfg::MULTI;
        }
        // "Realtek decided to reverse the order of the multicast hash
        // registers in the PCI Express parts."
        self.regs.write32(r::MAR0, f.hash[1].swap_bytes());
        self.regs.write32(r::MAR4, f.hash[0].swap_bytes());
        self.regs.write32(r::RXCFG, cfg);
    }

    /// Rings the transmit doorbell.
    pub fn kick_tx(&self) {
        self.regs.write8(r::TXSTART, r::TXSTART_START);
    }

    /// The link's state register, for [`crate::phy::Phy::status`].
    #[must_use]
    pub fn media(&self) -> u8 {
        self.regs.read8(r::GMEDIASTAT)
    }
}

/// The internal PHY's registers (`re_gmii_readreg`, `re_gmii_writereg`).
/// A read is done when the chip sets the bit a write waits to see clear;
/// the chip needs 20 µs after either.
impl<R: Regs> Mii for Chip<R> {
    fn read(&self, reg: u8) -> Option<u16> {
        let g = &self.regs;
        g.write32(r::PHYAR, u32::from(reg) << r::PHYAR_REG_SHIFT);
        for _ in 0..PHY_TIMEOUT {
            let v = g.read32(r::PHYAR);
            if v & r::PHYAR_BUSY != 0 {
                g.delay_us(20);
                return u16::try_from(v & r::PHYAR_DATA).ok();
            }
            g.delay_us(25);
        }
        None
    }

    fn write(&self, reg: u8, v: u16) -> Option<()> {
        let g = &self.regs;
        g.write32(
            r::PHYAR,
            u32::from(reg) << r::PHYAR_REG_SHIFT | u32::from(v) | r::PHYAR_BUSY,
        );
        for _ in 0..PHY_TIMEOUT {
            if g.read32(r::PHYAR) & r::PHYAR_BUSY == 0 {
                g.delay_us(20);
                return Some(());
            }
            g.delay_us(25);
        }
        None
    }

    fn delay_us(&self, us: u32) {
        self.regs.delay_us(us);
    }
}

/// Which frames are taken besides the station's own and broadcasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub promiscuous: bool,
    /// The multicast hash, bit 0 of word 0 first.
    pub hash: [u32; 2],
}

impl Filter {
    /// For an interface that is promiscuous or takes every multicast, or
    /// else belongs to `groups` (`re_hash_maddr`: the top six bits of each
    /// address's big-endian CRC).
    #[must_use]
    pub fn of(promiscuous: bool, all: bool, groups: &[[u8; 6]]) -> Self {
        let mut hash = [0u32; 2];
        for g in groups {
            let bit = net::ether::crc32_be(g) >> 26;
            hash[(bit / 32) as usize] |= 1 << (bit % 32);
        }
        if promiscuous || all {
            hash = [u32::MAX; 2];
        }
        Self { promiscuous, hash }
    }
}

/// The receive interrupt's moderation (`re_intr_msi`, `rl_int_rx_act`).
/// Once frames are taken for a receive interrupt, the chip's one-shot
/// timer runs with receive interrupts off; its interrupt takes what came
/// meanwhile and turns them on again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moderation {
    active: bool,
}

/// What an interrupt asks of the receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RxWork {
    /// Frames are to be taken.
    pub take: bool,
    by_frames: bool,
}

impl Moderation {
    /// For an interrupt with `status` pending. While the timer runs,
    /// receive bits wait for it.
    #[must_use]
    pub const fn begin(&self, status: u16) -> RxWork {
        let by_frames = !self.active && status & isr::RX != 0;
        RxWork {
            take: by_frames || status & isr::TIMEOUT != 0,
            by_frames,
        }
    }

    /// Frames taken for `w`: whether to start the timer, and the
    /// interrupts to turn on.
    pub const fn end(&mut self, w: RxWork) -> (bool, u16) {
        if w.take {
            self.active = w.by_frames;
        }
        let mask = if self.active {
            isr::ENABLED & !isr::RX
        } else {
            isr::ENABLED
        };
        (w.by_frames, mask)
    }
}
