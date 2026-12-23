// SPDX-License-Identifier: BSD-2-Clause
//! Packet filters on a bridge (`net.link.bridge.pfil_*`): the IP packets
//! in the frames that cross it are shown to the filters as if they went in
//! by the member they came by and the bridge, and out by the bridge and the
//! member they leave by.
//!
//! Behavior reference: sys/net/if_bridge.c (`bridge_pfil`,
//! `bridge_ip_checkbasic`, `bridge_fragment`).

use alloc::sync::Arc;
use alloc::vec::Vec;

use mbuf::{Packet, csum};

use crate::Vnet;
use crate::bridge::Conf;
use crate::ether::{HDR_LEN, ty};
use crate::ifnet::Stats;
use crate::pfil::{self, At, Dir, Point, Verdict};
use crate::view::IfView;

/// `ETHERMTU`: a type below it is a length, before an LLC header.
const LENGTH: u16 = 1500;
/// `struct llc` with a SNAP header, whose last two bytes are the type.
const SNAP: usize = 8;

/// Whether a filter is to see what crosses `vnet`'s bridges.
pub(crate) fn is_on(vnet: &Vnet) -> bool {
    let c = &vnet.bridge;
    (Conf::get(&c.pfil_member) || Conf::get(&c.pfil_bridge)) && is_hooked(vnet)
}

/// Whether one is to see what a member hands to the bridge itself or another
/// member (`pfil_local_phys`).
pub(crate) fn is_on_here(vnet: &Vnet) -> bool {
    Conf::get(&vnet.bridge.pfil_local_phys) && is_on(vnet)
}

/// `PFIL_HOOKED_IN_46`, `PFIL_HOOKED_OUT_46`.
fn is_hooked(vnet: &Vnet) -> bool {
    vnet.pfil.hooked(Point::Ip) || vnet.pfil.hooked(Point::Ip6)
}

/// `bridge_ip_checkbasic`, `bridge_ip6_checkbasic`: whether `m` begins with a
/// header that a filter may look at.
fn is_sound(m: &Packet, v6: bool) -> bool {
    let mut h = [0u8; 60];
    let got = m.data.copy_out(0, &mut h);
    if v6 {
        return got >= 40 && h[0] >> 4 == 6;
    }
    let hlen = usize::from(h[0] & 0xf) * 4;
    if got < 20 || h[0] >> 4 != 4 || hlen < 20 || got < hlen {
        return false;
    }
    let good = if m.hdr.csum_flags & csum::IP_CHECKED != 0 {
        m.hdr.csum_flags & csum::IP_VALID != 0
    } else {
        sum(&h[..hlen]) == 0xffff
    };
    let len = usize::from(u16::from_be_bytes([h[2], h[3]]));
    good && (hlen..=m.len()).contains(&len)
}

/// The one's complement sum of a header.
fn sum(h: &[u8]) -> u16 {
    let (words, _) = h.as_chunks::<2>();
    let all: u32 = words
        .iter()
        .map(|w| u32::from(u16::from_be_bytes(*w)))
        .sum();
    let once = (all & 0xffff) + (all >> 16);
    u16::try_from((once & 0xffff) + (once >> 16)).unwrap_or(0)
}

/// Makes an IPv4 header's checksum anew; whether there is one.
fn seal(m: &mut Packet) -> bool {
    let mut h = [0u8; 60];
    let got = m.data.copy_out(0, &mut h);
    let hlen = usize::from(h[0] & 0xf) * 4;
    if hlen < 20 || got < hlen {
        return false;
    }
    h[10..12].fill(0);
    let new = !sum(&h[..hlen]);
    m.data.copy_in(10, &new.to_be_bytes()).is_ok()
}

/// `bridge_pfil`: what the filters leave of frame `m`, which passes between
/// `member` and `bridge`, or is with one of them only. One too long for the
/// member it leaves by, as several may be put together, is several.
pub(crate) fn pass(
    vnet: &Arc<Vnet>,
    mut m: Packet,
    bridge: Option<&IfView>,
    member: Option<&IfView>,
    dir: Dir,
) -> Vec<Packet> {
    let conf = &vnet.bridge;
    let mut head = [0u8; HDR_LEN + SNAP];
    let got = m.data.copy_out(0, &mut head);
    if got < HDR_LEN {
        return Vec::new();
    }
    let mut proto = u16::from_be_bytes([head[12], head[13]]);
    let mut len = HDR_LEN;
    if proto < LENGTH && got == head.len() && head[14..17] == [0xaa, 0xaa, 3] {
        proto = u16::from_be_bytes([head[20], head[21]]);
        len += SNAP;
    }
    let point = match proto {
        ty::IP => Point::Ip,
        ty::IPV6 => Point::Ip6,
        ty::ARP | ty::REVARP => return alloc::vec![m],
        _ if Conf::get(&conf.pfil_onlyip) => return Vec::new(),
        _ => return alloc::vec![m],
    };
    m.data.trim_front(len);
    if dir == Dir::In && !is_sound(&m, point == Point::Ip6) {
        return Vec::new();
    }
    let by_member = member.filter(|_| Conf::get(&conf.pfil_member));
    let by_bridge = bridge.filter(|_| Conf::get(&conf.pfil_bridge));
    let order = match dir {
        Dir::In => [by_member, by_bridge],
        _ => [by_bridge, by_member],
    };
    for i in order.into_iter().flatten() {
        let at = At {
            point,
            dir,
            ifindex: i.index,
        };
        match vnet.pfil.run(vnet, at, m) {
            Verdict::Pass(back) => m = back,
            Verdict::Dropped | Verdict::Consumed => return Vec::new(),
        }
    }
    let mut all = match by_member {
        Some(i) if point == Point::Ip && dir != Dir::In && m.len() > i.mtu as usize => {
            let cut = pfil::cut(vnet, m, i.index);
            if cut.is_empty() {
                let to: &Stats = bridge.map_or(&i.stats, |b| &b.stats);
                to.oerrors.add(1);
            }
            cut
        }
        _ => {
            if point == Point::Ip && !seal(&mut m) {
                return Vec::new();
            }
            alloc::vec![m]
        }
    };
    all.retain_mut(|m| {
        let put = m.prepend(len).map(|b| b.copy_from_slice(&head[..len]));
        put.is_ok()
    });
    all
}
