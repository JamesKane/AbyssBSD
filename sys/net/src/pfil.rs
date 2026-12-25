// SPDX-License-Identifier: BSD-2-Clause
//! Packet filter hooks (docs/net/pf.md §2): the points on the packet path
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
    /// Ethernet frames in and out (`V_link_pfil_head`): the packet begins
    /// with the frame's header.
    Link = 4,
}

const POINTS: usize = 5;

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

/// What a filter answers a packet with, in place of the host it was for.
#[derive(Debug)]
pub enum Answer {
    Tcp(Segment),
    /// An ICMP or, with `v6`, ICMPv6 error about `m`.
    Error {
        m: Packet,
        ty: u8,
        code: u8,
        v6: bool,
        /// How long a packet may be, for the errors that say so.
        mtu: u32,
        /// It goes through the filter, as any that this host sends.
        filtered: bool,
    },
}

/// A bare TCP segment to send.
#[derive(Debug)]
pub struct Segment {
    pub v6: bool,
    /// An IPv4 address is the first four bytes.
    pub src: [u8; 16],
    pub dst: [u8; 16],
    pub ports: [u16; 2],
    pub seq: u32,
    pub ack: u32,
    pub flags: u8,
    pub window: u16,
    /// The largest segment it asks for, 0 for nothing said.
    pub size: u16,
    /// What a filter is to know it by, or 0.
    pub tag: u16,
    /// 0 for the system's.
    pub ttl: u8,
    pub fib: u16,
    /// The interface that says which link a link-local address is on.
    pub zone: u16,
    /// It passes the filter unasked.
    pub unfiltered: bool,
}

/// A packet that a filter sends on itself, its header whole and its last hop
/// counted.
#[derive(Debug)]
pub struct Onward {
    pub m: Packet,
    pub v6: bool,
    /// The interface it leaves by, and the router there, if it goes to one, as
    /// the route has it.
    pub ifindex: u16,
    pub router: Option<[u8; 16]>,
}

/// What the protocols do for a filter that answers.
#[derive(Clone, Copy, Debug)]
pub struct Answering {
    pub send: fn(&Arc<Vnet>, Answer),
    /// Whether the TCP segment at an offset and of a length in a packet, IPv6
    /// or not, has the checksum it should.
    pub whole: fn(&Packet, bool, usize, usize) -> bool,
    /// Whether one more error, ICMPv6's or not, may be sent now
    /// (`badport_bandlim`).
    pub may_tell: fn(&Arc<Vnet>, bool) -> bool,
    pub owner: fn(&Arc<Vnet>, &Ends) -> Option<Owner>,
    /// Sends a packet past the filters, cut if it is too long and may be.
    pub carry: fn(&Arc<Vnet>, Onward),
    /// An IPv4 packet in pieces that fit an interface, none if it may not be
    /// cut.
    pub cut: fn(&Arc<Vnet>, Packet, u16) -> Vec<Packet>,
}

/// Who made a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

/// A TCP or UDP packet's ends.
#[derive(Clone, Copy, Debug)]
pub struct Ends {
    pub tcp: bool,
    pub v6: bool,
    /// The other host's and this one's; an IPv4 address is the first four
    /// bytes, a port is in the host's order.
    pub addr: [[u8; 16]; 2],
    pub port: [u16; 2],
}

static ANSWERING: sync::Once<Answering> = sync::Once::new();

/// Sets what the protocols do, once.
pub fn set_answering(a: Answering) {
    let _ = ANSWERING.set(a);
}

/// Sends `a` from `vnet`. From a thread, not from a filter's check: the
/// packet it looks at may come from deep in a sender's calls.
pub fn answer(vnet: &Arc<Vnet>, a: Answer) {
    if let Some(f) = ANSWERING.get() {
        (f.send)(vnet, a);
    }
}

/// [`Answering::whole`].
#[must_use]
pub fn is_whole(m: &Packet, v6: bool, off: usize, len: usize) -> bool {
    ANSWERING.get().is_none_or(|f| (f.whole)(m, v6, off, len))
}

/// [`Answering::may_tell`].
#[must_use]
pub fn may_tell(vnet: &Arc<Vnet>, v6: bool) -> bool {
    ANSWERING.get().is_none_or(|f| (f.may_tell)(vnet, v6))
}

/// The user and the group whose socket a packet between `e` is of
/// (`pf_socket_lookup`).
#[must_use]
pub fn owner(vnet: &Arc<Vnet>, e: &Ends) -> Option<Owner> {
    ANSWERING.get().and_then(|f| (f.owner)(vnet, e))
}

/// [`Answering::carry`]: in place of the stack, whose the packet then no longer
/// is ([`Verdict::Consumed`]).
pub fn carry(vnet: &Arc<Vnet>, o: Onward) {
    if let Some(f) = ANSWERING.get() {
        (f.carry)(vnet, o);
    }
}

/// [`Answering::cut`].
pub(crate) fn cut(vnet: &Arc<Vnet>, m: Packet, ifindex: u16) -> Vec<Packet> {
    ANSWERING
        .get()
        .map_or_else(Vec::new, |f| (f.cut)(vnet, m, ifindex))
}

/// A packet filter (`struct pfil_hook`).
pub trait Filter: Send + Sync {
    /// Looks at `m`, which is at `at` in `vnet`. A packet it passes must
    /// still begin with the header of its family. All of it is in `section`
    /// of the network epoch.
    fn check(&self, vnet: &Arc<Vnet>, section: &view::Section, at: At, m: Packet) -> Verdict;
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
    pub fn run(&self, vnet: &Arc<Vnet>, at: At, m: Packet) -> Verdict {
        self.run_in((vnet, &view::enter()), at, m)
    }

    /// [`Self::run`], in a section of the network epoch.
    pub fn run_in(
        &self,
        (vnet, section): (&Arc<Vnet>, &view::Section),
        at: At,
        mut m: Packet,
    ) -> Verdict {
        if m.hdr.flags & flags::SKIP_FIREWALL != 0 {
            return Verdict::Pass(m);
        }
        for f in self.chains[at.point as usize].get(section) {
            match f.check(vnet, section, at, m) {
                Verdict::Pass(p) => m = p,
                other => return other,
            }
        }
        Verdict::Pass(m)
    }
}
