// SPDX-License-Identifier: BSD-2-Clause
//! Addresses that depend on the interfaces and routes there are: an
//! interface's or a group's own, one without a route, and one that came by
//! another way than an answer would go. FreeBSD keeps a table for each use of
//! an interface's name, filled again whenever an address changes; here a
//! packet reads the stack's own view, which is as fresh and needs no lock.
//!
//! Behavior reference: sys/netpfil/pf/pf_if.c (`pfi_dynaddr_setup`,
//! `pfi_instance_add`, `pfi_match_addr`), pf.c (`pf_routable`).

use alloc::vec::Vec;

use abi::net::{iff, rtf};
use net::Family;
use net::addr::{In6, is_linklocal6, v4_of};
use net::ifnet::{Gateway, Ifaddr};
use net::view::{IfView, View};

use crate::eval::is_interface;
use crate::rule::{Address, INET, INET6};

/// `PFI_AFLAG_*`.
mod of {
    pub(super) const NETWORK: u8 = 1;
    pub(super) const BROADCAST: u8 = 2;
    pub(super) const PEER: u8 = 4;
    /// The first address only.
    pub(super) const NO_ALIAS: u8 = 8;
}

/// An address with how much of it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Net {
    /// An IPv4 one is the first four bytes.
    pub(crate) addr: [u8; 16],
    pub(crate) bits: u8,
    pub(crate) family: u8,
}

/// The first `bits` of a mask of 16 bytes.
pub(crate) fn mask_of(bits: u8) -> [u8; 16] {
    let ones = u128::MAX.checked_shl(128 - u32::from(bits.min(128)));
    ones.unwrap_or(0).to_be_bytes()
}

/// `pfi_unmask`: how many bits `mask` has before its first 0.
pub(crate) fn bits_of(mask: &[u8; 16]) -> u8 {
    u8::try_from(u128::from_be_bytes(*mask).leading_ones()).unwrap_or(128)
}

/// `a` as a rule has it.
fn plain(family: Family, a: &In6) -> [u8; 16] {
    let mut out = [0; 16];
    match family {
        Family::Inet => out[..4].copy_from_slice(&v4_of(a)),
        Family::Inet6 => {
            out = *a;
            if is_linklocal6(a) {
                // Which link it is on is not on the wire.
                (out[2], out[3]) = (0, 0);
            }
        }
    }
    out
}

/// Which of `x`'s addresses `flags` ask for on an interface of `iff`.
fn wanted(x: &Ifaddr, iff: u32, flags: u8) -> Option<[u8; 16]> {
    let v6 = x.family == Family::Inet6;
    let only = flags & (of::NETWORK | of::NO_ALIAS) != 0;
    if only && v6 && is_linklocal6(&x.addr) {
        return None;
    }
    let a = if flags & of::BROADCAST != 0 {
        if v6 || iff & iff::BROADCAST == 0 {
            return None;
        }
        x.broadcast?
    } else if flags & of::PEER != 0 {
        if iff & iff::POINTOPOINT == 0 {
            return None;
        }
        x.dst?
    } else {
        x.addr
    };
    Some(plain(x.family, &a))
}

/// `pfi_table_update`: the addresses `w` stands for now, each given to `f`.
pub(crate) fn each(w: &Address, family: u8, v: &View, f: &mut dyn FnMut(Net)) {
    let name = match w.interface.bytes() {
        b"self" => b"all",
        n => n,
    };
    let bits = match (bits_of(&w.mask), family) {
        (32, INET) => 128,
        (n, _) => n,
    };
    for i in v.ifaces.iter().filter(|i| is_interface(name, i)) {
        let mut got = [false; 2];
        for x in &i.addrs {
            let v6 = usize::from(x.family == Family::Inet6);
            let Some(mut addr) = wanted(x, i.flags, w.flags) else {
                continue;
            };
            if w.flags & of::NO_ALIAS != 0 && got[v6] {
                continue;
            }
            got[v6] = true;
            let mut bits = bits;
            if bits == 128 && w.flags & of::NETWORK != 0 {
                bits = x.plen;
            }
            let family = if v6 == 1 {
                INET6
            } else {
                bits = bits.min(32);
                INET
            };
            for (a, m) in addr.iter_mut().zip(mask_of(bits)) {
                *a &= m;
            }
            f(Net { addr, bits, family });
        }
    }
}

/// Those of `family`, or, 0, of both, by address, the narrowest first, as a
/// table has them.
pub(crate) fn sorted(w: &Address, family: u8, v: &View) -> Vec<Net> {
    let mut all = Vec::new();
    each(w, family, v, &mut |n| {
        if family == 0 || n.family == family {
            all.push(n);
        }
    });
    // As numbers, whose comparison every module has.
    all.sort_unstable_by(|a, b| {
        let key = |n: &Net| u128::from_be_bytes(n.addr);
        let by_address = a.family.cmp(&b.family).then(key(a).cmp(&key(b)));
        by_address.then(b.bits.cmp(&a.bits))
    });
    all.dedup();
    all
}

/// `pfi_match_addr`: whether `a` is one that `w` stands for.
pub(crate) fn has(w: &Address, a: &[u8; 16], family: u8, v: &View) -> bool {
    let mut found = false;
    each(w, family, v, &mut |n| {
        let mut same = a.iter().zip(n.addr).zip(mask_of(n.bits));
        found |= n.family == family && same.all(|((a, n), m)| (a ^ n) & m == 0);
    });
    found
}

/// How many `w` stands for, of a rule about `family` or, 0, about both
/// (`pfi_dynaddr_copyout`).
pub(crate) fn count(w: &Address, family: u8, v: &View) -> u32 {
    let all = sorted(w, family, v);
    u32::try_from(all.len()).unwrap_or(u32::MAX)
}

/// Where a packet to `a` leaves by table `fib`: the interface, and the router
/// if there is one, as the route has it. None if it does not.
pub(crate) fn way_to<'v>(
    a: &[u8; 16],
    family: u8,
    v: &'v View,
    fib: u16,
) -> Option<(&'v IfView, Option<[u8; 16]>)> {
    let (family, dst) = if family == INET {
        (Family::Inet, net::addr::from_v4([a[0], a[1], a[2], a[3]]))
    } else {
        (Family::Inet6, *a)
    };
    let r = v.route_in(fib, family, &dst)?;
    if r.flags & (rtf::REJECT | rtf::BLACKHOLE) != 0 {
        return None;
    }
    let router = match r.gateway {
        Gateway::Addr(g) if r.flags & rtf::GATEWAY != 0 => Some(g),
        _ => None,
    };
    v.by_index(r.ifindex).map(|i| (i, router))
}

/// `pf_routable`: whether table `fib` has a route to `a`; with `on`, by that
/// interface.
pub(crate) fn is_routable(
    a: &[u8; 16],
    family: u8,
    v: &View,
    fib: u16,
    on: Option<&IfView>,
) -> bool {
    let (family, dst) = if family == INET {
        (Family::Inet, net::addr::from_v4([a[0], a[1], a[2], a[3]]))
    } else {
        if is_linklocal6(a) {
            return true;
        }
        (Family::Inet6, *a)
    };
    let Some(best) = v.route_in(fib, family, &dst) else {
        return false;
    };
    // Any of the ways there are to it. This host's own address is by the
    // interface it is on (`nh_aifp`), though its route is by `lo0`.
    on.is_none_or(|on| {
        let own = |x: &Ifaddr| x.family == family && plain(family, &x.addr) == *a;
        if on.addrs.iter().any(own) {
            return true;
        }
        v.routes.iter().any(|r| {
            r.ifindex == on.index
                && (r.family, r.fib, r.plen, r.dst) == (best.family, best.fib, best.plen, best.dst)
        })
    })
}
