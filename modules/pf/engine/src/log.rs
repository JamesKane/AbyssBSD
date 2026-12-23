// SPDX-License-Identifier: BSD-2-Clause
//! What rules with `log` tell, on the `pflog` interfaces.
//!
//! Behavior reference: sys/netpfil/pf/if_pflog.c (`pflog_packet`), pf.c
//! (`pf_log_matches`).

use alloc::sync::Arc;

use net::pfil::{Ends, owner};

use crate::eval::Scene;
use crate::filter::{Change, change};
use crate::packet::{Described, Head, Reason};
use crate::rule::{INET, Rule, action};

/// `PF_LOG_ALL`, `PF_LOG_USER` and `PF_LOG_MATCHES`: what a rule that logs
/// (`PF_LOG`, 1) asks for besides.
pub(crate) mod asks {
    pub(crate) const ALL: u8 = 2;
    pub(crate) const USER: u8 = 4;
    pub(crate) const MATCHES: u8 = 0x10;
}

/// `PF_SYNPROXY_DROP`.
const TAKEN: u8 = 10;
/// `NO_PID`.
const NO_PID: u32 = 100_000;
/// `UID_MAX`: nobody's, or not known.
pub(crate) const NOBODY: u32 = u32::MAX;

/// What is told of a packet.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Note<'a> {
    pub(crate) action: u8,
    pub(crate) why: Reason,
    pub(crate) rule: &'a Rule,
    /// The rule that called its anchor, and what that is called.
    pub(crate) anchor: Option<&'a Arc<Rule>>,
    pub(crate) name: &'a [u8],
    /// Whose socket it is of.
    pub(crate) user: u32,
}

impl<'a> Note<'a> {
    /// That `rule` matched.
    pub(crate) fn of(rule: &'a Rule) -> Self {
        Self {
            action: rule.set.action,
            why: Reason::Match,
            rule,
            anchor: None,
            name: &[],
            user: NOBODY,
        }
    }

    /// The same, but what became of the packet: it passed, or did not, and
    /// why.
    pub(crate) fn end(self, why: Option<Reason>) -> Self {
        let action = match why {
            None => action::PASS,
            Some(Reason::SynProxy) => TAKEN,
            Some(_) => action::DROP,
        };
        Self {
            action,
            why: why.unwrap_or(Reason::Match),
            ..self
        }
    }

    /// `struct pfloghdr`.
    fn head(&self, on: &[u8], (family, out): (u8, bool)) -> [u8; 72] {
        let mut h = [0; 72];
        // Its length without what fills it up, by which readers know it.
        h[0] = 69;
        h[1] = family;
        h[2] = self.action;
        h[3] = self.why as u8;
        let mut name = |at: usize, name: &[u8]| {
            let n = name.len().min(15);
            h[at..at + n].copy_from_slice(&name[..n]);
        };
        name(4, on);
        name(20, self.name);
        let (nr, sub) = match self.anchor {
            Some(a) => (a.number, self.rule.number),
            None => (self.rule.number, u32::MAX),
        };
        let words = [
            nr.to_be_bytes(),
            sub.to_be_bytes(),
            self.user.to_ne_bytes(),
            NO_PID.to_ne_bytes(),
            self.rule.user.to_ne_bytes(),
            self.rule.port.to_ne_bytes(),
        ];
        for (to, w) in h[36..60].chunks_mut(4).zip(words) {
            to.copy_from_slice(&w);
        }
        h[60] = 1 + u8::from(out);
        h[64..68].copy_from_slice(&self.rule.set.ridentifier.to_be_bytes());
        h
    }

    /// Tells it of the packet at `at`, which goes `way`, as `by`, a rule that
    /// asks to log, says.
    pub(crate) fn tell(&self, at: &Scene<'_>, way: (u8, bool), by: &Rule) {
        self.tell_as(at, way, by, None);
    }

    /// The same, of the packet as `to` makes it.
    pub(crate) fn tell_as(
        &self,
        at: &Scene<'_>,
        way: (u8, bool),
        by: &Rule,
        to: Option<(&Described, &Change)>,
    ) {
        let (logs, unit) = (&at.vnet.logs, by.set.log_interface);
        let Some(packet) = at.packet.filter(|_| logs.is_read(unit)) else {
            return;
        };
        let head = self.head(at.on.names.name.as_bytes(), way);
        // On its way out it has no checksum yet.
        let bare = way == (INET, true);
        if !bare && to.is_none() {
            return logs.tell(unit, &head, packet);
        }
        // With no memory to change it, as it is.
        let Ok(mut m) = packet.copy() else {
            return logs.tell(unit, &head, packet);
        };
        if let Some((p, c)) = to {
            let _ = change(&mut m, p, c);
        }
        if bare {
            let _ = crate::scrub::sum4(&mut m);
        }
        logs.tell(unit, &head, &m);
    }

    /// `pf_log_matches`: tells it for each of the rules in `matched` that
    /// asks to hear of all that match after it.
    pub(crate) fn matches(&self, at: &Scene<'_>, way: (u8, bool), matched: &[&Arc<Rule>]) {
        // It told by itself.
        if self.rule.set.log & asks::MATCHES != 0 {
            return;
        }
        for by in matched {
            if by.set.log & asks::MATCHES != 0 {
                self.tell(at, way, by);
            }
        }
    }
}

/// `pf_socket_lookup`: whose socket `p` is of, here, if there is one.
pub(crate) fn owner_of(at: &Scene<'_>, p: &Described) -> Option<net::pfil::Owner> {
    let (tcp, ports) = match p.head {
        Head::Tcp { ports, .. } => (true, ports),
        Head::Udp { ports } => (false, ports),
        _ => return None,
    };
    let ([a, b], [x, y]) = ([p.src, p.dst], ports);
    let (addr, port) = if p.out {
        ([b, a], [y, x])
    } else {
        ([a, b], [x, y])
    };
    let e = Ends {
        tcp,
        v6: p.family != INET,
        addr,
        port,
    };
    owner(at.vnet, &e)
}

/// The same for the log of `rule`, if it asks for it.
pub(crate) fn user_of(at: &Scene<'_>, p: &Described, rule: &Rule) -> u32 {
    if rule.set.log & asks::USER == 0 {
        return NOBODY;
    }
    owner_of(at, p).map_or(NOBODY, |o| o.uid)
}
