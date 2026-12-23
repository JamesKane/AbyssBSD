// SPDX-License-Identifier: BSD-2-Clause
//! Packets that a rule sends another way than the routes would: `route-to`,
//! `reply-to` and `dup-to`.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_route`, `pf_route6`).

use alloc::boxed::Box;
use alloc::sync::Arc;

use abi::net::iff;
use mbuf::{Packet, flags};
use net::Vnet;
use net::addr::from_v4;
use net::pfil::{Answer as Reply, At, Dir, Onward, Point, Verdict};
use net::view::{IfView, View};

use crate::Pf;
use crate::across::{Far, hops};
use crate::filter::{Given, count, too_big};
use crate::fragments::told_of;
use crate::packet::{Described, Inner, Reason};
use crate::rule::{INET, INET6, flag};
use crate::scrub::set_hops4;
use crate::states::{Acts, State};
use crate::wire::Name;

/// What a rule's `rt` is.
pub(crate) mod how {
    /// `PF_ROUTETO`, `PF_DUPTO`, `PF_REPLYTO`.
    pub(crate) const TO: u8 = 2;
    pub(crate) const COPY: u8 = 3;
    pub(crate) const REPLY: u8 = 4;
}

/// How often a packet may be sent another way before it is taken to go in
/// circles.
const TURNS: u8 = 4;

/// The way a connection goes (`rt`, `rt_kif`, `rt_addr` and `rt_af` of `struct
/// pf_rule_actions`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) how: u8,
    /// The router.
    pub(crate) addr: [u8; 16],
    pub(crate) family: u8,
    pub(crate) interface: Name<16>,
}

impl Route {
    /// The interface it is by.
    pub(crate) fn by<'v>(&self, v: &'v View) -> Option<&'v IfView> {
        let name = self.interface.bytes();
        let mut all = v.ifaces.iter();
        all.find(|i| i.names.name.as_bytes() == name)
    }

    /// The router as the stack has it.
    pub(crate) fn router(&self) -> [u8; 16] {
        let a = self.addr;
        if self.family == INET {
            return from_v4([a[0], a[1], a[2], a[3]]);
        }
        a
    }

    /// Whether it is for a packet that goes, or does not go, the way that the
    /// first of its connection does.
    fn is_for(&self, same_way: bool) -> bool {
        (self.how == how::REPLY) != same_way
    }
}

/// The packet that one across is about, if it is an ICMP error; what it becomes;
/// and whether both sides do.
pub(crate) type Across = (Option<Box<Inner>>, Far, bool);

/// What a packet that is about to go on is.
pub(crate) struct Going<'a> {
    pub(crate) p: Described,
    /// It came in, or was to go out, there.
    pub(crate) on: &'a IfView,
    /// It goes the way its rule is about.
    pub(crate) same_way: bool,
    pub(crate) acts: Acts,
    pub(crate) state: Option<Arc<State>>,
    /// If it goes on as a packet of the other IP version: that, or, with the
    /// first, an error about such a one; and whether the rules it leaves by
    /// need not be asked.
    pub(crate) far: Option<Across>,
}

/// What is left of a packet for its routes to decide.
pub(crate) enum Left {
    /// All.
    Whole(Packet),
    /// Nothing: it went, or was lost.
    Gone(Verdict),
}

impl Pf {
    /// Whether `m`, not yet translated, can go the way its rule says. If not,
    /// its sender is told.
    pub(crate) fn may_go(&self, v: &View, g: &Going<'_>, m: Packet) -> Left {
        let v6 = g.p.family == INET6;
        let Some(r) = g.acts.route.as_deref() else {
            return Left::Whole(m);
        };
        if r.how == how::COPY || !r.is_for(g.same_way) {
            return Left::Whole(m);
        }
        let Some(by) = r.by(v) else {
            return Left::Gone(Verdict::Dropped);
        };
        let tell = |m, (ty, code, mtu)| {
            self.answer(Reply::Error {
                m,
                ty,
                code,
                v6,
                mtu,
                filtered: false,
            });
        };
        if !g.p.out && hops(&m, g.p.family) <= 1 {
            // `ICMP6_TIME_EXCEEDED`, `ICMP_TIMXCEED`.
            tell(m, (if v6 { 3 } else { 11 }, 0, 0));
            return Left::Gone(Verdict::Dropped);
        }
        if let Some(why) = too_big(&m, &g.p, by) {
            told_of(m, why.2, |m| tell(m, why));
            return Left::Gone(Verdict::Consumed);
        }
        Left::Whole(m)
    }

    /// `pf_route`, `pf_route6`: sends `m`, translated by now, or a copy of it,
    /// the way its rule says.
    pub(crate) fn go(&self, vnet: &Arc<Vnet>, v: &View, g: &Going<'_>, mut m: Packet) -> Verdict {
        let Some(r) = g.acts.route.as_deref() else {
            return Verdict::Pass(m);
        };
        m.hdr.turns = m.hdr.turns.saturating_add(1);
        if m.hdr.turns > TURNS {
            return Verdict::Dropped;
        }
        let by = r.by(v);
        if r.how != how::COPY {
            if !r.is_for(g.same_way) {
                return Verdict::Pass(m);
            }
            let Some(by) = by else {
                return Verdict::Dropped;
            };
            if r.how == how::REPLY
                && let Some(s) = &g.state
                && s.rule.set.flags & flag::IF_BOUND != 0
            {
                // Which it is to be bound to is known only now.
                s.bind([&by.names.name, &g.on.names.name].map(|n| n.as_bytes()));
            }
            return self.send(vnet, g, r, by, m);
        }
        if m.hdr.copied {
            // Of one that goes on with the rest there is another already.
            let here = by.is_some_and(|by| by.index == g.on.index);
            return if here {
                Verdict::Pass(m)
            } else {
                Verdict::Dropped
            };
        }
        m.hdr.copied = true;
        if let Some(by) = by
            && (g.p.out || hops(&m, g.p.family) > 1)
            && let Ok(copy) = m.copy()
        {
            let _ = self.send(vnet, g, r, by, copy);
        }
        Verdict::Pass(m)
    }

    /// Sends `m` by interface `by` to `r`'s router.
    fn send(
        &self,
        vnet: &Arc<Vnet>,
        g: &Going<'_>,
        r: &Route,
        by: &IfView,
        mut m: Packet,
    ) -> Verdict {
        let v6 = g.p.family == INET6;
        if !g.p.out {
            let left = hops(&m, g.p.family).saturating_sub(1);
            let set = if v6 {
                m.data.copy_in(7, &[left])
            } else {
                set_hops4(&mut m, left)
            };
            if set.is_err() {
                self.reasons.add(Reason::Memory as usize);
                return Verdict::Dropped;
            }
            // Its own way through the filter ends here, so it begins the one
            // out.
            m.hdr.flags &= !(flags::BCAST | flags::MCAST);
            if r.how == how::COPY {
                count(by, (g.p.family, true, true), g.p.total);
            } else {
                let at = At {
                    point: if v6 { Point::Ip6 } else { Point::Ip },
                    dir: Dir::Forward,
                    ifindex: by.index,
                };
                let given = Given {
                    acts: g.acts.clone(),
                    remade: false,
                };
                m = match self.test_as(vnet, at, m, given) {
                    Verdict::Pass(m) => m,
                    other => return other,
                };
            }
        }
        if v6 && by.flags & iff::LOOPBACK != 0 {
            m.hdr.flags |= flags::SKIP_FIREWALL;
        }
        let onward = Onward {
            m,
            v6,
            ifindex: by.index,
            router: Some(r.router()),
        };
        net::pfil::carry(vnet, onward);
        Verdict::Consumed
    }
}
