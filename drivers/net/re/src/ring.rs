// SPDX-License-Identifier: BSD-2-Clause
//! The descriptor rings: 256 transmit and 256 receive descriptors of 16
//! bytes, handed between the driver and the chip by their `OWN` bit.
//!
//! - Receive: descriptor `i` always describes slot `i`, a fixed 2 KiB
//!   buffer; a returned frame is copied out and its descriptor posted
//!   again. A frame is always in one descriptor: "RTL8168C or later
//!   controllers do not support multi-fragment packet", so anything else
//!   is discarded.
//! - Transmit: a frame is copied into the slot of the one descriptor it
//!   takes. The chip pads short frames itself (`RL_FLAG_AUTOPAD`).
//!
//! Behavior reference: sys/dev/re/if_re.c (`re_newbuf`, `re_rxeof`,
//! `re_encap`, `re_txeof`); the descriptors are `struct rl_desc` in the
//! 8168C's version (`RL_FLAG_DESCV2`).

/// Descriptors in each ring (`RL_8169_TX_DESC_CNT`).
pub const DESCS: usize = 256;
/// Words in a descriptor: command and status, VLAN and checksum control,
/// the buffer's address.
pub const WORDS: usize = 4;
const CMDSTAT: usize = 0;
const VLANCTL: usize = 1;
const ADDR_LO: usize = 2;
const ADDR_HI: usize = 3;
/// A slot's size (`MCLBYTES`), as the chip is told it and as an index.
pub const SLOT_LEN: u16 = 2048;
pub const SLOT: usize = SLOT_LEN as usize;
/// The Ethernet CRC the chip leaves on received frames.
pub const CRC_LEN: usize = 4;

/// In `CMDSTAT`, either way.
pub const OWN: u32 = 0x8000_0000;
pub const EOR: u32 = 0x4000_0000;
pub const SOF: u32 = 0x2000_0000;
pub const EOF: u32 = 0x1000_0000;

/// Transmit: the frame was not sent right.
pub const TX_ERRSUM: u32 = 0x0080_0000;
/// Transmit, in `VLANCTL`: insert the tag in the low half; compute the
/// checksums ("Unconditionally enable IP checksum if TCP or UDP checksum
/// is required").
pub const TX_TAG: u32 = 0x0002_0000;
pub const TX_IPCSUM: u32 = 0x2000_0000;
pub const TX_TCPCSUM: u32 = 0x4000_0000;
pub const TX_UDPCSUM: u32 = 0x8000_0000;

/// Receive status, as the chip writes it. `if_rlreg.h` gives these for the
/// 8139C+, one bit lower: the gigabit chips' length is a bit longer, and
/// `re_rxeof` shifts the word before it looks at them.
pub mod rx {
    pub const LEN: u32 = 0x3fff;
    pub const ERRSUM: u32 = 0x0010_0000 << 1;
    pub const UDP: u32 = 0x0002_0000 << 1;
    pub const TCP: u32 = 0x0001_0000 << 1;
    pub const IPSUMBAD: u32 = 0x0000_8000 << 1;
    pub const UDPSUMBAD: u32 = 0x0000_4000 << 1;
    pub const TCPSUMBAD: u32 = 0x0000_2000 << 1;
    /// In `VLANCTL`: a tag was taken off, and is in the low half; the
    /// frame is IPv4.
    pub const TAG: u32 = 0x0001_0000;
    pub const IPV4: u32 = 0x4000_0000;
}

/// Where descriptors live: DMA memory, or a vector in tests. Word `w` of
/// descriptor `d`, in host order.
pub trait Words {
    fn get(&self, d: usize, w: usize) -> u32;
    fn set(&self, d: usize, w: usize, v: u32);
}

/// The ordering a hand-over needs.
pub trait Barriers {
    /// Earlier descriptor and buffer writes before later ones.
    fn write(&self);
    /// The `OWN` word's read before the rest.
    fn read(&self);
}

/// What the chip checked in a received frame, and the tag it took off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxInfo {
    pub ip_checked: bool,
    pub ip_valid: bool,
    /// A TCP or UDP checksum found right.
    pub l4_valid: bool,
    pub vlan: Option<u16>,
}

impl RxInfo {
    fn of(stat: u32, ctl: u32) -> Self {
        let ip = ctl & rx::IPV4 != 0;
        let tcp = stat & rx::TCP != 0 && stat & rx::TCPSUMBAD == 0;
        let udp = stat & rx::UDP != 0 && stat & rx::UDPSUMBAD == 0;
        Self {
            ip_checked: ip && stat & (rx::TCP | rx::UDP) != 0,
            ip_valid: ip && stat & rx::IPSUMBAD == 0,
            l4_valid: tcp || udp,
            vlan: (ctl & rx::TAG != 0).then_some(((ctl & 0xffff) as u16).swap_bytes()),
        }
    }
}

/// A descriptor the chip returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received {
    pub slot: usize,
    /// The frame's length in its slot without its CRC, and what the chip
    /// found; `None` for a bad one.
    pub frame: Option<(usize, RxInfo)>,
}

/// The receive ring's state: the next descriptor the chip returns.
#[derive(Debug, Default)]
pub struct RxRing {
    next: usize,
}

impl RxRing {
    /// Hands descriptor `d` (its slot at `bus`) to the chip.
    pub fn post(m: &impl Words, b: &impl Barriers, d: usize, bus: u64) {
        m.set(d, VLANCTL, 0);
        m.set(d, ADDR_LO, (bus & 0xffff_ffff) as u32);
        m.set(d, ADDR_HI, (bus >> 32) as u32);
        b.write();
        m.set(d, CMDSTAT, u32::from(SLOT_LEN) | end(d) | OWN);
    }

    /// Posts every descriptor, slot `i` at `bus(i)`, from the start.
    pub fn fill(&mut self, m: &impl Words, b: &impl Barriers, bus: impl Fn(usize) -> u64) {
        self.next = 0;
        for d in 0..DESCS {
            Self::post(m, b, d, bus(d));
        }
    }

    /// The head descriptor, if the chip has returned it.
    pub fn ready(&self, m: &impl Words) -> Option<usize> {
        (m.get(self.next, CMDSTAT) & OWN == 0).then_some(self.next)
    }

    /// The next descriptor the chip has returned; the caller copies its
    /// slot out, then posts it again.
    pub fn take(&mut self, m: &impl Words, b: &impl Barriers) -> Option<Received> {
        let slot = self.ready(m)?;
        let stat = m.get(slot, CMDSTAT);
        b.read();
        self.next = (slot + 1) % DESCS;
        let len = (stat & rx::LEN) as usize;
        let whole = stat & (SOF | EOF) == SOF | EOF;
        let good = whole && stat & rx::ERRSUM == 0 && len > CRC_LEN && len <= SLOT;
        Some(Received {
            slot,
            frame: good.then(|| (len - CRC_LEN, RxInfo::of(stat, m.get(slot, VLANCTL)))),
        })
    }
}

/// The end-of-ring mark for the last descriptor.
const fn end(d: usize) -> u32 {
    if d == DESCS - 1 { EOR } else { 0 }
}

/// The transmit ring's state: the oldest descriptor the chip has, and how
/// many it has.
#[derive(Debug, Default)]
pub struct TxRing {
    oldest: usize,
    used: usize,
}

impl TxRing {
    /// Clears every descriptor (`re_tx_list_init`).
    pub fn init(&mut self, m: &impl Words) {
        for d in 0..DESCS {
            for w in [VLANCTL, ADDR_LO, ADDR_HI] {
                m.set(d, w, 0);
            }
            m.set(d, CMDSTAT, end(d));
        }
        *self = Self::default();
    }

    /// The descriptor the next frame takes, if one is free. One stays
    /// unused, as `re_encap` keeps it.
    #[must_use]
    pub const fn next(&self) -> Option<usize> {
        if self.used < DESCS - 1 {
            Some((self.oldest + self.used) % DESCS)
        } else {
            None
        }
    }

    /// Frames on the chip.
    #[must_use]
    pub const fn in_flight(&self) -> usize {
        self.used
    }

    /// Hands the [`TxRing::next`] descriptor `d`'s frame, `len` bytes at
    /// `bus`, to the chip. The caller then rings the doorbell.
    pub fn push(
        &mut self,
        m: &impl Words,
        b: &impl Barriers,
        d: usize,
        (bus, len): (u64, u16),
        ctl: u32,
    ) {
        m.set(d, VLANCTL, ctl);
        m.set(d, ADDR_LO, (bus & 0xffff_ffff) as u32);
        m.set(d, ADDR_HI, (bus >> 32) as u32);
        b.write();
        m.set(d, CMDSTAT, u32::from(len) | end(d) | SOF | EOF | OWN);
        b.write();
        self.used += 1;
    }

    /// Takes back the oldest frame, if the chip is done with it: whether
    /// it went out right.
    pub fn reap(&mut self, m: &impl Words) -> Option<bool> {
        if self.used == 0 {
            return None;
        }
        let stat = m.get(self.oldest, CMDSTAT);
        if stat & OWN != 0 {
            return None;
        }
        self.oldest = (self.oldest + 1) % DESCS;
        self.used -= 1;
        Some(stat & TX_ERRSUM == 0)
    }
}

/// A frame's `VLANCTL` word, for the checksums `csum_flags` leave to the
/// chip and the tag it is to insert.
#[must_use]
pub const fn tx_ctl(csum_flags: u32, vlan: Option<u16>) -> u32 {
    use mbuf::csum;
    let mut v = 0;
    if csum_flags & (csum::IP | csum::IP_TCP | csum::IP_UDP) != 0 {
        v |= TX_IPCSUM;
    }
    if csum_flags & csum::IP_TCP != 0 {
        v |= TX_TCPCSUM;
    }
    if csum_flags & csum::IP_UDP != 0 {
        v |= TX_UDPCSUM;
    }
    if let Some(t) = vlan {
        v |= TX_TAG | t.swap_bytes() as u32;
    }
    v
}
