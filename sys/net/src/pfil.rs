// SPDX-License-Identifier: BSD-2-Clause
//! Packet filter hooks (docs/PF.md §4): the points on the packet path
//! where a filter, such as `pf.ko`'s, sees each packet and may pass it,
//! changed or not, drop it, or keep it.
//!
//! Each VNET has its own. A filter is called with no lock held, inside
//! the network epoch, and may send packets of its own. With none hooked a
//! packet pays one load.
//!
//! Behavior reference: sys/net/pfil.c, sys/net/pfil.h.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

use mbuf::{Packet, flags};
use sync::SpinLock;

use crate::Vnet;
use crate::view::{self, Published};

/// A place packets pass (`struct pfil_head`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Point {
    /// IPv4 in, out and forwarded (`V_inet_pfil_head`): the packet begins
    /// with its header.
    Ip = 0,
    /// IPv6's (`V_inet6_pfil_head`).
    Ip6 = 1,
    /// IPv4 about to be delivered here (`V_inet_local_pfil_head`), as if
    /// out of `lo0`.
    IpLocal = 2,
    /// IPv6's (`V_inet6_local_pfil_head`).
    Ip6Local = 3,
}

const POINTS: usize = 4;

/// Which way a packet goes (`PFIL_IN`, `PFIL_OUT`, `PFIL_FWD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    In,
    Out,
    /// Out, for another host: `PFIL_OUT | PFIL_FWD`.
    Forward,
}

/// Where a packet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub point: Point,
    pub dir: Dir,
    /// The interface it came in by or leaves by.
    pub ifindex: u16,
}

/// What a filter says of a packet (`pfil_return_t`).
#[derive(Debug)]
pub enum Verdict {
    /// It goes on, as the filter left it.
    Pass(Packet),
    /// It is dropped: `EACCES` to a sender here.
    Dropped,
    /// The filter has it, and may have sent it on: no error.
    Consumed,
}

/// A packet filter (`struct pfil_hook`).
pub trait Filter: Send + Sync {
    /// Looks at `m`, which is at `at` in `vnet`. A packet it passes must
    /// still begin with the header of its family.
    fn check(&self, vnet: &Arc<Vnet>, at: At, m: Packet) -> Verdict;
}

/// The filters at one point, in the order they are asked.
type Chain = Vec<Arc<dyn Filter>>;

/// A VNET's hooks.
pub struct Pfil {
    /// A bit for each point that has a filter (`head_nhooksin`).
    active: AtomicU8,
    /// Read inside the network epoch, replaced whole under `writers`.
    chains: [Published<Chain>; POINTS],
    writers: SpinLock<()>,
}

impl core::fmt::Debug for Pfil {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Pfil")
            .field("active", &self.active)
            .finish_non_exhaustive()
    }
}

impl Pfil {
    pub(crate) fn new() -> Self {
        Self {
            active: AtomicU8::new(0),
            chains: core::array::from_fn(|_| Published::new(Chain::new())),
            writers: SpinLock::new(()),
        }
    }

    /// Whether a filter is at `p` (`PFIL_HOOKED_IN`, `PFIL_HOOKED_OUT`):
    /// asked by every packet, and by each short cut that would pass the
    /// hooks by.
    #[must_use]
    pub fn hooked(&self, p: Point) -> bool {
        // Relaxed: a filter is in force for packets that start after it
        // was added, as on FreeBSD; `run` loads the chain itself.
        self.active.load(Ordering::Relaxed) & (1 << p as u8) != 0
    }

    /// Puts `f` at `p`, after those there (`pfil_link` with
    /// `PFIL_APPEND`).
    pub fn add(&self, p: Point, f: Arc<dyn Filter>) {
        self.change(p, |c| c.push(f));
    }

    /// Takes `f` away from `p`. A packet may still be in it, and the chain
    /// that held it is not yet dropped, until [`view::drain`] returns: its
    /// owner waits for that before it goes.
    pub fn remove(&self, p: Point, f: &Arc<dyn Filter>) {
        self.change(p, |c| c.retain(|x| !Arc::ptr_eq(x, f)));
    }

    fn change(&self, p: Point, edit: impl FnOnce(&mut Chain)) {
        let _writer = self.writers.lock();
        let chain = &self.chains[p as usize];
        let mut c = chain.get(&view::enter()).clone();
        edit(&mut c);
        let bit = 1u8 << p as u8;
        let some = !c.is_empty();
        chain.replace(c);
        // Relaxed: see `hooked`.
        if some {
            self.active.fetch_or(bit, Ordering::Relaxed);
        } else {
            self.active.fetch_and(!bit, Ordering::Relaxed);
        }
    }

    /// Shows `m` to each filter at `at` in turn (`pfil_mbuf_in`,
    /// `pfil_mbuf_out`, `pfil_mbuf_fwd`), until one does not pass it. One a
    /// filter has already sent another way is not shown again
    /// (`M_SKIP_FIREWALL`).
    pub fn run(&self, vnet: &Arc<Vnet>, at: At, mut m: Packet) -> Verdict {
        if m.hdr.flags & flags::SKIP_FIREWALL != 0 {
            return Verdict::Pass(m);
        }
        let section = view::enter();
        for f in self.chains[at.point as usize].get(&section) {
            match f.check(vnet, at, m) {
                Verdict::Pass(p) => m = p,
                other => return other,
            }
        }
        Verdict::Pass(m)
    }
}
