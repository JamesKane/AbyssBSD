// SPDX-License-Identifier: BSD-2-Clause
//! Puts other addresses and ports in a packet, and in the packet that an ICMP
//! error is about, with their checksums changed by as much: one that was
//! wrong stays wrong.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_translate_compat`,
//! `pf_change_ap`, `pf_change_icmp`, `pf_cksum_fixup`,
//! `pf_test_state_icmp`).

use mbuf::{NoBufs, Packet, csum};

use crate::packet::{Described, Ends, Head, Inner, proto};
use crate::rule::INET;

/// By how much a sum over 16-bit words changes (RFC 1624).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shift(u16);

fn add(a: u16, b: u16) -> u16 {
    let (n, over) = a.overflowing_add(b);
    n + u16::from(over)
}

impl Shift {
    /// `old` becomes `new`, of the same even length.
    pub(crate) fn change(&mut self, old: &[u8], new: &[u8]) {
        for (a, b) in old.as_chunks::<2>().0.iter().zip(new.as_chunks::<2>().0) {
            self.0 = add(self.0, !u16::from_be_bytes(*a));
            self.0 = add(self.0, u16::from_be_bytes(*b));
        }
    }

    /// The same of bytes that begin at an odd place of the sum's.
    pub(crate) fn change_odd(&mut self, old: &[u8], new: &[u8]) {
        let mut by = Self::default();
        by.change(old, new);
        self.add(Self(by.0.swap_bytes()));
    }

    pub(crate) fn port(&mut self, old: u16, new: u16) {
        self.change(&old.to_be_bytes(), &new.to_be_bytes());
    }

    /// And by as much as `other`.
    pub(crate) fn add(&mut self, other: Self) {
        self.0 = add(self.0, other.0);
    }

    /// Whether it is by nothing.
    pub(crate) fn is_none(self) -> bool {
        self.0 == 0
    }

    /// The checksum that `sum` becomes.
    pub(crate) fn sum(self, sum: u16) -> u16 {
        // Nothing changed, and either zero is as good.
        if matches!(self.0, 0 | 0xffff) {
            return sum;
        }
        !add(!sum, self.0)
    }

    /// Changes the one at `off` of `m`: the old and the new.
    pub(crate) fn put(self, m: &mut Packet, off: usize) -> Result<[u16; 2], NoBufs> {
        let old = word(m, off);
        let new = self.sum(old);
        m.data.copy_in(off, &new.to_be_bytes())?;
        Ok([old, new])
    }
}

pub(crate) fn word(m: &Packet, off: usize) -> u16 {
    let mut b = [0; 2];
    m.data.copy_out(off, &mut b);
    u16::from_be_bytes(b)
}

/// Where the source address of a packet of `family` is, how long it is, and
/// where an IPv4 header has its checksum.
fn layout(family: u8) -> (usize, usize) {
    if family == INET { (12, 4) } else { (8, 16) }
}
const HEADER_SUM: usize = 10;

/// Which end an echo has its identifier at.
fn asker(q: crate::packet::Query) -> usize {
    usize::from(!q.asks)
}

/// Makes `m`, which is `p`, a packet between `to`.
///
/// # Errors
///
/// No memory to change one that is shared; it is not to be sent then.
pub(crate) fn rewrite(m: &mut Packet, p: &Described, to: &Ends) -> Result<(), NoBufs> {
    let (at, n) = layout(p.family);
    let from = p.ends();
    let mut addresses = Shift::default();
    for (i, old) in [&p.src, &p.dst].into_iter().enumerate() {
        if to.addr[i] != from.addr[i] {
            addresses.change(&old[..n], &to.addr[i][..n]);
            m.data.copy_in(at + i * n, &to.addr[i][..n])?;
        }
    }
    if p.family == INET {
        addresses.put(m, HEADER_SUM)?;
    }
    let mut ports = Shift::default();
    let sum = match (p.head, p.proto) {
        (Head::Tcp { .. } | Head::Udp { .. }, _) => {
            for i in 0..2 {
                if to.port[i] != from.port[i] {
                    ports.port(from.port[i], to.port[i]);
                    m.data.copy_in(p.off + 2 * i, &to.port[i].to_be_bytes())?;
                }
            }
            match p.proto {
                proto::TCP => p.off + 16,
                proto::UDP => p.off + 6,
                // SCTP's is over other things.
                _ => return Ok(()),
            }
        }
        (Head::Icmp { query, .. }, proto::ICMP) => {
            // An echo's.
            if let Some(q) = query.filter(|q| q.kind == 8) {
                let id = to.port[asker(q)];
                ports.port(q.id, id);
                m.data.copy_in(p.off + 4, &id.to_be_bytes())?;
            }
            // It is not over the addresses.
            addresses = Shift::default();
            p.off + 2
        }
        (Head::Icmp { .. }, _) => p.off + 2,
        _ => return Ok(()),
    };
    let old = word(m, sum);
    let is_udp = p.proto == proto::UDP;
    let later = csum::IP_TCP | csum::IP_UDP | csum::IP6_TCP | csum::IP6_UDP;
    let new = if m.hdr.csum_flags & later != 0 && !matches!(p.head, Head::Icmp { .. }) {
        // What is there is the sum over the addresses alone; the interface
        // does the rest.
        !addresses.sum(!old)
    } else if is_udp && old == 0 {
        // It has none.
        return Ok(());
    } else {
        let mut all = addresses;
        all.add(ports);
        all.sum(old)
    };
    let new = if new == 0 && is_udp { 0xffff } else { new };
    m.data.copy_in(sum, &new.to_be_bytes())
}

/// Makes the packet `inner` that the ICMP error `m`, which is `p`, is about
/// one between `to`, and the error's own ends follow it.
///
/// # Errors
///
/// As [`rewrite`].
pub(crate) fn rewrite_quoted(
    m: &mut Packet,
    p: &Described,
    inner: &Inner,
    to: &Ends,
) -> Result<(), NoBufs> {
    let (at, n) = layout(p.family);
    let v4 = p.family == INET;
    let from = &inner.ends;
    // Of the inner header, of the inner transport's sum, of the outer header,
    // and of the error's own sum.
    let mut within = Shift::default();
    let mut transport = Shift::default();
    let mut outer = Shift::default();
    let mut whole = Shift::default();
    let is_echo = |i: usize| {
        let kind = if v4 { 8 } else { 128 };
        matches!(inner.proto, proto::ICMP | proto::ICMP6)
            && inner.asks == Some(i == 0)
            && from.port[1 - i] == kind
    };
    for i in 0..2 {
        let has_port = matches!(inner.proto, proto::TCP | proto::UDP);
        let port = (has_port || is_echo(i)) && to.port[i] != from.port[i];
        if to.addr[i] == from.addr[i] && !port {
            continue;
        }
        let new = &to.addr[i][..n];
        within.change(&from.addr[i][..n], new);
        m.data.copy_in(inner.at + at + i * n, new)?;
        if port {
            transport.port(from.port[i], to.port[i]);
            whole.port(from.port[i], to.port[i]);
            let place = if has_port { 2 * i } else { 4 };
            m.data
                .copy_in(inner.off + place, &to.port[i].to_be_bytes())?;
        }
        // It goes to who sent that one, and comes from where that one went,
        // which hides the inside. (An echo's says who really sent it.)
        let icmp = matches!(inner.proto, proto::ICMP | proto::ICMP6);
        if i == 0 || !icmp {
            let other = 1 - i;
            let old = [&p.src, &p.dst][other];
            outer.change(&old[..n], new);
            m.data.copy_in(at + other * n, new)?;
        }
    }
    let mut changed = |[old, new]: [u16; 2]| whole.port(old, new);
    if inner.proto == proto::UDP && word(m, inner.off + 6) != 0 {
        let mut all = transport;
        all.add(within);
        changed(all.put(m, inner.off + 6)?);
    }
    if v4 {
        changed(within.put(m, inner.at + HEADER_SUM)?);
        outer.put(m, HEADER_SUM)?;
    } else {
        whole.add(outer);
    }
    whole.add(within);
    whole.put(m, p.off + 2).map(|_| ())
}
