// SPDX-License-Identifier: BSD-2-Clause
//! The programming against a model of the 8168H, and the rings, the PHY
//! and the interrupt's moderation. The model's identity is the Dell
//! OptiPlex 3060's, as FreeBSD 15.2 saw it (tests/corpus/opt3060): chip
//! revision 0x54000000, MAC revision 0x00100000, PHY OUI 0x00e04c model 0
//! revision 0.
//!
//! What the model holds the driver to, all from `if_re.c`: the
//! configuration registers and the station address ignore writes while
//! locked; a PHY read is done when the busy bit is set and a write when it
//! is clear; the chip never gets a stop request; nothing is received or
//! sent before it is configured; and it must be drained to be reset
//! without harm.

extern crate std;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec;
use std::vec::Vec;

use crate::hw::{Chip, Filter, Moderation, Regs, ResetTimeout, Undrained};
use crate::phy::{self, Mii, Phy, Retry, Speed, Status};
use crate::regs::{self as r, cmd, isr};
use crate::ring::{self, Barriers, DESCS, RxInfo, RxRing, SLOT, TxRing, WORDS, Words};

const EXPCAP: u16 = 0x70;
const MAC: [u8; 6] = [0x00, 0x00, 0x5e, 0x00, 0x53, 0x2a];

struct Model {
    /// Little-endian bytes, as the chip's registers are read at any width.
    regs: RefCell<[u8; 256]>,
    cfg: RefCell<BTreeMap<u16, u16>>,
    phy: RefCell<BTreeMap<u8, u16>>,
    /// Register writes in order: (offset, value), ignored ones left out.
    log: RefCell<Vec<(usize, u32)>>,
    /// Writes the lock swallowed.
    refused: RefCell<Vec<usize>>,
    /// Reset never completes.
    stuck: bool,
    /// The queues never drain.
    clogged: bool,
    waited_us: Cell<u64>,
}

impl Model {
    fn dell() -> Self {
        let mut cfg = BTreeMap::new();
        // Link capabilities with L0s and L1; link control with both and the
        // clock request on; 512-byte read requests, 128-byte payloads.
        cfg.insert(EXPCAP + 0x08, 0x2810);
        cfg.insert(EXPCAP + 0x0c, 0x7c11);
        cfg.insert(EXPCAP + 0x10, 0x0143);
        let mut phy = BTreeMap::new();
        phy.insert(phy::reg::BMSR, 0x7949);
        phy.insert(phy::reg::PHYIDR1, 0x001c);
        phy.insert(phy::reg::PHYIDR2, 0xc800);
        // Left powered down by whatever ran before.
        phy.insert(phy::reg::BMCR, phy::bmcr::PDOWN);
        let m = Self {
            regs: RefCell::new([0; 256]),
            cfg: RefCell::new(cfg),
            phy: RefCell::new(phy),
            log: RefCell::new(Vec::new()),
            refused: RefCell::new(Vec::new()),
            stuck: false,
            clogged: false,
            waited_us: Cell::new(0),
        };
        m.put(r::TXCFG, 4, 0x5410_0000);
        m.put(
            r::IDR0,
            4,
            u32::from_le_bytes([MAC[0], MAC[1], MAC[2], MAC[3]]),
        );
        m.put(r::IDR4, 2, u32::from_le_bytes([MAC[4], MAC[5], 0, 0]));
        // Wake-up sources a shutdown armed.
        m.put(r::CFG5, 1, 0x73);
        m.put(r::CFG2, 1, u32::from(r::CFG2_MSI));
        m.put(r::CFG3, 1, 0x24);
        m.put(r::CFG4, 1, 0x02);
        m
    }

    fn put(&self, off: usize, n: usize, v: u32) {
        self.regs.borrow_mut()[off..off + n].copy_from_slice(&v.to_le_bytes()[..n]);
    }

    fn get(&self, off: usize, n: usize) -> u32 {
        let mut b = [0; 4];
        b[..n].copy_from_slice(&self.regs.borrow()[off..off + n]);
        u32::from_le_bytes(b)
    }

    fn read(&self, off: usize, n: usize) -> u32 {
        let v = self.get(off, n);
        match off {
            r::TXCFG if self.get(r::MISC, 4) & r::MISC_RXDV_GATED != 0 && !self.clogged => {
                v | r::txcfg::QUEUE_EMPTY
            }
            r::MCU_CMD
                if !self.clogged
                    && self.get(r::COMMAND, 1) & u32::from(cmd::TX_ENB | cmd::RX_ENB) == 0 =>
            {
                v | u32::from(r::MCU_TXFIFO_EMPTY | r::MCU_RXFIFO_EMPTY)
            }
            _ => v,
        }
    }

    fn write(&self, off: usize, n: usize, v: u32) {
        let locked = self.get(r::EECMD, 1) != u32::from(r::EEMODE_WRITECFG);
        if locked && matches!(off, 0..=7 | r::CFG1..=r::CFG5) {
            self.refused.borrow_mut().push(off);
            return;
        }
        self.log.borrow_mut().push((off, v));
        let running = u32::from(cmd::TX_ENB | cmd::RX_ENB);
        match off {
            r::COMMAND => {
                assert_eq!(v & u32::from(cmd::STOPREQ), 0, "wedges an 8168G or later");
                if v & u32::from(cmd::RESET) != 0 {
                    assert_eq!(
                        self.get(r::COMMAND, 1) & running,
                        0,
                        "reset while it still fetches descriptors"
                    );
                    if self.stuck {
                        self.put(off, n, v);
                    }
                    return;
                }
                if v & running != 0 {
                    assert_eq!(self.get(r::MISC, 4) & r::MISC_RXDV_GATED, 0);
                    assert_ne!(self.get(r::RXCFG, 4), 0);
                    assert_ne!(self.get(r::RXLIST_LO, 4), 0);
                    assert_ne!(self.get(r::TXLIST_LO, 4), 0);
                }
                self.put(off, n, v);
            }
            r::PHYAR => {
                let reg = u8::try_from(v >> r::PHYAR_REG_SHIFT & 0x1f).unwrap();
                let mut phy = self.phy.borrow_mut();
                if v & r::PHYAR_BUSY != 0 {
                    let mut d = u16::try_from(v & r::PHYAR_DATA).unwrap();
                    if reg == phy::reg::BMCR {
                        d &= !phy::bmcr::RESET;
                    }
                    phy.insert(reg, d);
                    self.put(off, n, v & !r::PHYAR_BUSY);
                } else {
                    let d = phy.get(&reg).copied().unwrap_or(0);
                    self.put(off, n, v | u32::from(d) | r::PHYAR_BUSY);
                }
            }
            r::ISR => {
                let was = self.get(off, n);
                self.put(off, n, was & !v);
            }
            // The revision is not written over.
            r::TXCFG => self.put(off, n, v | 0x5410_0000),
            _ => self.put(off, n, v),
        }
    }

    fn written(&self, off: usize) -> Vec<u32> {
        let log = self.log.borrow();
        log.iter().filter(|w| w.0 == off).map(|w| w.1).collect()
    }

    /// Where in the log `off` was last written `v`.
    fn at(&self, off: usize, v: u32) -> usize {
        let log = self.log.borrow();
        log.iter()
            .rposition(|w| *w == (off, v))
            .unwrap_or_else(|| panic!("{off:#x} never written {v:#x}"))
    }
}

impl Regs for &Model {
    fn read8(&self, off: usize) -> u8 {
        u8::try_from(self.read(off, 1)).unwrap()
    }
    fn read16(&self, off: usize) -> u16 {
        u16::try_from(self.read(off, 2)).unwrap()
    }
    fn read32(&self, off: usize) -> u32 {
        self.read(off, 4)
    }
    fn write8(&self, off: usize, v: u8) {
        self.write(off, 1, u32::from(v));
    }
    fn write16(&self, off: usize, v: u16) {
        self.write(off, 2, u32::from(v));
    }
    fn write32(&self, off: usize, v: u32) {
        self.write(off, 4, v);
    }
    fn cfg_read16(&self, off: u16) -> u16 {
        self.cfg.borrow().get(&off).copied().unwrap_or(0)
    }
    fn cfg_write16(&self, off: u16, v: u16) {
        self.cfg.borrow_mut().insert(off, v);
    }
    fn delay_us(&self, us: u32) {
        self.waited_us.set(self.waited_us.get() + u64::from(us));
    }
}

fn chip(m: &Model) -> Chip<&Model> {
    Chip::new(m, EXPCAP)
}

const RX_BUS: u64 = 0x1234_5000;
const TX_BUS: u64 = 0x1234_6000;

fn init(m: &Model) {
    chip(m)
        .init(MAC, RX_BUS, TX_BUS, Filter::default(), || {})
        .unwrap();
}

#[test]
fn the_dells_chip_is_known_and_its_neighbours_are_not() {
    let m = Model::dell();
    let rev = chip(&m).revision();
    // As its dmesg prints them.
    assert_eq!((rev.chip(), rev.mac()), (0x5400_0000, 0x0010_0000));
    assert!(rev.supported());
    // The 8168G, 8168EP, 8168GU, 8168FP, and a later MAC of the 8168H.
    for (txcfg, ok) in [
        (0x4c00_0000, false),
        (0x5000_0000, false),
        (0x5080_0000, false),
        (0x5480_0000, false),
        (0x5430_0f00, true),
    ] {
        assert_eq!(crate::hw::Revision::of(txcfg).supported(), ok, "{txcfg:#x}");
    }
}

#[test]
fn waking_gives_the_address_and_disarms_wake_up() {
    let m = Model::dell();
    assert_eq!(chip(&m).wake(), Ok(MAC));
    assert!(m.refused.borrow().is_empty());
    assert_eq!(m.get(r::CFG1, 1) & u32::from(r::CFG1_PME), 1);
    assert_eq!(m.get(r::CFG5, 1), u32::from(r::CFG5_PME_STS));
    assert_eq!(m.get(r::EECMD, 1), 0, "locked again");
    assert_eq!(m.phy.borrow()[&0x1f], 0);
    assert_eq!(m.phy.borrow()[&0x0e], 0);
}

#[test]
fn the_chip_is_told_how_it_interrupts() {
    let m = Model::dell();
    chip(&m).set_msi(false);
    assert_eq!(m.get(r::CFG2, 1), 0);
    chip(&m).set_msi(true);
    assert_eq!(m.get(r::CFG2, 1), u32::from(r::CFG2_MSI));
    assert!(m.refused.borrow().is_empty());
}

#[test]
fn link_power_management_goes_off_once() {
    let m = Model::dell();
    assert!(chip(&m).disable_aspm());
    assert_eq!(m.cfg.borrow()[&(EXPCAP + 0x10)], 0x0040);
    assert!(!chip(&m).disable_aspm());
    // Without the capability it is left alone.
    let m = Model::dell();
    m.cfg.borrow_mut().insert(EXPCAP + 0x0c, 0x7011);
    assert!(!chip(&m).disable_aspm());
    assert_eq!(m.cfg.borrow()[&(EXPCAP + 0x10)], 0x0143);
}

#[test]
fn init_programs_the_chip_in_order() {
    let m = Model::dell();
    let filled = Cell::new(false);
    let c = chip(&m);
    c.init(MAC, RX_BUS | 7 << 32, TX_BUS, Filter::default(), || {
        // Stopped and reset before the rings are touched.
        assert_eq!(m.get(r::COMMAND, 1), 0);
        assert!(!m.written(r::COMMAND).is_empty());
        filled.set(true);
    })
    .unwrap();
    assert!(filled.get());
    assert_eq!(m.get(r::RXLIST_HI, 4), 7);
    assert_eq!(m.get(r::RXLIST_LO, 4), 0x1234_5000);
    assert_eq!(m.get(r::TXLIST_LO, 4), 0x1234_6000);
    // Multi-read, checksums, tags stripped, statistics off, the magic bit.
    assert_eq!(m.get(r::CPLUS_CMD, 2), 0x00e9);
    assert_eq!(m.written(r::IDR0).len(), 1);
    assert_eq!(m.get(r::IDR0, 4), u32::from_le_bytes([0, 0, 0x5e, 0]));
    assert_eq!(m.get(r::IDR4, 4), u32::from_le_bytes([0x53, 0x2a, 0, 0]));
    assert_eq!(m.get(r::CFG3, 1), 0x20, "no jumbo frames");
    assert_eq!(m.get(r::CFG4, 1), 0);
    // 4096-byte read requests, the rest of device control kept.
    assert_eq!(m.cfg.borrow()[&(EXPCAP + 0x08)], 0x5810);
    assert_eq!(m.get(r::TXCFG, 4), 0x5710_0700);
    assert_eq!(m.get(r::RXCFG, 4), 0x0000_ff0a);
    assert_eq!(m.get(r::INTRMOD, 2), 0x5100);
    assert_eq!(m.get(r::MAXRXPKTLEN, 2), 2048);
    // 65 µs of a 125 MHz clock, within the timer's 13 bits.
    assert_eq!(m.get(r::TIMERINT, 4), 8125);
    assert_eq!(m.get(r::IMR, 2), 0xc07f);
    // "We must configure the C+ register before all others", and the MACs
    // go on after their configuration (the model asserts the gate).
    let on = m.at(r::COMMAND, u32::from(cmd::TX_ENB | cmd::RX_ENB));
    assert!(m.at(r::CPLUS_CMD, 0x00e9) < m.at(r::RXLIST_HI, 7));
    assert!(m.at(r::TXCFG, 0x0300_0700) < on);
    assert!(m.at(r::RXCFG, 0x0000_ff0a) < on);
    assert!(on < m.at(r::IMR, 0xc07f));
    // Only `re_init_locked`'s own write outside the lock was swallowed.
    assert_eq!(*m.refused.borrow(), [r::CFG1]);
}

#[test]
fn stop_gates_drains_and_resets() {
    let m = Model::dell();
    init(&m);
    m.put(r::ISR, 2, 0x0005);
    m.log.borrow_mut().clear();
    assert_eq!(chip(&m).stop(), Ok(Undrained::default()));
    assert_eq!(m.get(r::RXCFG, 4) & 0x0f, 0, "takes no frames");
    assert_eq!(m.get(r::IMR, 2), 0);
    assert_eq!(m.get(r::ISR, 2), 0);
    let gate = m.at(r::MISC, r::MISC_RXDV_GATED);
    let off = m.at(r::COMMAND, 0);
    let reset = m.at(r::COMMAND, u32::from(cmd::RESET));
    assert!(m.at(r::RXCFG, 0x0000_ff00) < gate && gate < off && off < reset);
}

#[test]
fn a_chip_that_does_not_drain_is_reset_anyway() {
    let mut m = Model::dell();
    init(&m);
    m.clogged = true;
    let before = m.waited_us.get();
    let want = Undrained {
        queue: true,
        fifo: true,
    };
    assert_eq!(chip(&m).stop(), Ok(want));
    // Bounded: 100 ms and 60 ms, and the fixed waits.
    assert!(m.waited_us.get() - before < 170_000);
    assert_eq!(m.written(r::COMMAND).last(), Some(&u32::from(cmd::RESET)));
}

#[test]
fn a_chip_stuck_in_reset_is_an_error() {
    let mut m = Model::dell();
    m.stuck = true;
    assert_eq!(chip(&m).wake(), Err(ResetTimeout));
    let filled = Cell::new(false);
    let got = chip(&m).init(MAC, RX_BUS, TX_BUS, Filter::default(), || filled.set(true));
    assert_eq!(got, Err(ResetTimeout));
    assert!(!filled.get());
    assert_eq!(m.get(r::IMR, 2), 0);
}

#[test]
fn the_filter_reverses_the_hash_for_pci_express() {
    let m = Model::dell();
    let c = chip(&m);
    c.set_filter(Filter::default());
    assert_eq!(m.get(r::RXCFG, 4) & 0x0f, 0x0a, "its own and broadcasts");
    // The chip is given the hash's two words, and the bytes in each,
    // backwards.
    let all_hosts = [0x01, 0x00, 0x5e, 0x00, 0x00, 0x01];
    let f = Filter::of(false, false, &[all_hosts]);
    let bit = net::ether::crc32_be(&all_hosts) >> 26;
    assert_eq!(f.hash[(bit / 32) as usize], 1 << (bit % 32));
    c.set_filter(f);
    assert_eq!(m.get(r::RXCFG, 4) & 0x0f, 0x0e);
    assert_eq!(m.get(r::MAR0, 4), f.hash[1].swap_bytes());
    assert_eq!(m.get(r::MAR4, 4), f.hash[0].swap_bytes());
    // Every multicast, and everything.
    c.set_filter(Filter::of(false, true, &[]));
    assert_eq!((m.get(r::RXCFG, 4) & 0x0f, m.get(r::MAR0, 4)), (0x0e, !0));
    c.set_filter(Filter::of(true, false, &[]));
    assert_eq!((m.get(r::RXCFG, 4) & 0x0f, m.get(r::MAR4, 4)), (0x0f, !0));
}

#[test]
fn the_phy_negotiates_and_says_when_it_has() {
    let m = Model::dell();
    let c = chip(&m);
    let p = Phy::attach(&c).unwrap();
    // `rgephy0: OUI 0x00e04c, model 0x0000, rev. 0`.
    assert_eq!(
        (p.id.oui, p.id.model, p.id.rev),
        (phy::OUI_REALTEK, phy::MODEL_RTL8251, 0)
    );
    p.autonegotiate(&c).unwrap();
    {
        let ph = m.phy.borrow();
        assert_eq!(ph[&phy::reg::ANAR], 0x01e1);
        assert_eq!(ph[&phy::reg::GTCR], 0x0300);
        // Powered up, on the MAC, negotiating.
        assert_eq!(ph[&phy::reg::BMCR], 0x1200);
    }
    // No link; a link still negotiating; then 1000 full duplex, the pause
    // the partner offers not taken since none was.
    assert_eq!(p.status(&c, 0), Ok(Status::Down));
    let gig = r::media::LINK | r::media::FDX | r::media::M1000;
    assert_eq!(p.status(&c, gig), Ok(Status::Down));
    m.phy.borrow_mut().insert(phy::reg::BMSR, 0x796d);
    m.phy.borrow_mut().insert(phy::reg::ANLPAR, 0xcde1);
    let up = |speed, full_duplex| Status::Up {
        speed,
        full_duplex,
        tx_pause: false,
        rx_pause: false,
        master: false,
    };
    assert_eq!(p.status(&c, gig), Ok(up(Speed::Thousand, true)));
    let hundred = r::media::LINK | r::media::M100;
    assert_eq!(p.status(&c, hundred), Ok(up(Speed::Hundred, false)));
}

#[test]
fn a_phy_that_is_not_there_is_refused() {
    let m = Model::dell();
    m.phy.borrow_mut().insert(phy::reg::BMSR, 0xffff);
    assert!(Phy::attach(&chip(&m)).is_err());
}

#[test]
fn a_dead_link_is_negotiated_again_after_17_seconds() {
    let mut t = Retry::default();
    for _ in 0..2 {
        for s in 1..=17 {
            assert!(!t.tick(false), "second {s}");
        }
        assert!(t.tick(false));
    }
    for _ in 0..10 {
        t.tick(false);
    }
    assert!(!t.tick(true));
    assert!((0..17).all(|_| !t.tick(false)), "from the start again");
}

#[test]
fn receive_interrupts_wait_for_the_timer() {
    let mut m = Moderation::default();
    let all = isr::ENABLED;
    // A frame: taken, the timer started, receive interrupts off.
    let w = m.begin(isr::RX_OK);
    assert!(w.take);
    assert_eq!(m.end(w), (true, all & !isr::RX));
    // A transmit interrupt meanwhile leaves them off and the frames be.
    let w = m.begin(isr::TX_OK | isr::RX_OK);
    assert!(!w.take);
    assert_eq!(m.end(w), (false, all & !isr::RX));
    // The timer: frames taken, interrupts on again, no new timer.
    let w = m.begin(isr::TIMEOUT | isr::RX_OK);
    assert!(w.take);
    assert_eq!(m.end(w), (false, all));
    // One frame and no more: the next is an interrupt again.
    assert!(m.begin(isr::RX_OK).take);
    // Nothing pending changes nothing.
    let w = m.begin(0);
    assert!(!w.take);
    assert_eq!(m.end(w), (false, all));
}

struct Mem(RefCell<Vec<u32>>);

impl Mem {
    fn new() -> Self {
        Self(RefCell::new(vec![0xdead_beef; DESCS * WORDS]))
    }
}

impl Words for Mem {
    fn get(&self, d: usize, w: usize) -> u32 {
        self.0.borrow()[d * WORDS + w]
    }
    fn set(&self, d: usize, w: usize, v: u32) {
        self.0.borrow_mut()[d * WORDS + w] = v;
    }
}

struct NoBarriers;

impl Barriers for NoBarriers {
    fn write(&self) {}
    fn read(&self) {}
}

const B: NoBarriers = NoBarriers;

fn slot(i: usize) -> u64 {
    0x2_0000_0000 + (i * SLOT) as u64
}

#[test]
fn receive_descriptors_are_posted_whole() {
    let m = Mem::new();
    let mut ring = RxRing::default();
    ring.fill(&m, &B, slot);
    assert_eq!(m.get(0, 0), 0x8000_0800);
    assert_eq!(m.get(1, 1), 0);
    assert_eq!((m.get(1, 2), m.get(1, 3)), (0x0800, 2));
    assert_eq!(m.get(DESCS - 1, 0), 0xc000_0800, "the end of the ring");
    assert_eq!(ring.take(&m, &B), None);
}

/// Raw words, as the chip writes them.
fn returned(stat: u32, ctl: u32) -> Option<(usize, RxInfo)> {
    let m = Mem::new();
    let mut ring = RxRing::default();
    ring.fill(&m, &B, slot);
    m.set(0, 1, ctl);
    m.set(0, 0, stat);
    let got = ring.take(&m, &B).expect("returned");
    assert_eq!(got.slot, 0);
    assert_eq!(ring.take(&m, &B), None, "the next is still the chip's");
    got.frame
}

#[test]
fn received_status_is_read_where_the_gigabit_chips_put_it() {
    const WHOLE: u32 = 0x3000_0000;
    // TCP over IPv4, both checksums right, 1514 bytes and the CRC.
    let (len, i) = returned(WHOLE | 0x0002_0000 | 1518, 0x4000_0000).unwrap();
    assert_eq!(len, 1514);
    assert!(i.ip_checked && i.ip_valid && i.l4_valid);
    assert_eq!(i.vlan, None);
    // UDP, TCP over IPv6 (no header to check), and neither.
    let of = |stat, ctl| returned(WHOLE | stat | 100, ctl).unwrap().1;
    assert!(of(0x0004_0000, 0x4000_0000).l4_valid);
    let v6 = of(0x0002_0000, 0x8000_0000);
    assert!(v6.l4_valid && !v6.ip_checked && !v6.ip_valid);
    assert!(!of(0, 0x4000_0000).l4_valid);
    // Bad: the IP header's, TCP's, UDP's.
    let bad_ip = of(0x0002_0000 | 0x0001_0000, 0x4000_0000);
    assert!(bad_ip.ip_checked && !bad_ip.ip_valid);
    assert!(!of(0x0002_0000 | 0x0000_4000, 0x4000_0000).l4_valid);
    assert!(!of(0x0004_0000 | 0x0000_8000, 0x4000_0000).l4_valid);
    // The error summary, at its raw place and not `if_rlreg.h`'s.
    assert_eq!(returned(WHOLE | 0x0020_0000 | 100, 0), None);
    assert!(returned(WHOLE | 0x0010_0000 | 100, 0).is_some());
    // Pieces of frames, and lengths no frame in a slot has.
    assert_eq!(returned(0x2000_0000 | 100, 0), None);
    assert_eq!(returned(0x1000_0000 | 100, 0), None);
    assert_eq!(returned(WHOLE | 4, 0), None);
    assert_eq!(returned(WHOLE | 0x3fff, 0), None);
    // Priority 3 on VLAN 5, big-endian in the word.
    assert_eq!(of(0, 0x0001_0000 | 0x0560).vlan, Some(0x6005));
}

#[test]
fn the_receive_ring_goes_around() {
    let m = Mem::new();
    let mut ring = RxRing::default();
    ring.fill(&m, &B, slot);
    for i in 0..DESCS * 2 {
        let d = i % DESCS;
        m.set(d, 0, 0x3000_0000 | 64);
        assert_eq!(ring.ready(&m), Some(d));
        assert_eq!(ring.take(&m, &B).unwrap().slot, d);
        RxRing::post(&m, &B, d, slot(d));
    }
    assert_eq!(m.get(DESCS - 1, 0), 0xc000_0800);
}

#[test]
fn transmit_descriptors_carry_the_frame_and_its_wishes() {
    use mbuf::csum;
    let m = Mem::new();
    let mut ring = TxRing::default();
    ring.init(&m);
    assert_eq!(m.get(0, 0), 0);
    assert_eq!(m.get(DESCS - 1, 0), 0x4000_0000);
    // TCP and UDP ask for the IP header's too: "Otherwise, TCP/UDP checksum
    // doesn't make effects."
    assert_eq!(ring::tx_ctl(0, None), 0);
    assert_eq!(ring::tx_ctl(csum::IP, None), 0x2000_0000);
    assert_eq!(ring::tx_ctl(csum::IP_TCP, None), 0x6000_0000);
    assert_eq!(ring::tx_ctl(csum::IP_UDP, None), 0xa000_0000);
    let ctl = ring::tx_ctl(0, Some(0x6005));
    assert_eq!(ctl, 0x0002_0560);
    let d = ring.next().unwrap();
    ring.push(&m, &B, d, (slot(d), 42), ctl);
    assert_eq!(m.get(0, 0), 0xb000_002a);
    assert_eq!((m.get(0, 1), m.get(0, 2), m.get(0, 3)), (0x0002_0560, 0, 2));
}

#[test]
fn sent_frames_are_taken_back_in_order() {
    let m = Mem::new();
    let mut ring = TxRing::default();
    ring.init(&m);
    let mut sent = 0;
    while let Some(d) = ring.next() {
        assert_eq!(d, sent);
        ring.push(&m, &B, d, (slot(d), 60), 0);
        sent += 1;
    }
    assert_eq!((sent, ring.in_flight()), (DESCS - 1, DESCS - 1));
    assert_eq!(ring.reap(&m), None);
    // The second done before the first waits for it.
    m.set(1, 0, m.get(1, 0) & !ring::OWN);
    assert_eq!(ring.reap(&m), None);
    m.set(0, 0, m.get(0, 0) & !ring::OWN | ring::TX_ERRSUM);
    assert_eq!(ring.reap(&m), Some(false));
    assert_eq!(ring.reap(&m), Some(true));
    assert_eq!(ring.reap(&m), None);
    // The last descriptor, then around, with the mark kept.
    let d = ring.next().unwrap();
    assert_eq!(d, DESCS - 1);
    ring.push(&m, &B, d, (slot(d), 60), 0);
    assert_eq!(m.get(d, 0), 0xf000_003c);
    assert_eq!(ring.next(), Some(0));
}

#[test]
fn a_phy_access_that_hangs_gives_up() {
    /// A chip whose PHY window never answers.
    struct Dead(Cell<u32>);
    impl Regs for Dead {
        fn read8(&self, _: usize) -> u8 {
            0
        }
        fn read16(&self, _: usize) -> u16 {
            0
        }
        fn read32(&self, _: usize) -> u32 {
            self.0.get()
        }
        fn write8(&self, _: usize, _: u8) {}
        fn write16(&self, _: usize, _: u16) {}
        fn write32(&self, _: usize, _: u32) {}
        fn cfg_read16(&self, _: u16) -> u16 {
            0
        }
        fn cfg_write16(&self, _: u16, _: u16) {}
        fn delay_us(&self, _: u32) {}
    }
    // A read waits for the bit to be set, a write for it to clear.
    let c = Chip::new(Dead(Cell::new(0)), EXPCAP);
    assert_eq!(Mii::read(&c, 1), None);
    assert_eq!(Mii::write(&c, 1, 0), Some(()));
    c.regs.0.set(!0);
    assert_eq!(Mii::read(&c, 1), Some(0xffff));
    assert_eq!(Mii::write(&c, 1, 0), None);
}
