// SPDX-License-Identifier: BSD-2-Clause
//! The driver's hardware layer against a model of the chip. The model fails
//! the test where the chip would kill the machine: an access to a block whose
//! clock is off or that is in reset, or to a port's shared registers while
//! another has not enabled them.

extern crate std;

use core::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::vec::Vec;

use crate::driver::station;
use crate::hw::{HwError, Port, Regs, Sfr, Speed, link_of, map_host, multicast_hash};
use crate::regs as r;
use crate::ring::{DESCS, Frame, LAST_DESC, RxCsum, RxRing, SLOT, TxRing, Words, axi, is_fragment};

const MAC: [u8; 6] = [0x88, 0x12, 0x4e, 0x00, 0x02, 0x00];

#[derive(Default)]
struct Chip {
    /// The chip-wide registers.
    sfr: BTreeMap<usize, u32>,
    /// Each port's window.
    bar: [BTreeMap<usize, u32>; 2],
    /// The coding sublayer's registers, by port and address.
    pcs: BTreeMap<(usize, u32), u16>,
    /// The PHY's, by address, device (`None`: clause 22) and register.
    phy: BTreeMap<(u8, Option<u8>, u16), u16>,
    /// The first port's driver is gone.
    gone: bool,
    /// The SerDes does not lock.
    no_lock: bool,
    /// Every write of a port's window, and `("sfr", ...)`.
    log: Vec<(&'static str, usize, u32)>,
}

impl Chip {
    fn sfr(&self, off: usize) -> u32 {
        self.sfr.get(&off).copied().unwrap_or(0)
    }

    /// Whether port `p`'s block behind reset bit `rst` answers.
    fn check(&self, p: usize, rst: u32, what: &str) {
        let clk = self.sfr([r::NCLKCTRL0, r::NCLKCTRL1][p]);
        assert_eq!(clk & r::CLK_PORT, r::CLK_PORT, "port {p} {what}: no clock");
        let held = self.sfr([r::NRSTCTRL0, r::NRSTCTRL1][p]);
        assert_eq!(held & rst, 0, "port {p} {what}: in reset");
    }

    fn mdio(&mut self, p: usize, cmd: u32) -> u32 {
        let addr = self.bar[p][&(r::XGMAC + p * r::XGMAC_PORT + r::MDIO_ADDR)];
        let c22p = self.bar[p][&(r::XGMAC + p * r::XGMAC_PORT + r::MDIO_C22P)];
        let phy = (addr >> 16 & 0x1f) as u8;
        assert_ne!(self.sfr(r::GPIOO0) & 1 << p, 0, "the PHY is in reset");
        let c22 = c22p & 1 << phy != 0;
        let key = if c22 {
            (phy, None, (addr & 0x1f) as u16)
        } else {
            (phy, Some((addr >> 21 & 0x1f) as u8), (addr & 0xffff) as u16)
        };
        if cmd & r::MDIO_READ == r::MDIO_READ {
            return u32::from(self.phy.get(&key).copied().unwrap_or(0));
        }
        assert_eq!(cmd & r::MDIO_READ, r::MDIO_WRITE);
        self.phy.insert(key, (cmd & 0xffff) as u16);
        0
    }
}

type P = Port<M, M>;

/// The coding sublayer's register within its page.
fn word(at: usize) -> u32 {
    u32::try_from((at - r::XPCS) / 4).unwrap()
}

/// The window of the port its number says.
#[derive(Clone)]
struct M(Rc<RefCell<Chip>>, usize);

impl Regs for M {
    fn read32(&self, off: usize) -> u32 {
        let (c, p) = (self.0.borrow(), self.1);
        let base = r::XGMAC + p * r::XGMAC_PORT;
        if off < base {
            return c.bar[p].get(&off).copied().unwrap_or(0);
        }
        c.check(p, r::RST_MAC, "MAC read");
        let at = off - base;
        if at >= r::PMA {
            c.check(p, r::RST_PMA, "PMA read");
        } else if at >= r::XPCS {
            c.check(p, r::RST_XPCS, "XPCS read");
            let page = c.bar[p].get(&(base + r::XPCS + r::XPCS_PAGE));
            let csr = page.copied().unwrap_or(0) << 8 | word(at);
            return u32::from(c.pcs.get(&(p, csr)).copied().unwrap_or(0));
        }
        c.bar[p].get(&off).copied().unwrap_or(0)
    }

    fn write32(&self, off: usize, v: u32) {
        let (mut c, p) = (self.0.borrow_mut(), self.1);
        c.log.push(("bar", off, v));
        let base = r::XGMAC + p * r::XGMAC_PORT;
        if off < base {
            c.bar[p].insert(off, v);
            return;
        }
        c.check(p, r::RST_MAC, "MAC write");
        let at = off - base;
        let mut v = v;
        if (r::XPCS..r::PMA).contains(&at) && at != r::XPCS + r::XPCS_PAGE {
            c.check(p, r::RST_XPCS, "XPCS write");
            let csr = c.bar[p][&(base + r::XPCS + r::XPCS_PAGE)] << 8 | word(at);
            let mut v = (v & 0xffff) as u16;
            if csr == r::PCS_DIG_CTRL1 {
                v &= !r::PCS_VR_RST;
            }
            c.pcs.insert((p, csr), v);
            return;
        }
        match at {
            r::MDIO_DATA => v = c.mdio(p, v),
            // The reset clears the MAC, its address with it.
            r::DMA_MODE if v & r::DMA_SWR != 0 => {
                assert_ne!(
                    c.sfr(r::NEMACCTL + 4 * p) & r::EMAC_INIT_DONE,
                    0,
                    "a reset without the SerDes' clock"
                );
                c.bar[p].retain(|k, _| !(base..base + r::XPCS).contains(k));
                v = 0;
            }
            _ => {}
        }
        c.bar[p].insert(off, v);
    }

    fn delay_us(&self, _: u32) {}
}

impl Sfr for M {
    fn read(&self, off: usize) -> Option<u32> {
        let c = self.0.borrow();
        (!c.gone).then(|| c.sfr(off))
    }

    fn update(&self, off: usize, mask: u32, v: u32) -> Option<()> {
        let mut c = self.0.borrow_mut();
        if c.gone {
            return None;
        }
        let old = c.sfr(off);
        let mut new = old & !mask | v & mask;
        c.log.push(("sfr", off, new));
        let p = usize::from(matches!(off, r::NRSTCTRL1) || off == r::NEMACCTL + 4);
        if off == [r::NRSTCTRL0, r::NRSTCTRL1][p] && old & !new & r::RST_PMA != 0 {
            // The SerDes starts, in a mode it knows, on the right clock.
            let ctl = r::NEMACCTL + 4 * p;
            let base = r::XGMAC + p * r::XGMAC_PORT + r::PMA;
            let ready = (0..r::PMA_SLICES).all(|i| {
                c.bar[p].get(&(base + r::PMA_COMMON + i * r::PMA_COMMON_STEP))
                    == Some(&r::PMA_CLK_REF_I)
            });
            let mode = c.sfr(ctl);
            if ready && (4..8).contains(&(mode & 0xf)) && !c.no_lock {
                c.sfr.insert(ctl, mode | r::EMAC_INIT_DONE);
            }
        }
        if off == [r::NRSTCTRL0, r::NRSTCTRL1][p] && new & r::RST_PMA != 0 {
            let ctl = r::NEMACCTL + 4 * p;
            let mode = c.sfr(ctl);
            c.sfr.insert(ctl, mode & !r::EMAC_INIT_DONE);
        }
        if off == r::NCLKCTRL0 {
            assert_ne!(new & 1 << 9, 0, "the PCIe clock went off");
        }
        if off == r::NEMACCTL + 4 * p {
            new = new & !r::EMAC_INIT_DONE | old & r::EMAC_INIT_DONE;
        }
        c.sfr.insert(off, new);
        Some(())
    }
}

/// The chip as the firmware leaves it: the first port's address set, the
/// second's clock off and in reset.
fn chip() -> (Rc<RefCell<Chip>>, P, P) {
    let mut c = Chip::default();
    c.sfr.insert(r::NCLKCTRL0, 0x8004_4280);
    c.sfr.insert(r::NRSTCTRL0, 0x0001_0013);
    c.sfr
        .insert(r::NRSTCTRL1, r::RST_MAC | r::RST_PMA | r::RST_XPCS);
    c.sfr.insert(r::NEMACCTL, 8);
    c.sfr.insert(r::NEMACCTL + 4, 8);
    c.sfr.insert(r::GPIOE0, u32::MAX);
    c.sfr.insert(r::GPIOO0, 3);
    c.bar[0].insert(r::XGMAC + r::ADDR0_LOW, 0x004e_1288);
    c.bar[0].insert(r::XGMAC + r::ADDR0_HIGH, 0x8000_0002);
    c.phy.insert((r::PHY, None, 2), 0x004d);
    c.phy.insert((r::PHY, None, 3), 0xd101);
    let c = Rc::new(RefCell::new(c));
    let m = |p| M(Rc::clone(&c), p);
    let (a, b) = (Port::new(m(0), m(0), 0), Port::new(m(1), m(0), 1));
    (c, a, b)
}

fn up(p: &Port<M, M>, mac: [u8; 6]) {
    p.clocks_on().unwrap();
    p.phy_reset(true).unwrap();
    p.set_serdes(Speed::M2500).unwrap();
    p.reset(mac).unwrap();
    p.phy_reset(false).unwrap();
    p.phy_init().unwrap();
    p.start(0x1_0000_1000, 0x1_0000_2000, DESCS - 1);
}

#[test]
fn both_ports_come_up_without_touching_a_block_that_is_off() {
    let (c, a, b) = chip();
    up(&a, MAC);
    let first = c.borrow().bar[0].clone();
    let sfr0 = c.borrow().sfr(r::NRSTCTRL0);
    up(&b, [2, 0, 0, 0, 0, 1]);
    // The second port left the first alone.
    assert_eq!(c.borrow().bar[0], first);
    assert_eq!(c.borrow().sfr(r::NRSTCTRL0), sfr0);
    let c = c.borrow();
    assert_eq!(c.sfr(r::NCLKCTRL0), 0x8004_4280);
    assert_eq!(c.sfr(r::NCLKCTRL1), 0x8000_c080);
    assert_eq!(c.sfr(r::NRSTCTRL1), 0);
    for p in 0..2 {
        let mode = c.sfr(r::NEMACCTL + 4 * p);
        assert_eq!(mode & !r::EMAC_INIT_DONE, 0x114, "port {p}");
        let at = |off| c.bar[p][&(r::XGMAC + p * r::XGMAC_PORT + off)];
        assert_eq!(at(r::TX_CONFIG), 0x4001_0001);
        assert_eq!(at(r::RX_CONFIG), 0x207);
        assert_eq!(at(r::DMA_MODE), 0x1000);
        assert_eq!(at(r::CH_TX_RING), 0x11);
        assert_eq!(at(r::CH_TX_RING + 4), 0x1000);
        assert_eq!(at(r::CH_RX_RING + 4), 0x2000);
        assert_eq!(at(r::CH_RX_TAIL), 0x2000 + (LAST_DESC) * 16);
        assert_eq!(at(r::CH_RX_LEN), 0x0300_0000 | (LAST_DESC));
        assert_eq!(at(r::CH_RX_CONTROL), 0x0020_1001);
    }
}

#[test]
fn the_firmwares_address_outlives_the_reset() {
    let (c, a, _) = chip();
    a.clocks_on().unwrap();
    assert_eq!(a.mac_address(), MAC);
    a.set_serdes(Speed::M2500).unwrap();
    a.reset(MAC).unwrap();
    assert_eq!(a.mac_address(), MAC);
    let high = c.borrow().bar[0][&(r::XGMAC + r::ADDR0_HIGH)];
    assert_ne!(high & r::ADDR_ENABLE, 0);
    assert_eq!(station(MAC, 0), MAC);
    // None left, or a multicast one: a local unicast one instead.
    for bad in [[0; 6], [0xff; 6]] {
        let a = station(bad, 1);
        assert_eq!(a[0] & 3, 2);
        assert_ne!(a, station(bad, 0));
    }
}

#[test]
fn the_second_port_needs_the_first_ones_registers() {
    let (c, _, b) = chip();
    c.borrow_mut().gone = true;
    assert_eq!(b.clocks_on(), Err(HwError::NoChip));
    c.borrow_mut().gone = false;
    up(&b, MAC);
    c.borrow_mut().gone = true;
    assert_eq!(b.link_up(Speed::M1000), Err(HwError::NoChip));
    // Stopping takes none of them.
    assert_eq!(b.stop(MAC), Ok(()));
}

#[test]
fn a_serdes_that_does_not_lock_and_another_phy_are_reported() {
    let (c, a, _) = chip();
    a.clocks_on().unwrap();
    c.borrow_mut().no_lock = true;
    assert_eq!(a.set_serdes(Speed::M2500), Err(HwError::Serdes));
    c.borrow_mut().phy.insert((r::PHY, None, 3), 0x1234);
    assert_eq!(a.phy_init(), Err(HwError::NoPhy));
}

#[test]
fn the_phy_is_set_up_and_negotiates_every_full_duplex_speed() {
    let (c, a, _) = chip();
    c.borrow_mut().phy.insert((r::PHY, Some(3), 0x8062), 0x80ff);
    up(&a, MAC);
    let c = c.borrow();
    let c22 = |reg| c.phy[&(r::PHY, None, reg)];
    assert_eq!((c22(4), c22(9), c22(0)), (0x0d41, 0x0200, 0x1200));
    assert_eq!((c22(0xb), c22(0xc)), (0x3100, 0x928e));
    let c45 = |mmd, reg| c.phy[&(r::PHY, Some(mmd), reg)];
    assert_eq!(c45(7, 0x20), 0xa1);
    assert_eq!(c45(1, 0xa101), 0x529);
    // Only the field changes.
    assert_eq!(c45(3, 0x8062), 0xa0ff);
}

#[test]
fn every_part_follows_the_links_speed() {
    let (c, a, _) = chip();
    up(&a, MAC);
    c.borrow_mut().phy.insert((r::PHY, None, 5), 0xc5e1);
    for (speed, mode, mac, ctrl, an, dig) in [
        (Speed::M1000, 0x115, 0x6001_0001, 0x1140, 4, 0x200),
        (Speed::M100, 0x116, 0x8001_0001, 0x3100, 4, 0x200),
        (Speed::M10, 0x117, 0xe001_0001, 0x1100, 4, 0x200),
        (Speed::M2500, 0x114, 0x4001_0001, 0x0140, 0, 4),
    ] {
        c.borrow_mut().log.clear();
        a.link_up(speed).unwrap();
        let c = c.borrow();
        let ctl = c.sfr(r::NEMACCTL);
        assert_eq!(ctl & !r::EMAC_INIT_DONE, mode, "{speed:?}");
        assert_eq!(c.bar[0][&(r::XGMAC + r::TX_CONFIG)], mac);
        assert_eq!(c.pcs[&(0, r::MII_CTRL)], ctrl);
        assert_eq!(c.pcs[&(0, r::MII_AN_CTRL)] & r::MII_AN_MODE, an);
        assert_eq!(c.pcs[&(0, r::MII_DIG_CTRL1)], dig);
        let fast = if speed == Speed::M2500 { r::EN_2_5G } else { 0 };
        assert_eq!(c.pcs[&(0, r::PCS_DIG_CTRL1)], fast);
        // The mode, then the SerDes' reset.
        let sfr: Vec<_> = c.log.iter().filter(|l| l.0 == "sfr").collect();
        assert_eq!(sfr[0].1, r::NEMACCTL);
        assert_ne!(sfr[1].2 & r::RST_PMA, 0);
        assert_eq!(sfr[2].2 & r::RST_PMA, 0);
        // The PHY's buffer was reset, and runs.
        let fifo = c.phy[&(r::PHY_SERDES, Some(1), 0x9072)];
        assert_eq!(fifo, r::PHY_SERDES_FIFO_RUN);
        // Both pause.
        assert_eq!(c.bar[0][&(r::XGMAC + r::TX_FLOW)], 0xffff_0002);
        assert_eq!(c.bar[0][&(r::XGMAC + r::RX_FLOW)], 1);
    }
}

#[test]
fn the_link_is_the_phys_and_a_loss_is_remembered() {
    // As captured on the board, at 1000 Mb/s.
    assert_eq!(link_of(0xad00), Some(Speed::M1000));
    assert_eq!(link_of(0xad00 & !0x0400), None);
    assert_eq!(link_of(0x2c00), Some(Speed::M10));
    assert_eq!(link_of(0x2c80), Some(Speed::M100));
    assert_eq!(link_of(0x2e00), Some(Speed::M2500));
    assert_eq!(link_of(0x2f80), None);
    let (c, a, _) = chip();
    up(&a, MAC);
    c.borrow_mut().phy.insert((r::PHY, None, 0x11), 0xad00);
    assert_eq!(a.link(), Ok((Some(Speed::M1000), false)));
    c.borrow_mut().phy.insert((r::PHY, None, 1), 0x796d);
    assert_eq!(a.link(), Ok((Some(Speed::M1000), true)));
}

#[test]
fn a_busy_management_bus_fails_and_does_not_hang() {
    let (c, a, _) = chip();
    up(&a, MAC);
    let data = r::XGMAC + r::MDIO_DATA;
    c.borrow_mut().bar[0].insert(data, r::MDIO_BUSY);
    assert_eq!(a.link(), Err(HwError::Mdio));
}

#[test]
fn stopping_ends_in_a_reset_and_holds_the_interrupt() {
    let (c, a, _) = chip();
    up(&a, MAC);
    a.unmask();
    c.borrow_mut().log.clear();
    a.stop(MAC).unwrap();
    let c = c.borrow();
    assert_eq!(c.log[0], ("bar", r::MSIGEN + r::MSI_MASK_SET, 1));
    assert_eq!(c.log[1], ("bar", r::MSIGEN + r::MSI_OUT_EN, 0));
    assert!(c.log.contains(&("bar", r::XGMAC + r::DMA_MODE, r::DMA_SWR)));
    assert!(!c.bar[0].contains_key(&(r::XGMAC + r::CH_RX_CONTROL)));
}

#[test]
fn the_hosts_memory_is_mapped_where_the_addresses_point() {
    let (c, _, _) = chip();
    c.borrow_mut().bar[0].insert(0x820, 0x47);
    map_host(&M(Rc::clone(&c), 0));
    let c = c.borrow();
    assert_eq!(c.bar[0][&0x800], 0x47);
    assert_eq!(c.bar[0][&0x804], 0x10);
    assert_eq!(c.bar[0][&0x820], 0);
    assert_eq!(axi(0x9_1234_5678), (0x1234_5678, 0x19));
}

#[test]
fn the_filter_hashes_as_the_chip_does() {
    let (c, a, _) = chip();
    up(&a, MAC);
    let groups = [[1, 0, 0x5e, 0, 0, 1], [0x33, 0x33, 0, 0, 0, 1]];
    // The chip's rule, by its own words: the complement of the
    // little-endian CRC, its bits reversed, the top six.
    let mut want = [0u32; 2];
    for g in groups {
        let mut crc = u32::MAX;
        for b in g {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = crc >> 1 ^ if crc & 1 != 0 { 0xedb8_8320 } else { 0 };
            }
        }
        let bin = (!crc).reverse_bits() >> 26;
        want[(bin / 32) as usize] |= 1 << (bin % 32);
    }
    assert_eq!(multicast_hash(&groups), want);
    a.set_filter(false, false, &groups);
    let at = |off| c.borrow().bar[0][&(r::XGMAC + off)];
    assert_eq!([at(r::HASH_TAB), at(r::HASH_TAB + 4)], want);
    assert_eq!(at(r::PACKET_FILTER), 4);
    a.set_filter(true, true, &[]);
    assert_eq!(at(r::PACKET_FILTER), 0x15);
}

struct Mem(RefCell<Vec<u32>>);

impl Mem {
    fn new() -> Self {
        Self(RefCell::new(std::vec![0xdead_beef; DESCS * 4]))
    }
}

impl Words for Mem {
    fn get(&self, d: usize, w: usize) -> u32 {
        self.0.borrow()[d * 4 + w]
    }
    fn set(&self, d: usize, w: usize, v: u32) {
        self.0.borrow_mut()[d * 4 + w] = v;
    }
}

fn bus_of(slot: usize) -> u64 {
    0x2_4000_0000 + (slot * SLOT) as u64
}

/// The controller fills descriptor `d`, overwriting all of it.
fn fill(m: &Mem, d: usize, w3: u32) {
    assert_ne!(m.get(d, 3) & r::DES_OWN, 0, "descriptor {d} is not posted");
    assert_eq!((m.get(d, 0), m.get(d, 1)), axi(bus_of(d)));
    for w in 0..3 {
        m.set(d, w, 0x5555_5555);
    }
    m.set(d, 3, w3);
}

const WHOLE: u32 = r::DES_FIRST | r::DES_LAST;

#[test]
fn the_receive_ring_goes_round_and_posts_whole_descriptors() {
    let (m, mut ring) = (Mem::new(), RxRing::default());
    let mut tail = ring.fill(&m, bus_of);
    assert_eq!(tail, DESCS - 1);
    assert_eq!(m.get(tail, 3), 0);
    let mut at = 0;
    for round in 0..3 * DESCS {
        let n = round % 7 + 1;
        for i in 0..n {
            assert_ne!((at + i) % DESCS, tail);
            fill(&m, (at + i) % DESCS, WHOLE | 100);
        }
        for i in 0..n {
            let (d, f) = ring.take(&m).unwrap();
            assert_eq!(d, (at + i) % DESCS);
            assert!(matches!(f, Frame::Good { len: 100, .. }));
            tail = ring.refill(&m, bus_of);
        }
        at = (at + n) % DESCS;
        assert_eq!(ring.take(&m), None);
    }
}

#[test]
fn a_ring_the_controller_used_up_is_taken_to_its_tail() {
    let (m, mut ring) = (Mem::new(), RxRing::default());
    ring.fill(&m, bus_of);
    for d in 0..DESCS - 1 {
        fill(&m, d, WHOLE | 60);
    }
    let mut n = 0;
    while ring.take(&m).is_some() {
        n += 1;
    }
    assert_eq!(n, DESCS - 1);
}

#[test]
fn a_frames_word_says_what_was_checked() {
    let sums = |w: u32| match Frame::of(WHOLE | 100 | w) {
        Frame::Good { csum, .. } => Some((csum.ip, csum.l4)),
        _ => None,
    };
    let l34 = |v: u32| v << r::RDES_L34_SHIFT;
    assert_eq!(sums(0), Some((false, false)));
    assert_eq!(sums(l34(1)), Some((true, true)));
    assert_eq!(sums(l34(2)), Some((true, true)));
    assert_eq!(sums(l34(6)), Some((false, true)));
    // A wrong checksum is the stack's to find; another error drops it.
    let bad_sum = r::RDES_ERROR | 5 << r::RDES_TYPE_SHIFT;
    assert_eq!(sums(l34(1) | bad_sum), Some((false, false)));
    assert_eq!(sums(l34(1) | r::RDES_ERROR), None);
    assert_eq!(Frame::of(r::DES_CTXT | WHOLE), Frame::Nothing);
    assert_eq!(Frame::of(r::DES_FIRST | 2048), Frame::Nothing);
    assert_eq!(Frame::of(r::DES_LAST | 100), Frame::Bad);
    assert_eq!(Frame::of(WHOLE | 2049), Frame::Bad);
    assert_eq!(Frame::of(WHOLE), Frame::Bad);
    let _ = RxCsum::default();
}

#[test]
fn a_fragment_is_known_with_a_vlan_tag_too() {
    let mut f = [0u8; 60];
    f[12] = 8;
    assert!(!is_fragment(&f));
    // Do not fragment.
    f[20] = 0x40;
    assert!(!is_fragment(&f));
    f[20] = 0x20;
    assert!(is_fragment(&f));
    let mut v = [0u8; 60];
    v[12] = 0x81;
    v[16] = 8;
    assert!(!is_fragment(&v));
    v[25] = 1;
    assert!(is_fragment(&v));
    assert!(!is_fragment(&f[..13]));
}

#[test]
fn the_transmit_ring_fills_wraps_and_empties() {
    let (m, mut ring) = (Mem::new(), TxRing::default());
    ring.init(&m);
    let mut interrupts = 0;
    for round in 0..4 {
        let mut n = 0;
        while let Some(d) = ring.next() {
            let tail = ring.push(&m, bus_of(d), 60 + n);
            assert_eq!(tail, (d + 1) % DESCS);
            assert_eq!((m.get(d, 0), m.get(d, 1)), axi(bus_of(d)));
            assert_eq!(m.get(d, 2) & !r::TDES2_IOC, 60 + n);
            assert_eq!(m.get(d, 3), r::DES_OWN | WHOLE | (60 + n));
            interrupts += u32::from(m.get(d, 2) & r::TDES2_IOC != 0);
            n += 1;
        }
        assert_eq!(n as usize, DESCS - 1);
        assert_eq!(ring.reap(&m), 0);
        // The controller sends half, then the rest.
        let first = (DESCS - round) % DESCS;
        for i in 0..DESCS / 2 {
            m.set((first + i) % DESCS, 3, WHOLE);
        }
        assert_eq!(ring.reap(&m), DESCS / 2);
        for i in DESCS / 2..DESCS - 1 {
            m.set((first + i) % DESCS, 3, WHOLE);
        }
        assert_eq!(ring.reap(&m), DESCS / 2 - 1);
        assert_eq!(ring.in_flight(), 0);
    }
    assert!(interrupts >= 4 * 7);
}
