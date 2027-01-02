// SPDX-License-Identifier: BSD-2-Clause
//! A packet: FreeBSD's packet header (`struct pkthdr`) and its data.
//!
//! Behavior reference: sys/sys/mbuf.h (`struct pkthdr`, `CSUM_*`,
//! `M_HASHTYPE_*`), sys/kern/uipc_mbuf.c (`m_pullup`, `m_split`,
//! `m_copypacket`).

use core::num::NonZeroU16;

use crate::chain::Chain;
use crate::mbuf::{Cluster, Mbuf};
use crate::{MAX_HDR, MLEN, NoBufs};

/// Checksum and offload flags (`csum_flags`).
pub mod csum {
    /// Transmit requests.
    pub const IP: u32 = 0x0000_0001;
    pub const IP_UDP: u32 = 0x0000_0002;
    pub const IP_TCP: u32 = 0x0000_0004;
    pub const IP_TSO: u32 = 0x0000_0010;
    pub const IP6_UDP: u32 = 0x0000_0200;
    pub const IP6_TCP: u32 = 0x0000_0400;
    pub const IP6_TSO: u32 = 0x0000_1000;
    /// Receive results.
    pub const L3_CALC: u32 = 0x0100_0000;
    pub const L3_VALID: u32 = 0x0200_0000;
    pub const L4_CALC: u32 = 0x0400_0000;
    pub const L4_VALID: u32 = 0x0800_0000;
    pub const IP_CHECKED: u32 = L3_CALC;
    pub const IP_VALID: u32 = L3_VALID;
    pub const DATA_VALID: u32 = L4_VALID;
    pub const PSEUDO_HDR: u32 = L4_CALC;
}

/// Packet flags kept in the header (`M_BCAST` and the like).
pub mod flags {
    pub const EOR: u32 = 0x0000_0004;
    pub const BCAST: u32 = 0x0000_0010;
    pub const MCAST: u32 = 0x0000_0020;
    pub const PROMISC: u32 = 0x0000_0040;
    pub const VLANTAG: u32 = 0x0000_0080;
    pub const TSTMP: u32 = 0x0000_0400;
    /// IPv6: came back through a loopback path (`M_LOOP`, which
    /// `if_simloop` sets).
    pub const LOOP: u32 = 0x0000_1000;
    /// IPv6: had a Router Alert option for MLD (`M_RTALERT_MLD`).
    pub const RTALERT_MLD: u32 = 0x0000_2000;
    /// IPv6: put together from fragments (`M_FRAGMENTED`).
    pub const FRAGMENTED: u32 = 0x0000_4000;
    /// A packet filter has had its say, and sent it another way
    /// (`M_SKIP_FIREWALL`): not filtered again before it leaves.
    pub const SKIP_FIREWALL: u32 = 0x0000_8000;
}

/// Flow hash types (`M_HASHTYPE_*`).
pub mod hash {
    pub const NONE: u8 = 0;
    pub const RSS_IPV4: u8 = 0x80 | 1;
    pub const RSS_TCP_IPV4: u8 = 0x80 | 2;
    pub const RSS_IPV6: u8 = 0x80 | 3;
    pub const RSS_TCP_IPV6: u8 = 0x80 | 4;
    pub const RSS_UDP_IPV4: u8 = 0x80 | 7;
    pub const RSS_UDP_IPV6: u8 = 0x80 | 9;
    pub const OPAQUE: u8 = 0x3f;
    pub const OPAQUE_HASH: u8 = 0x80 | OPAQUE;
}

/// What travels with a packet besides its data (`struct pkthdr`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PktHdr {
    /// The receiving interface's index, 0 for none (`rcvif`).
    pub rcvif: u16,
    /// The flow it belongs to, and how that was derived.
    pub flowid: u32,
    pub hash_type: u8,
    /// `CSUM_*` requests on output, results on input.
    pub csum_flags: u32,
    /// The checksum a device computed, or where to put one.
    pub csum_data: u32,
    /// The TCP segment size for TSO (`tso_segsz`).
    pub tso_segsz: u16,
    /// The VLAN tag, with `flags::VLANTAG`.
    pub vlan_tag: u16,
    /// `flags::*`.
    pub flags: u32,
    pub fib: u16,
    /// The VNET it belongs to.
    pub vnet: u32,
    /// Header lengths (`l2hlen` .. `l4hlen`).
    pub l2hlen: u8,
    pub l3hlen: u8,
    pub l4hlen: u8,
    /// The receive timestamp in nanoseconds, with `flags::TSTMP`.
    pub rcv_tstmp: u64,
    /// TCP segments merged into this one by receive offload
    /// (`lro_nsegs`); 0 for none.
    pub lro_nsegs: u16,
    /// The packet filter's tag (`struct pf_mtag`), 0 for none.
    pub tag: u16,
    /// The 802.1Q priority it came with and is to be sent with, one higher,
    /// 0 for none (`MTAG_8021Q_PCP_IN`, `MTAG_8021Q_PCP_OUT`).
    pub pcp_in: u8,
    pub pcp_out: u8,
    /// How it was cut before a filter put it together, for IPv6 to cut it so
    /// again on its way out (`PACKET_TAG_PF_REASSEMBLED`).
    pub pieces: Option<Pieces>,
    /// How often a filter sent it another way than its routes, and whether
    /// that was with a copy (`routed` of `struct pf_mtag`, and
    /// `PF_MTAG_FLAG_DUPLICATED`).
    pub turns: u8,
    pub copied: bool,
    /// The tunnels it is inside of on this host.
    pub nest: Nest,
    /// Those of them that are `gif`s (`MTAG_GIF`), which have their own limit.
    pub gifs: Nest,
}

/// The tunnels that a packet went into on its way out, which end one that
/// goes round (`if_tunnel_check_nesting`'s tags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nest {
    /// How many.
    pub depth: u8,
    /// The index of the last one's interface.
    pub last: u16,
}

impl Nest {
    /// It, inside interface `index` too; `None` if it came from there, or
    /// went into `most` already.
    #[must_use]
    pub const fn within(self, index: u16, most: u8) -> Option<Self> {
        if self.depth >= most || self.depth > 0 && self.last == index {
            return None;
        }
        Some(Self {
            depth: self.depth + 1,
            last: index,
        })
    }
}

/// The fragments that an IPv6 packet was in (`struct pf_fragment_tag`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pieces {
    /// The most data that one of them had.
    pub most: NonZeroU16,
    /// How long the part of the packet is that each of them has.
    pub unfragmentable: u16,
    pub id: u32,
}

impl PktHdr {
    /// Forgets what is said of it on this host only
    /// (`m_tag_delete_nonpersistent`).
    pub fn untag(&mut self) {
        (self.tag, self.pcp_in, self.pcp_out) = (0, 0, 0);
        self.pieces = None;
        (self.turns, self.copied) = (0, false);
        self.nest = Nest::default();
        self.gifs = Nest::default();
    }
}

/// A header a packet can be read as: `LEN` bytes, parsed or rejected.
pub trait Header: Sized {
    const LEN: usize;
    /// `b` is exactly `LEN` bytes.
    fn parse(b: &[u8]) -> Option<Self>;
}

/// Why a typed pullup failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pullup {
    /// The packet is shorter than the header.
    Short,
    /// The header's bytes do not parse.
    Malformed,
    NoBufs,
}

/// A packet: its header and its data.
#[derive(Debug, Default)]
pub struct Packet {
    pub hdr: PktHdr,
    pub data: Chain,
}

impl Packet {
    /// An empty packet whose first mbuf reserves `MAX_HDR` bytes for the
    /// headers prepended on output (`m_gethdr` and `M_ALIGN`), with a
    /// cluster if `room` bytes of data after them need one.
    ///
    /// # Errors
    ///
    /// `NoBufs` at a zone's limit.
    pub fn for_output(room: usize) -> Result<Self, NoBufs> {
        let need = room + MAX_HDR as usize;
        let mut m = if need <= MLEN as usize {
            Mbuf::new()?
        } else {
            Mbuf::with_cluster(Cluster::fitting(need).unwrap_or(Cluster::Jumbo16))?
        };
        m.reserve(MAX_HDR as usize);
        Ok(Self {
            hdr: PktHdr::default(),
            data: Chain::from(m),
        })
    }

    /// Its length (`m_pkthdr.len`).
    #[must_use]
    #[inline]
    pub fn len(&self) -> usize {
        self.data.len()
    }

    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The first `n` bytes, contiguous (`m_pullup`).
    ///
    /// # Errors
    ///
    /// As [`Chain::pullup`].
    pub fn pullup(&mut self, n: usize) -> Result<&[u8], NoBufs> {
        self.data.pullup(n)
    }

    /// The header `H` at `off`, read from bytes made contiguous first.
    ///
    /// # Errors
    ///
    /// `Short` if the packet ends first, `Malformed` if it does not parse,
    /// `NoBufs` if it could not be made contiguous.
    pub fn header<H: Header>(&mut self, off: usize) -> Result<H, Pullup> {
        let end = off.checked_add(H::LEN).ok_or(Pullup::Short)?;
        if end > self.len() {
            return Err(Pullup::Short);
        }
        if end > MLEN as usize {
            let mut b = [0u8; MLEN as usize];
            let b = b.get_mut(..H::LEN).ok_or(Pullup::NoBufs)?;
            self.data.copy_out(off, b);
            return H::parse(b).ok_or(Pullup::Malformed);
        }
        let b = self.data.pullup(end).map_err(|_| Pullup::NoBufs)?;
        H::parse(&b[off..]).ok_or(Pullup::Malformed)
    }

    /// `n` bytes before its data, for a header (`M_PREPEND`).
    ///
    /// # Errors
    ///
    /// As [`Chain::prepend`].
    pub fn prepend(&mut self, n: usize) -> Result<&mut [u8], NoBufs> {
        self.data.prepend(n)
    }

    /// Splits it after `at` bytes; the rest gets a copy of the header
    /// (`m_split` of a packet).
    ///
    /// # Errors
    ///
    /// As [`Chain::split_off`].
    pub fn split_off(&mut self, at: usize) -> Result<Self, NoBufs> {
        Ok(Self {
            hdr: self.hdr,
            data: self.data.split_off(at)?,
        })
    }

    /// A copy by reference (`m_copypacket`).
    ///
    /// # Errors
    ///
    /// As [`Chain::copy`].
    pub fn copy(&self) -> Result<Self, NoBufs> {
        Ok(Self {
            hdr: self.hdr,
            data: self.data.copy(0, self.len())?,
        })
    }
}
