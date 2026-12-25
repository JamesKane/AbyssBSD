// SPDX-License-Identifier: BSD-2-Clause
//! `netisr`: the queues a packet waits on between an interface's output
//! and a protocol's input where FreeBSD defers rather than dispatching
//! directly (a loopback interface's output, so a send never recurses into
//! a receive). Each VNET has its queues; the protocols register one
//! handler each, for every VNET.
//!
//! The kernel's `netisr` thread drains them: a queue going from empty to
//! not calls the kick hook, and the thread calls [`drain`] on each VNET
//! in turn until all are empty.
//!
//! What crosses an `epair` waits on queues of its own, longer ones, with a
//! thread of their own, as FreeBSD's `epair_task` has.
//!
//! Behavior reference: sys/net/netisr.c (`netisr_queue_src`,
//! `netisr_process_workstream_proto`, `net.isr.defaultqlimit`),
//! sys/net/if_epair.c (`epair_menq`, `epair_tx_start_deferred`).

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use mbuf::{NoBufs, Packet};
use sync::PreemptLock;

use crate::ifnet::Later6;
use crate::{Family, Vnet};

/// The protocols that take queued packets (`NETISR_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Proto {
    Ip = 0,
    Arp = 1,
    Ether = 2,
    Ipv6 = 3,
}

const PROTOS: usize = 4;

/// `net.isr.defaultqlimit`.
pub const QLIMIT: usize = 256;
/// `if_epair.c`'s `RXRSIZE`.
pub const EPAIR_QLIMIT: usize = 4096;

/// A protocol's input.
pub type Handler = fn(&Arc<Vnet>, Packet);

/// The protocols' inputs and the kick hook, each set once at start-up,
/// read without a lock on every packet.
static HANDLERS: [sync::Once<Handler>; PROTOS] = [const { sync::Once::new() }; PROTOS];
static KICK: sync::Once<fn()> = sync::Once::new();
static EPAIR_KICK: sync::Once<fn()> = sync::Once::new();

/// Registers `proto`'s input (`netisr_register`); a second registration
/// is ignored.
pub fn register(proto: Proto, h: Handler) {
    let _ = HANDLERS[proto as usize].set(h);
}

/// Sets what is called when a queue gets work (once).
pub fn set_kick(f: fn()) {
    let _ = KICK.set(f);
}

/// Sets what is called when an `epair`'s queue gets work, if not the same.
pub fn set_epair_kick(f: fn()) {
    let _ = EPAIR_KICK.set(f);
}

fn handler(proto: Proto) -> Option<Handler> {
    HANDLERS[proto as usize].get().copied()
}

/// A VNET's queued packets, and how many each protocol has
/// (`nw_len`).
#[derive(Debug)]
struct Waiting {
    q: VecDeque<(Proto, Packet)>,
    /// Messages that whose thread made them had no stack left to send.
    out: Vec<Later6>,
    /// Packets for tunnels, with the index of each one's interface and the
    /// family, for the same reason.
    deep: Vec<(u16, Option<Family>, Packet)>,
    len: [usize; PROTOS],
    /// The last batch's emptied queue, the next one's room.
    spare: VecDeque<(Proto, Packet)>,
}

/// A VNET's queues (`struct netisr_workstream`'s, one per protocol).
#[derive(Debug)]
pub struct Queues {
    /// `nws_mtx`, a default mutex (`MTX_DEF`): it holds off preemption,
    /// not interrupts, as no interrupt handler queues here.
    q: PreemptLock<Waiting>,
    /// The most that wait for one protocol.
    limit: usize,
    /// Queued, handled, and dropped for a full queue or no handler
    /// (`nw_queued`, `nw_handled`, `nw_qdrops`).
    pub queued: AtomicU64,
    pub handled: AtomicU64,
    pub qdrops: AtomicU64,
}

impl Default for Queues {
    fn default() -> Self {
        Self::new(QLIMIT)
    }
}

impl Queues {
    #[must_use]
    pub const fn new(limit: usize) -> Self {
        Self {
            limit,
            q: PreemptLock::new(Waiting {
                q: VecDeque::new(),
                out: Vec::new(),
                deep: Vec::new(),
                len: [0; PROTOS],
                spare: VecDeque::new(),
            }),
            queued: AtomicU64::new(0),
            handled: AtomicU64::new(0),
            qdrops: AtomicU64::new(0),
        }
    }

    /// Queues `m` for `proto` (`netisr_queue`).
    ///
    /// # Errors
    ///
    /// The packet back when the queue is full (`ENOBUFS`).
    pub fn queue(&self, proto: Proto, m: Packet) -> Result<(), Packet> {
        let was_empty = {
            let mut w = self.q.lock();
            if w.len[proto as usize] >= self.limit {
                self.qdrops.fetch_add(1, Ordering::Relaxed);
                return Err(m);
            }
            w.q.push_back((proto, m));
            w.len[proto as usize] += 1;
            w.q.len() == 1
        };
        self.queued.fetch_add(1, Ordering::Relaxed);
        // The hook only signals the thread: a caller may hold a socket's
        // lock (a TCP segment on its way out), under which the packet
        // must not come back in.
        if was_empty {
            self.kick();
        }
        Ok(())
    }

    /// Leaves `l` for the thread to send.
    pub(crate) fn leave(&self, l: Later6) {
        let mut w = self.q.lock();
        if w.out.len() >= QLIMIT {
            drop(w);
            self.qdrops.fetch_add(1, Ordering::Relaxed);
            return;
        }
        w.out.push(l);
        drop(w);
        self.kick();
    }

    /// Leaves packet `m` of `family` for the thread to send by interface
    /// `index`.
    ///
    /// # Errors
    ///
    /// `NoBufs` when too many wait.
    pub fn leave_deep(&self, index: u16, family: Option<Family>, m: Packet) -> Result<(), NoBufs> {
        {
            let mut w = self.q.lock();
            if w.deep.len() >= QLIMIT {
                self.qdrops.fetch_add(1, Ordering::Relaxed);
                return Err(NoBufs);
            }
            w.deep.push((index, family, m));
        }
        self.kick();
        Ok(())
    }

    fn kick(&self) {
        let own = if self.limit == EPAIR_QLIMIT {
            EPAIR_KICK.get()
        } else {
            None
        };
        if let Some(k) = own.or_else(|| KICK.get()) {
            k();
        }
    }

    /// Everything waiting, taken at once.
    fn take(&self) -> VecDeque<(Proto, Packet)> {
        let mut w = self.q.lock();
        w.len = [0; PROTOS];
        let spare = core::mem::take(&mut w.spare);
        core::mem::replace(&mut w.q, spare)
    }

    /// A drained batch's room, back for the next one (the queue keeps its
    /// size, as `m_nextpkt` lists need no room at all).
    fn give_back(&self, b: VecDeque<(Proto, Packet)>) {
        debug_assert!(b.is_empty());
        let mut w = self.q.lock();
        if w.spare.capacity() < b.capacity() {
            w.spare = b;
        }
    }

    /// Packets waiting.
    #[must_use]
    pub fn len(&self) -> usize {
        self.q.lock().q.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        let w = self.q.lock();
        w.q.is_empty() && w.out.is_empty() && w.deep.is_empty()
    }
}

/// Hands `m` to `proto`'s input now (`netisr_dispatch` with the direct
/// policy, as Ethernet input does).
pub fn dispatch(vnet: &Arc<Vnet>, proto: Proto, m: Packet) {
    match handler(proto) {
        Some(h) => {
            h(vnet, m);
            vnet.netisr.handled.fetch_add(1, Ordering::Relaxed);
        }
        None => {
            vnet.netisr.qdrops.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Hands on what waits in either kind of `vnet`'s queues ([`drain_from`]).
pub fn drain(vnet: &Arc<Vnet>) -> usize {
    drain_from(vnet, &vnet.netisr) + drain_from(vnet, &vnet.epairs)
}

/// Hands what was queued in `vnet`'s `queues` when it was called to its protocol,
/// in order; returns how many packets there were. What the handlers
/// queue meanwhile waits for the next call, as
/// `netisr_process_workstream_proto` takes a snapshot of its queue: a
/// VNET whose input keeps queueing more (a loopback flood) cannot starve
/// the others.
pub fn drain_from(vnet: &Arc<Vnet>, queues: &Queues) -> usize {
    let mut batch = queues.take();
    let n = batch.len();
    for (proto, m) in batch.drain(..) {
        match handler(proto) {
            Some(h) => {
                h(vnet, m);
                queues.handled.fetch_add(1, Ordering::Relaxed);
            }
            None => {
                queues.qdrops.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    queues.give_back(batch);
    let (out, deep) = {
        let mut w = queues.q.lock();
        (core::mem::take(&mut w.out), core::mem::take(&mut w.deep))
    };
    let n = n + deep.len();
    for (index, family, m) in deep {
        let link = {
            let section = crate::view::enter();
            let i = vnet.net.view(&section).by_index(index);
            i.and_then(|i| i.link.0.clone())
        };
        if let Some(l) = link {
            // It counts what it cannot send.
            let _ = l.transmit(vnet, index, family, m);
        }
    }
    if let Some(h) = crate::in6_hooks() {
        for l in out {
            (h.send)(vnet, l);
        }
    }
    n
}
