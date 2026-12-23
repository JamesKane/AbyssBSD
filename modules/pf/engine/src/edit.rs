// SPDX-License-Identifier: BSD-2-Clause
//! What a TCP connection's state changes in its segments besides their ends:
//! sequence numbers, timestamps, and the hop limit.
//!
//! With `modulate state` or `synproxy state` each end sees the other's
//! sequence numbers moved by an amount of this filter's: hosts that choose
//! theirs badly are not found out, and a connection that the filter opened
//! itself goes on with the numbers it chose.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_tcp_track_full`,
//! `pf_modulate_sack`, `pf_test_state_icmp`).

use alloc::boxed::Box;

use mbuf::{NoBufs, Packet};

use crate::packet::{Described, Inner};
use crate::rewrite::Shift;
use crate::rule::INET;
use crate::scrub::{self, option, patch};

/// `TCPOPT_SACK`.
const SACK: u8 = 5;

/// What is to be another in a packet that passes.
#[derive(Clone, Debug)]
pub(crate) enum Edit {
    Segment(Box<Segment>),
    /// The number of the segment that an ICMP error is about.
    Quoted {
        at: usize,
        seq: [u32; 2],
    },
}

/// What is to be another in a segment.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Segment {
    /// The old and the new, if it is another.
    pub(crate) seq: Option<[u32; 2]>,
    pub(crate) ack: Option<[u32; 2]>,
    pub(crate) hops: Option<u8>,
    /// Its options as they are to be, and how much of that there is.
    pub(crate) options: Options,
}

/// A segment's options, and by how much changes to them change its checksum.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    b: [u8; 40],
    n: usize,
    pub(crate) by: Shift,
}

impl Segment {
    pub(crate) fn is_any(&self) -> bool {
        let numbers = self.seq.is_some() || self.ack.is_some();
        numbers || self.hops.is_some() || !self.options.by.is_none()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            b: [0; 40],
            n: 0,
            by: Shift::default(),
        }
    }
}

impl Options {
    /// Those of the segment at `off` of `m`.
    pub(crate) fn of(m: &Packet, off: usize) -> Self {
        let mut o = Self::default();
        o.n = scrub::tcp_options(m, off, &mut o.b).len();
        o
    }

    /// The bytes, and the change so far.
    pub(crate) fn parts(&mut self) -> (&mut [u8], &mut Shift) {
        (&mut self.b[..self.n], &mut self.by)
    }

    /// `pf_modulate_sack`: takes `less` from what they acknowledge.
    pub(crate) fn sack(&mut self, less: u32) {
        let (o, by) = self.parts();
        let mut from = 0;
        while let Some(i) = option(o, from, SACK, 10) {
            let end = i + usize::from(o[i + 1]);
            let mut at = i + 2;
            // Pairs only.
            while at + 8 <= end {
                for at in [at, at + 4] {
                    let n = u32::from_be_bytes([o[at], o[at + 1], o[at + 2], o[at + 3]]);
                    patch(o, at, n.wrapping_sub(less).to_be_bytes(), by);
                }
                at += 8;
            }
            from = end;
        }
    }
}

impl Edit {
    /// Does it to `m`, which is `p`.
    ///
    /// # Errors
    ///
    /// No memory to change a packet that is shared.
    pub(crate) fn make(&self, m: &mut Packet, p: &Described) -> Result<(), NoBufs> {
        let s = match self {
            Self::Segment(s) => s,
            Self::Quoted { at, seq } => {
                let [old, new] = seq.map(u32::to_be_bytes);
                m.data.copy_in(*at, &new)?;
                let mut by = Shift::default();
                by.change(&old, &new);
                return by.put(m, p.off + 2).map(|_| ());
            }
        };
        let mut by = Shift::default();
        for (at, n) in [(4, s.seq), (8, s.ack)] {
            if let Some([old, new]) = n.map(|n| n.map(u32::to_be_bytes)) {
                m.data.copy_in(p.off + at, &new)?;
                by.change(&old, &new);
            }
        }
        let o = &s.options;
        if !o.by.is_none() {
            m.data.copy_in(p.off + 20, &o.b[..o.n])?;
            by.add(o.by);
        }
        if !by.is_none() {
            scrub::mend_tcp(m, p.off, by)?;
        }
        match s.hops {
            Some(hops) if p.family == INET => scrub::set_hops4(m, hops),
            Some(hops) => m.data.copy_in(7, &[hops]),
            None => Ok(()),
        }
    }

    /// The number of the segment that the ICMP error's packet `i` quotes made
    /// `seq` again.
    pub(crate) fn quoted(i: &Inner, seq: [u32; 2]) -> Self {
        Self::Quoted { at: i.off + 4, seq }
    }
}
