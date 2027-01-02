// SPDX-License-Identifier: BSD-2-Clause
//! IPv4 header options (RFC 791): what a router and a host do with the
//! ones a packet carries, and the ones a socket asks for.
//!
//! - [`input`] is `ip_dooptions`: record route, timestamps, and loose and
//!   strict source routes, on the options of a received header, in place.
//! - [`Options`] is what a socket keeps (`inp_options`, a `struct
//!   ipoption`): the first hop of a source route before the option bytes.
//!   [`Options::from_user`] is `ip_pcbopts`.
//! - [`srcroute`] is `save_rte` and `ip_srcroute`: the way back along a
//!   source route that ended here. FreeBSD hangs the route on the packet
//!   as a tag when the option is processed; here it is read again from
//!   the header, which still holds it.
//! - [`reflected`] is `icmp_reflect`'s choice of options for a reply.
//!
//! Every length and offset is a byte from the wire or from a program:
//! nothing here indexes without a check.
//!
//! Behavior reference: sys/netinet/ip_options.c, sys/netinet/ip_icmp.c.

use alloc::vec::Vec;

use abi::errno::Errno;

pub(crate) const EOL: u8 = 0;
pub(crate) const NOP: u8 = 1;
/// Record route.
pub(crate) const RR: u8 = 7;
/// Timestamp.
pub(crate) const TS: u8 = 68;
pub(crate) const SECURITY: u8 = 130;
/// Loose source and record route.
pub(crate) const LSRR: u8 = 131;
/// Strict source and record route.
pub(crate) const SSRR: u8 = 137;

/// Where an option's length and pointer are (`IPOPT_OLEN`, `IPOPT_OFFSET`),
/// and the least a pointer is (`IPOPT_MINOFF`).
const OLEN: usize = 1;
const OFFSET: usize = 2;
const MINOFF: u8 = 4;

/// The timestamp option's flags (`IPOPT_TS_*`).
const TS_TSONLY: u8 = 0;
const TS_TSANDADDR: u8 = 1;
const TS_PRESPEC: u8 = 3;

/// The most option bytes a header holds (`MAX_IPOPTLEN`).
pub const MAX_LEN: usize = 40;
/// An mbuf's data (`MLEN`, LP64): what `setsockopt(IP_OPTIONS)` copies in.
const MLEN: usize = 224;

/// ICMP's types and codes an option's failure is answered with.
mod icmp {
    pub(super) const UNREACH: u8 = 3;
    pub(super) const PARAMPROB: u8 = 12;
    pub(super) const UNREACH_HOST: u8 = 1;
    pub(super) const UNREACH_SRCFAIL: u8 = 5;
    pub(super) const UNREACH_FILTER_PROHIB: u8 = 13;
}

/// A socket's options (`struct ipoption`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// The first hop of a source route, which the packet is addressed to
    /// (`ipopt_dst`); zeros without one.
    pub dst: [u8; 4],
    len: u8,
    list: [u8; MAX_LEN],
}

impl Options {
    fn new(dst: [u8; 4], list: &[u8]) -> Option<Self> {
        let mut o = Self {
            dst,
            len: u8::try_from(list.len()).ok()?,
            list: [0; MAX_LEN],
        };
        o.list.get_mut(..list.len())?.copy_from_slice(list);
        Some(o)
    }

    /// The option bytes, as they go into a header (`ipopt_list`).
    #[must_use]
    pub fn list(&self) -> &[u8] {
        &self.list[..usize::from(self.len)]
    }

    /// `ip_pcbopts`, on what `setsockopt(IP_OPTIONS)` was given: `None`
    /// for nothing, which turns options off. A source route's first
    /// address is taken out of the option and kept as the first hop.
    ///
    /// # Errors
    ///
    /// `EMSGSIZE` for more than an mbuf holds; `EINVAL` for a length that
    /// is no multiple of four, a malformed option, or more than 40 bytes.
    pub(crate) fn from_user(val: &[u8]) -> Result<Option<Self>, Errno> {
        if val.len() > MLEN {
            return Err(Errno::EMSGSIZE);
        }
        if val.is_empty() {
            return Ok(None);
        }
        if !val.len().is_multiple_of(4) || val.len() + 4 >= MLEN {
            return Err(Errno::EINVAL);
        }
        // The first hop goes before the options.
        let mut b = Vec::with_capacity(val.len() + 4);
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(val);
        let (mut cp, mut cnt) = (4, val.len());
        while cnt > 0 {
            let opt = *b.get(cp).ok_or(Errno::EINVAL)?;
            if opt == EOL {
                break;
            }
            let optlen = if opt == NOP {
                1
            } else {
                if cnt < 2 {
                    return Err(Errno::EINVAL);
                }
                let l = usize::from(*b.get(cp + OLEN).ok_or(Errno::EINVAL)?);
                if l < 2 || l > cnt {
                    return Err(Errno::EINVAL);
                }
                l
            };
            let optlen = if opt == LSRR || opt == SSRR {
                // The program gives the route `A, B, C, D`: `A` is where
                // the packet goes first, and is not in the option sent.
                if optlen < usize::from(MINOFF) - 1 + 4 {
                    return Err(Errno::EINVAL);
                }
                let first = cp + OFFSET + 1;
                let hop: [u8; 4] = b
                    .get(first..first + 4)
                    .and_then(|s| s.try_into().ok())
                    .ok_or(Errno::EINVAL)?;
                b[..4].copy_from_slice(&hop);
                b.drain(first..first + 4);
                cnt -= 4;
                let optlen = optlen - 4;
                b[cp + OLEN] = u8::try_from(optlen).map_err(|_| Errno::EINVAL)?;
                optlen
            } else {
                optlen
            };
            cnt -= optlen;
            cp += optlen;
        }
        if b.len() > MAX_LEN + 4 {
            return Err(Errno::EINVAL);
        }
        let dst = [b[0], b[1], b[2], b[3]];
        Self::new(dst, &b[4..]).map(Some).ok_or(Errno::EINVAL)
    }

    /// What `getsockopt(IP_OPTIONS)` gives: the first hop, then the
    /// option bytes (the stored `struct ipoption`, as FreeBSD copies it
    /// out).
    pub(crate) fn to_user(self) -> Vec<u8> {
        let mut v = Vec::with_capacity(4 + usize::from(self.len));
        v.extend_from_slice(&self.dst);
        v.extend_from_slice(self.list());
        v
    }
}

/// The settings `ip_dooptions` reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Conf {
    /// `net.inet.ip.process_options`: 0 ignore, 1 process, 2 reject.
    pub(crate) process: i32,
    /// `net.inet.ip.sourceroute`: forward source-routed packets.
    pub(crate) sourceroute: bool,
    /// `net.inet.ip.accept_sourceroute`: take those that end here.
    pub(crate) accept_sourceroute: bool,
    /// `net.inet.ip.forwarding`.
    pub(crate) forwarding: bool,
}

/// What `ip_dooptions` asks of the host's addresses and routes.
pub(crate) trait Env {
    /// Whether `a` is an address of this host (`ifa_ifwithaddr_check`).
    fn local(&self, a: &[u8; 4]) -> bool;
    /// This host's address on the link `a` is on: the other end of a
    /// point-to-point link, or a neighbour on one of its networks
    /// (`ifa_ifwithdstaddr`, then `ifa_ifwithnet`).
    fn on_link(&self, a: &[u8; 4]) -> Option<[u8; 4]>;
    /// This host's address on the way to `a` (`fib4_lookup`'s `nh_ifa`).
    fn routed(&self, a: &[u8; 4]) -> Option<[u8; 4]>;
    /// The receiving interface's address for `a` (`ifaof_ifpforaddr`).
    fn received_on(&self, a: &[u8; 4]) -> Option<[u8; 4]>;
    /// Milliseconds since midnight UTC (`iptime`), in host order.
    fn time(&self) -> u32;
}

/// What became of a packet's options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Done {
    /// Processed: the packet goes on. With `forward`, a source route gave
    /// it a new destination, and a router sends it there without looking
    /// at whose it is.
    Pass { forward: bool },
    /// Dropped without a word (a source route, on a host that is no
    /// router).
    Drop,
    /// Answered with this ICMP error; for a parameter problem the code is
    /// the offset in the header of the byte at fault.
    Bad { ty: u8, code: u8 },
}

/// A parameter problem at byte `at` of the options.
fn param(at: usize) -> Done {
    Done::Bad {
        ty: icmp::PARAMPROB,
        code: u8::try_from(crate::ip::HDR_LEN + at).unwrap_or(u8::MAX),
    }
}

const SRCFAIL: Done = Done::Bad {
    ty: icmp::UNREACH,
    code: icmp::UNREACH_SRCFAIL,
};

/// `ip_dooptions`: the options `opts` of a received header (what follows
/// its first 20 bytes), whose destination is `dst`. Routes and timestamps
/// are recorded in place, and a source route that goes on changes `dst`.
pub(crate) fn input(conf: &Conf, env: &dyn Env, dst: &mut [u8; 4], opts: &mut [u8]) -> Done {
    match conf.process {
        0 => return Done::Pass { forward: false },
        2 => {
            return Done::Bad {
                ty: icmp::UNREACH,
                code: icmp::UNREACH_FILTER_PROHIB,
            };
        }
        _ => {}
    }
    // The destination the packet came with: a timestamp asks for the
    // address it arrived for.
    let arrived_for = *dst;
    let mut forward = false;
    let (mut cp, mut cnt) = (0, opts.len());
    while cnt > 0 {
        let Some(&opt) = opts.get(cp) else {
            break;
        };
        if opt == EOL {
            break;
        }
        let optlen = if opt == NOP {
            1
        } else {
            if cnt < 2 {
                return param(cp + OLEN);
            }
            let l = usize::from(opts[cp + OLEN]);
            if l < 2 || l > cnt {
                return param(cp + OLEN);
            }
            l
        };
        // This option alone, its bounds checked above.
        let Some(o) = opts.get_mut(cp..cp + optlen) else {
            return param(cp + OLEN);
        };
        match opt {
            LSRR | SSRR => {
                if optlen < OFFSET + 1 {
                    return param(cp + OLEN);
                }
                if o[OFFSET] < MINOFF {
                    return param(cp + OFFSET);
                }
                if !env.local(dst) {
                    if opt == SSRR {
                        return SRCFAIL;
                    }
                    if !conf.sourceroute {
                        return SRCFAIL;
                    }
                    // A loose route, and not at its next stop yet:
                    // nothing to do but forward.
                } else {
                    let off = usize::from(o[OFFSET]) - 1;
                    if off + 4 > optlen {
                        // The end of the route, which should be this host.
                        if !conf.accept_sourceroute {
                            return SRCFAIL;
                        }
                    } else {
                        if !conf.sourceroute {
                            return if conf.forwarding { SRCFAIL } else { Done::Drop };
                        }
                        let next = [o[off], o[off + 1], o[off + 2], o[off + 3]];
                        // The address this host sends it on from takes
                        // the next stop's place in the record.
                        let mine = if opt == SSRR {
                            env.on_link(&next)
                        } else {
                            env.routed(&next)
                        };
                        let Some(mine) = mine else {
                            return SRCFAIL;
                        };
                        o[off..off + 4].copy_from_slice(&mine);
                        *dst = next;
                        o[OFFSET] = o[OFFSET].saturating_add(4);
                        // A group's packet is left to the multicast
                        // router's check.
                        forward = next[0] & 0xf0 != 0xe0;
                    }
                }
            }
            RR => {
                if optlen < OFFSET + 1 {
                    return param(cp + OFFSET);
                }
                if o[OFFSET] < MINOFF {
                    return param(cp + OFFSET);
                }
                let off = usize::from(o[OFFSET]) - 1;
                // No room left: ignored.
                if off + 4 <= optlen {
                    // The address it leaves by; this host's own, if it
                    // is for this host.
                    let mine = if env.local(dst) {
                        Some(*dst)
                    } else {
                        env.routed(dst)
                    };
                    let Some(mine) = mine else {
                        return Done::Bad {
                            ty: icmp::UNREACH,
                            code: icmp::UNREACH_HOST,
                        };
                    };
                    o[off..off + 4].copy_from_slice(&mine);
                    o[OFFSET] = o[OFFSET].saturating_add(4);
                }
            }
            TS => {
                if !(4..=MAX_LEN).contains(&optlen) {
                    return param(cp + OLEN);
                }
                if o[OFFSET] < 5 {
                    return param(cp + OLEN);
                }
                let mut off = usize::from(o[OFFSET]);
                if off + 4 > optlen {
                    // Full: the count of hosts that found no room.
                    o[OFFSET + 1] = o[OFFSET + 1].wrapping_add(1 << 4);
                    if o[OFFSET + 1] & 0xf0 == 0 {
                        return param(cp + OFFSET);
                    }
                } else {
                    off -= 1;
                    let stamp = match o[OFFSET + 1] & 0x0f {
                        TS_TSONLY => true,
                        TS_TSANDADDR => {
                            if off + 8 > optlen {
                                return param(cp + OFFSET);
                            }
                            match env.received_on(&arrived_for) {
                                Some(a) => {
                                    o[off..off + 4].copy_from_slice(&a);
                                    o[OFFSET] = o[OFFSET].saturating_add(4);
                                    off += 4;
                                    true
                                }
                                None => false,
                            }
                        }
                        TS_PRESPEC => {
                            if off + 8 > optlen {
                                return param(cp + OFFSET);
                            }
                            let who = [o[off], o[off + 1], o[off + 2], o[off + 3]];
                            if env.local(&who) {
                                o[OFFSET] = o[OFFSET].saturating_add(4);
                                off += 4;
                                true
                            } else {
                                false
                            }
                        }
                        _ => return param(cp + OFFSET + 1),
                    };
                    if stamp {
                        let Some(at) = o.get_mut(off..off + 4) else {
                            return param(cp + OFFSET);
                        };
                        at.copy_from_slice(&env.time().to_be_bytes());
                        o[OFFSET] = o[OFFSET].saturating_add(4);
                    }
                }
            }
            _ => {}
        }
        cnt -= optlen;
        cp += optlen;
    }
    Done::Pass {
        forward: forward && conf.forwarding,
    }
}

/// `save_rte` and `ip_srcroute`: the options that send a reply back along
/// the source route a packet from `src` arrived by, if its header's
/// options `opts` hold one that ended here. The first hop back is the
/// last one recorded; the rest follow in reverse, and `src` is the end.
pub(crate) fn srcroute(opts: &[u8], src: [u8; 4]) -> Option<Options> {
    let mut found = None;
    let (mut cp, mut cnt) = (0, opts.len());
    while cnt > 0 {
        let opt = *opts.get(cp)?;
        if opt == EOL {
            break;
        }
        let optlen = if opt == NOP {
            1
        } else {
            let l = usize::from(*opts.get(cp + OLEN)?);
            if l < 2 || l > cnt {
                return None;
            }
            l
        };
        if (opt == LSRR || opt == SSRR) && optlen > OFFSET {
            let o = opts.get(cp..cp + optlen)?;
            // At its end: the pointer is past the last address.
            if o[OFFSET] >= MINOFF && usize::from(o[OFFSET]) - 1 + 4 > optlen {
                found = Some(o);
            }
        }
        cnt -= optlen;
        cp += optlen;
    }
    let o = found?;
    let hops = (o.len() - OFFSET - 1) / 4;
    if hops == 0 {
        return None;
    }
    let hop = |n: usize| -> [u8; 4] {
        let at = OFFSET + 1 + 4 * n;
        [o[at], o[at + 1], o[at + 2], o[at + 3]]
    };
    // A no-operation to align, the option's head with its pointer at the
    // start, the stops before the last in reverse, and the sender.
    let mut list = Vec::with_capacity(4 + 4 * hops);
    list.extend_from_slice(&[NOP, o[0], o[OLEN], MINOFF]);
    for n in (0..hops - 1).rev() {
        list.extend_from_slice(&hop(n));
    }
    list.extend_from_slice(&src);
    Options::new(hop(hops - 1), &list)
}

/// `icmp_reflect`'s options for the reply to a packet from `src` whose
/// header held `opts`: the source route back, if one ended here and such
/// routes are taken, then the packet's record route, timestamp and
/// security options as they are, padded to a multiple of four. What would
/// not fit in a header is left out (FreeBSD does not check).
pub(crate) fn reflected(opts: &[u8], src: [u8; 4], accept_sourceroute: bool) -> Option<Options> {
    let back = if accept_sourceroute {
        srcroute(opts, src)
    } else {
        None
    };
    let dst = back.map_or([0; 4], |b| b.dst);
    let mut list: Vec<u8> = back.map_or_else(Vec::new, |b| b.list().to_vec());
    let (mut cp, mut cnt) = (0, opts.len());
    while cnt > 0 {
        let Some(&opt) = opts.get(cp) else {
            break;
        };
        if opt == EOL {
            break;
        }
        let len = if opt == NOP {
            1
        } else {
            if cnt < 2 {
                break;
            }
            let l = usize::from(opts[cp + OLEN]);
            if l < 2 || l > cnt {
                break;
            }
            l
        };
        if matches!(opt, RR | TS | SECURITY) && list.len() + len <= MAX_LEN {
            list.extend_from_slice(&opts[cp..cp + len]);
        }
        cnt -= len;
        cp += len;
    }
    while !list.len().is_multiple_of(4) {
        list.push(EOL);
    }
    if list.is_empty() || list.len() > MAX_LEN {
        return None;
    }
    Options::new(dst, &list)
}

#[cfg(test)]
#[path = "ipopt_tests.rs"]
mod tests;
