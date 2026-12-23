// SPDX-License-Identifier: BSD-2-Clause
//! Fingerprints of operating systems (`/etc/pf.os`): what a system's first
//! TCP segment looks like, and the systems that send such a one.
//!
//! Behavior reference: sys/netpfil/pf/pf_osfp.c, sys/netpfil/pf/pf.h.

use alloc::vec::Vec;

use abi::errno::Errno;
use mbuf::Packet;

use crate::packet::{Described, Head};
use crate::rule::INET;
use crate::scrub::tcp_options;
use crate::track::{ACK, SYN};

/// `struct pf_osfp_ioctl`, and `struct pf_osfp_entry` at its start: a list
/// pointer, the packed name, flags, and three names of 32 bytes.
pub(crate) const REQUEST: usize = 136;
const ENTRY: usize = 112;
const OS: core::ops::Range<usize> = 8..12;
const NAMES: usize = 16;
const NAME: usize = 32;

/// What a SYN is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Look {
    options: u64,
    window: u16,
    size: u16,
    mss: u16,
    flags: u16,
    option_count: u8,
    window_scale: u8,
    ttl: u8,
}

/// A look, and the entries of the systems that have it, as they came: the
/// last first.
#[derive(Debug)]
struct Fingerprint {
    look: Look,
    systems: Vec<[u8; ENTRY]>,
}

/// The list, in the order it was filled.
#[derive(Debug, Default)]
pub(crate) struct Fingerprints(Vec<Fingerprint>);

/// `PF_OSFP_*`: how a look's numbers are meant.
mod is {
    pub(super) const WINDOW_MULTIPLE: u16 = 0x1;
    pub(super) const WINDOW_ANY: u16 = 0x2;
    /// So many segments, or packets.
    pub(super) const WINDOW_SEGMENTS: u16 = 0x4;
    pub(super) const WINDOW_PACKETS: u16 = 0x8;
    pub(super) const SIZE_MULTIPLE: u16 = 0x10;
    pub(super) const SIZE_ANY: u16 = 0x20;
    pub(super) const SCALE_MULTIPLE: u16 = 0x80;
    pub(super) const SCALE_ANY: u16 = 0x100;
    pub(super) const MSS_MULTIPLE: u16 = 0x400;
    pub(super) const MSS_ANY: u16 = 0x800;
    pub(super) const NOT_CUT: u16 = 0x1000;
    pub(super) const TIME_ZERO: u16 = 0x2000;
}
/// `PF_OSFP_UNKNOWN`.
const UNKNOWN: u32 = u32::MAX;
/// `PF_OSFP_MAXTTL_OFFSET`: how many routers there may be on the way.
const FAR: u8 = 40;

impl Look {
    /// `pf_osfp_fingerprint_hdr`: that of `m`, which is `p`; none if it does
    /// not begin a connection, or has an option that is not known.
    fn of(m: &Packet, p: &Described) -> Option<Self> {
        let Head::Tcp { segment, .. } = &p.head else {
            return None;
        };
        if segment.flags & (SYN | ACK) != SYN {
            return None;
        }
        let mut h = [0; 8];
        m.data.copy_out(0, &mut h[..]);
        let mut look = Self {
            options: 0,
            window: segment.window,
            size: u16::try_from(p.total).unwrap_or(u16::MAX),
            mss: 0,
            flags: is::NOT_CUT,
            option_count: 0,
            window_scale: 0,
            ttl: crate::across::hops(m, p.family),
        };
        if p.family == INET && h[6] & 0x40 == 0 {
            look.flags = 0;
        }
        let mut b = [0; 40];
        let mut rest: &[u8] = tcp_options(m, p.off, &mut b);
        while let Some(kind) = rest.first().filter(|k| **k != 0) {
            let len = if *kind == 1 {
                1
            } else {
                usize::from(*rest.get(1)?).max(2)
            };
            let data = rest.get(1..len)?;
            let what = match kind {
                1 => 0,
                2 => {
                    if let [_, a, b, ..] = data {
                        look.mss = u16::from_be_bytes([*a, *b]);
                    }
                    2
                }
                3 => {
                    look.window_scale = *data.get(1).unwrap_or(&0);
                    1
                }
                4 => 3,
                8 => {
                    if data.len() >= 9 && data[1..5] == [0; 4] {
                        look.flags |= is::TIME_ZERO;
                    }
                    4
                }
                _ => return None,
            };
            look.option_count += 1;
            look.options = look.options << 3 | what;
            rest = &rest[len..];
        }
        Some(look)
    }

    /// `pf_osfp_find`'s question: whether a segment that looks `like` is of
    /// this kind.
    ///
    /// FreeBSD loses the window scale it reads on a little-endian machine, so
    /// that no look with one is found there.
    fn has(&self, like: &Self) -> bool {
        const MARKS: u16 = is::NOT_CUT | is::TIME_ZERO;
        let number = |(any, multiple): (u16, u16), own: u16, n: u16| {
            if self.flags & any != 0 {
                true
            } else if self.flags & multiple != 0 {
                own != 0 && n.is_multiple_of(own)
            } else {
                own == n
            }
        };
        // Some routers change the segment size, but not the window.
        let times = |head: u16| {
            let is = |by: u16| {
                by != 0 && like.window.is_multiple_of(by) && like.window / by == self.window
            };
            like.mss != 0 && (is(like.mss.wrapping_add(head)) || is(1460 + head))
        };
        let window = if self.flags & is::WINDOW_ANY != 0 {
            true
        } else if self.flags & is::WINDOW_SEGMENTS != 0 {
            times(0)
        } else if self.flags & is::WINDOW_PACKETS != 0 {
            times(40)
        } else {
            number((0, is::WINDOW_MULTIPLE), self.window, like.window)
        };
        (self.options, self.option_count) == (like.options, like.option_count)
            && self.ttl >= like.ttl
            && self.ttl - like.ttl <= FAR
            && self.flags & MARKS == like.flags & MARKS
            && number((is::SIZE_ANY, is::SIZE_MULTIPLE), self.size, like.size)
            && number((is::MSS_ANY, is::MSS_MULTIPLE), self.mss, like.mss)
            && number(
                (is::SCALE_ANY, is::SCALE_MULTIPLE),
                self.window_scale.into(),
                like.window_scale.into(),
            )
            && window
    }
}

/// `pf_osfp_match`: whether one of `systems` is what a rule means by `wanted`:
/// a class, a version and a part of it, each 0 for any.
pub(crate) fn is_one(systems: Option<&[u32]>, wanted: u32) -> bool {
    let Some(all) = systems else {
        return wanted == UNKNOWN;
    };
    all.iter().any(|s| {
        [20, 10, 0].into_iter().all(|at| {
            let part = |v: u32| v >> at & 0x3ff;
            part(wanted) == 0 || part(wanted) == part(*s)
        })
    })
}

fn half(b: &[u8; REQUEST], at: usize) -> u16 {
    u16::from_ne_bytes([b[at], b[at + 1]])
}

impl Fingerprints {
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// `pf_osfp_fingerprint`: the systems that `m`, which is `p`, may be from;
    /// none if nothing is known that looks like it.
    pub(crate) fn of(&self, m: &Packet, p: &Described) -> Option<Vec<u32>> {
        let like = Look::of(m, p)?;
        let f = self.0.iter().find(|f| f.look.has(&like))?;
        let name = |e: &[u8; ENTRY]| u32::from_ne_bytes([e[8], e[9], e[10], e[11]]);
        Some(f.systems.iter().map(name).collect())
    }

    /// `pf_osfp_add`.
    ///
    /// # Errors
    ///
    /// `EEXIST` if this system has this look already.
    pub(crate) fn add(&mut self, b: &[u8; REQUEST]) -> Result<(), Errno> {
        let mut options = [0; 8];
        options.copy_from_slice(&b[112..120]);
        let look = Look {
            options: u64::from_ne_bytes(options),
            window: half(b, 120),
            size: half(b, 122),
            mss: half(b, 124),
            flags: half(b, 126),
            option_count: b[128],
            window_scale: b[129],
            ttl: b[130],
        };
        let mut entry = [0; ENTRY];
        entry.copy_from_slice(&b[..ENTRY]);
        // Nothing of the caller's pointer is kept.
        entry[..OS.start].fill(0);
        for n in 0..3 {
            entry[NAMES + (n + 1) * NAME - 1] = 0;
        }
        let same = |e: &[u8; ENTRY]| e[OS] == entry[OS] && e[NAMES..] == entry[NAMES..];
        match self.0.iter_mut().find(|f| f.look == look) {
            Some(f) if f.systems.iter().any(same) => Err(Errno::EEXIST),
            Some(f) => {
                f.systems.push(entry);
                Ok(())
            }
            None => {
                self.0.push(Fingerprint {
                    look,
                    systems: alloc::vec![entry],
                });
                Ok(())
            }
        }
    }

    /// `pf_osfp_get`: number `fp_getnum` of all, in `b`'s place. As there,
    /// the TCP options are not told.
    ///
    /// # Errors
    ///
    /// `EBUSY` past the last.
    pub(crate) fn get(&self, b: &mut [u8; REQUEST]) -> Result<(), Errno> {
        let number = [b[132], b[133], b[134], b[135]];
        let (look, entry) = usize::try_from(i32::from_ne_bytes(number))
            .ok()
            .and_then(|n| {
                self.0
                    .iter()
                    .flat_map(|f| f.systems.iter().rev().map(|e| (&f.look, e)))
                    .nth(n)
            })
            .ok_or(Errno::EBUSY)?;
        b.fill(0);
        b[..ENTRY].copy_from_slice(entry);
        for (at, v) in [
            (120, look.window),
            (122, look.size),
            (124, look.mss),
            (126, look.flags),
        ] {
            b[at..at + 2].copy_from_slice(&v.to_ne_bytes());
        }
        b[129] = look.window_scale;
        b[130] = look.ttl;
        b[132..136].copy_from_slice(&number);
        Ok(())
    }
}
