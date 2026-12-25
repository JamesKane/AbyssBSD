// SPDX-License-Identifier: BSD-2-Clause
//! The Link Aggregation Control Protocol (IEEE 802.3ad), by which a `lagg`
//! and what is at the other end agree which ports go together
//! (docs/net/interfaces.md §4).
//!
//! [`Lacp`] is the protocol alone: it is told of time, of its ports' links
//! and of what they receive, and leaves what is to be done in an [`Out`].
//! [`crate::lagg`] does it.
//!
//! Behavior reference: sys/net/ieee8023ad_lacp.c, sys/net/ieee8023ad_lacp.h.

use alloc::vec::Vec;

use abi::lagg::{LacpOpreq, flag};

/// Where the protocol's frames go: the slow protocols' group.
pub(crate) const GROUP: [u8; 6] = [0x01, 0x80, 0xc2, 0, 0, 2];
/// `ETHERTYPE_SLOW`.
pub(crate) const ETHERTYPE: u16 = 0x8809;
/// A frame's length: `struct lacpdu` and `struct markerdu` have the same.
pub(crate) const FRAME_LEN: usize = 124;

const SECOND: u64 = 1_000_000_000;
/// `LACP_SYSTEM_PRIO` and `LACP_PORT_PRIO`.
const PRIO: u16 = 0x8000;
/// `LACP_MAX_PORTS`: of one aggregator.
const MAX_PORTS: usize = 32;
/// `LACP_TRANSIT_DELAY`.
const TRANSIT_DELAY: u64 = 3 * SECOND;

/// In seconds, as the machine ticks.
const FAST_PERIODIC: u32 = 1;
const SLOW_PERIODIC: u32 = 30;
const SHORT_TIMEOUT: u32 = 3 * FAST_PERIODIC;
const LONG_TIMEOUT: u32 = 3 * SLOW_PERIODIC;
const AGGREGATE_WAIT: u32 = 2;

/// `LACP_STATE_*`.
mod state {
    pub(super) const ACTIVITY: u8 = 1;
    pub(super) const TIMEOUT: u8 = 1 << 1;
    pub(super) const AGGREGATION: u8 = 1 << 2;
    pub(super) const SYNC: u8 = 1 << 3;
    pub(super) const COLLECTING: u8 = 1 << 4;
    pub(super) const DISTRIBUTING: u8 = 1 << 5;
    pub(super) const DEFAULTED: u8 = 1 << 6;
    pub(super) const EXPIRED: u8 = 1 << 7;
}

/// Offsets in a frame, and the types and lengths there.
mod wire {
    pub(super) const SUBTYPE: usize = 14;
    pub(super) const LACP: u8 = 1;
    pub(super) const MARKER: u8 = 2;
    /// The three parts of a LACP frame and its end: each is its type, its
    /// length with these two bytes, and what it says.
    pub(super) const ACTOR: usize = 16;
    pub(super) const PARTNER: usize = 36;
    pub(super) const COLLECTOR: usize = 56;
    pub(super) const TERM: usize = 72;
    pub(super) const PEER_LEN: u8 = 20;
    pub(super) const COLLECTOR_LEN: u8 = 16;
    /// A marker frame's one part, and its end.
    pub(super) const INFO: usize = 16;
    pub(super) const INFO_LEN: u8 = 16;
    pub(super) const INFO_TERM: usize = 32;
    pub(super) const MARKER_INFO: u8 = 1;
    pub(super) const MARKER_RESPONSE: u8 = 2;
}

/// Who is at one end of a port (`struct lacp_peerinfo`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Peer {
    prio: u16,
    mac: [u8; 6],
    key: u16,
    port_prio: u16,
    portno: u16,
    state: u8,
}

/// `lacp_partner_admin_strict`: a partner that says nothing.
const SILENT: Peer = Peer {
    prio: 0xffff,
    mac: [0; 6],
    key: 0,
    port_prio: 0xffff,
    portno: 0,
    state: 0,
};
/// `lacp_partner_admin_optimistic`: it is taken to agree.
const AGREEING: Peer = Peer {
    state: state::SYNC | state::AGGREGATION | state::COLLECTING | state::DISTRIBUTING,
    ..SILENT
};

impl Peer {
    /// `lacp_compare_peerinfo`: all but the state.
    fn is(&self, o: &Self) -> bool {
        let who = |p: &Self| (p.prio, p.mac, p.key, p.port_prio, p.portno);
        who(self) == who(o)
    }

    /// `lacp_peerinfo_is_compatible`: the same system and key.
    fn goes_with(&self, o: &Self) -> bool {
        (self.prio, self.mac, self.key) == (o.prio, o.mac, o.key)
    }

    /// `lacp_fill_aggregator_id_peer`.
    fn group(&self, state: u8) -> Self {
        Self {
            port_prio: 0,
            portno: 0,
            state,
            ..*self
        }
    }

    fn has(&self, s: u8) -> bool {
        self.state & s != 0
    }

    fn put(&self, b: &mut [u8]) {
        b[..2].copy_from_slice(&self.prio.to_be_bytes());
        b[2..8].copy_from_slice(&self.mac);
        b[8..10].copy_from_slice(&self.key.to_be_bytes());
        b[10..12].copy_from_slice(&self.port_prio.to_be_bytes());
        b[12..14].copy_from_slice(&self.portno.to_be_bytes());
        b[14] = self.state;
    }

    fn get(b: &[u8]) -> Self {
        let two = |at: usize| u16::from_be_bytes([b[at], b[at + 1]]);
        Self {
            prio: two(0),
            mac: [b[2], b[3], b[4], b[5], b[6], b[7]],
            key: two(8),
            port_prio: two(10),
            portno: two(12),
            state: b[14],
        }
    }
}

fn opreq(actor: &Peer, partner: &Peer) -> LacpOpreq {
    LacpOpreq {
        actor_prio: actor.prio,
        actor_mac: actor.mac,
        actor_key: actor.key,
        actor_portprio: actor.port_prio,
        actor_portno: actor.portno,
        actor_state: actor.state,
        _pad0: 0,
        partner_prio: partner.prio,
        partner_mac: partner.mac,
        partner_key: partner.key,
        partner_portprio: partner.port_prio,
        partner_portno: partner.portno,
        partner_state: partner.state,
        _pad1: 0,
    }
}

/// How far a port has come to be used (`enum lacp_mux_state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mux {
    Detached,
    Waiting,
    Attached,
    Collecting,
    Distributing,
}

/// A port as it is added.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewPort {
    pub(crate) id: u32,
    /// Its interface's index and unit, and the address it had of its own.
    pub(crate) index: u16,
    pub(crate) unit: i32,
    pub(crate) lladdr: [u8; 6],
}

/// What a port's interface says of its link.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Line {
    /// An Ethernet link that is up and goes both ways at once.
    pub(crate) is_usable: bool,
    /// The speeds of its media and its interface.
    pub(crate) media: u64,
    pub(crate) baudrate: u64,
}

#[derive(Clone, Debug)]
struct Port {
    new: NewPort,
    actor: Peer,
    partner: Peer,
    /// The last marker sent (`struct lacp_markerinfo`).
    marker: [u8; 14],
    /// When the partner was last heard.
    heard: u64,
    /// When the second began in which `sent` frames went out.
    window: Option<u64>,
    sent: u32,
    mux: Mux,
    is_selected: bool,
    /// `LACP_PORT_NTT`: something is to be told.
    tell: bool,
    /// `LACP_PORT_MARK`: its marker is not back yet.
    marked: bool,
    media: u64,
    /// `LACP_TIMER_*`, in ticks; 0 is not running.
    current_while: u32,
    periodic: u32,
    wait_while: u32,
    aggregator: Option<u32>,
}

/// Ports that go together (`struct lacp_aggregator`). It is there while a
/// port has selected it.
#[derive(Clone, Debug)]
struct Aggregator {
    id: u32,
    /// Those that are sent out of, the last one first.
    ports: Vec<u32>,
    actor: Peer,
    partner: Peer,
}

/// What a frame is, for [`Lacp::failed`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    State,
    Marker,
    Response,
}

#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub(crate) port: u32,
    pub(crate) kind: Kind,
    pub(crate) data: [u8; FRAME_LEN],
}

/// What is to be done.
#[derive(Clone, Debug, Default)]
pub(crate) struct Out {
    pub(crate) send: Vec<Frame>,
    /// [`Lacp::link`] may say something else than before.
    pub(crate) link: bool,
    /// Ports that stopped distributing of themselves.
    pub(crate) flapped: Vec<u32>,
}

/// What the packet paths are to know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// Nothing is sent before then, so that what went out by another port
    /// arrives first (`lsc_suppress_distributing`).
    pub(crate) quiet_until: u64,
    /// The ports to send out of, by their interfaces' indexes.
    pub(crate) sends: Vec<u32>,
    pub(crate) receives: Vec<u32>,
}

/// A `lagg`'s side of the protocol (`struct lacp_softc`).
#[derive(Clone, Debug)]
pub(crate) struct Lacp {
    /// The last one first.
    ports: Vec<Port>,
    aggregators: Vec<Aggregator>,
    next: u32,
    active: Option<u32>,
    quiet_until: u64,
    /// A partner that says nothing has not agreed (`lsc_strict_mode`).
    pub(crate) strict: bool,
    pub(crate) fast: bool,
    /// Frames are dropped (`lsc_debug`), of the port of unit 0 as in FreeBSD,
    /// where the setting is a mask of units that is only ever 1.
    pub(crate) rx_test: bool,
    pub(crate) tx_test: bool,
    out: Out,
}

impl Lacp {
    /// `lacp_attach`.
    pub(crate) fn new(strict: bool) -> Self {
        Self {
            ports: Vec::new(),
            aggregators: Vec::new(),
            next: 0,
            active: None,
            quiet_until: 0,
            strict,
            fast: false,
            rx_test: false,
            tx_test: false,
            out: Out::default(),
        }
    }

    pub(crate) fn take(&mut self) -> Out {
        core::mem::take(&mut self.out)
    }

    fn at(&self, id: u32) -> Option<usize> {
        self.ports.iter().position(|p| p.new.id == id)
    }

    fn aggregator(&self, id: Option<u32>) -> Option<&Aggregator> {
        self.aggregators.iter().find(|a| Some(a.id) == id)
    }

    pub(crate) fn has(&self, id: u32) -> bool {
        self.at(id).is_some()
    }

    pub(crate) fn seen(&self) -> Seen {
        let active = self.aggregator(self.active);
        let mut sends = active.map_or(Vec::new(), |a| a.ports.clone());
        sends.sort_unstable_by_key(|id| self.at(*id).map(|i| self.ports[i].new.index));
        let on = |p: &&Port| {
            self.active.is_some() && p.aggregator == self.active && p.actor.has(state::COLLECTING)
        };
        Seen {
            quiet_until: self.quiet_until,
            sends,
            receives: self.ports.iter().filter(on).map(|p| p.new.id).collect(),
        }
    }

    /// How many ports are sent out of (`sc_active`), and their speed
    /// together.
    pub(crate) fn link(&self) -> (usize, u64) {
        let a = self.aggregator(self.active);
        a.map_or((0, 0), |a| (a.ports.len(), self.bandwidth(a)))
    }

    /// `lacp_req`: who the ports in use are of.
    pub(crate) fn about(&self) -> LacpOpreq {
        let a = self.aggregator(self.active);
        a.map_or(LacpOpreq::default(), |a| opreq(&a.actor, &a.partner))
    }

    /// `lacp_portreq` of port `id`, and its `LAGG_PORT_*`.
    pub(crate) fn about_port(&self, id: u32) -> Option<(u32, LacpOpreq)> {
        let p = &self.ports[self.at(id)?];
        let mut flags = 0;
        if self.active.is_some() && p.aggregator == self.active {
            flags |= flag::ACTIVE;
        }
        if p.actor.has(state::COLLECTING) {
            flags |= flag::COLLECTING;
        }
        if p.actor.has(state::DISTRIBUTING) {
            flags |= flag::DISTRIBUTING;
        }
        Some((flags, opreq(&p.actor, &p.partner)))
    }

    /// `lacp_port_create`, for the system that `mac` names. Its link is told
    /// of next.
    pub(crate) fn add(&mut self, new: NewPort, mac: [u8; 6]) {
        let mut marker = [0; 14];
        marker[..2].copy_from_slice(&new.index.to_be_bytes());
        marker[2..8].copy_from_slice(&mac);
        let mut p = Port {
            new,
            actor: Peer {
                prio: PRIO,
                mac,
                key: 0,
                port_prio: PRIO,
                portno: new.index,
                // FreeBSD forgets the short timeout for a port that comes
                // after it was asked for.
                state: state::ACTIVITY | if self.fast { state::TIMEOUT } else { 0 },
            },
            partner: Peer::default(),
            marker,
            heard: 0,
            window: None,
            sent: 0,
            mux: Mux::Detached,
            is_selected: false,
            tell: false,
            marked: false,
            media: 0,
            current_while: 0,
            periodic: 0,
            wait_while: 0,
            aggregator: None,
        };
        p.set_expired();
        self.ports.insert(0, p);
    }

    /// `lacp_port_destroy`.
    pub(crate) fn remove(&mut self, id: u32, now: u64) {
        let Some(i) = self.at(id) else {
            return;
        };
        self.stop_sending(i, now);
        self.ports.remove(i);
        self.drop_unused();
    }

    /// `lagg_lacp_lladdr`, its first half: no port is left.
    pub(crate) fn clear(&mut self, now: u64) {
        while let Some(id) = self.ports.first().map(|p| p.new.id) {
            self.remove(id, now);
        }
    }

    /// `lacp_linkstate` of port `id`, of the `lagg` with interface index
    /// `lagg`.
    pub(crate) fn line(&mut self, id: u32, line: Line, lagg: u16, now: u64) {
        let Some(i) = self.at(id) else {
            return;
        };
        let was = (self.ports[i].actor.state, self.ports[i].actor.key);
        self.ports[i].media = line.media;
        if line.is_usable {
            self.ports[i].actor.state |= state::AGGREGATION;
        } else {
            // `lacp_port_disable`.
            self.set_mux(i, Mux::Detached, now);
            let strict = self.strict;
            let p = &mut self.ports[i];
            p.actor.state &= !state::AGGREGATION;
            p.is_selected = false;
            p.record_default(strict);
            p.partner.state &= !state::AGGREGATION;
            p.actor.state &= !state::EXPIRED;
        }
        let p = &mut self.ports[i];
        p.actor.key = compose_key(p, line, lagg);
        if (p.actor.state, p.actor.key) != was {
            p.is_selected = false;
        }
    }

    /// `LAGG_OPT_LACP_FAST_TIMO`: the partner is to say something every
    /// second.
    pub(crate) fn set_fast(&mut self, on: bool) {
        self.fast = on;
        for p in &mut self.ports {
            p.actor.state &= !state::TIMEOUT;
            if on {
                p.actor.state |= state::TIMEOUT;
            }
        }
    }

    /// `lacp_tick`: call once a second.
    pub(crate) fn tick(&mut self, now: u64) {
        for i in 0..self.ports.len() {
            if !self.ports[i].actor.has(state::AGGREGATION) {
                continue;
            }
            let strict = self.strict;
            self.ports[i].run_timers(strict, now);
            self.select(i);
            self.run_mux(i, now);
            self.tell(i, now);
            self.ports[i].schedule();
        }
    }

    /// Frame `b` that port `id` received (`lacp_input`). Whether it was one
    /// of the protocol's.
    pub(crate) fn input(&mut self, id: u32, b: &[u8], now: u64) -> bool {
        let is_lacp = match b.get(wire::SUBTYPE) {
            Some(&wire::LACP) => true,
            Some(&wire::MARKER) => false,
            // Too short a one is dropped.
            s => return s.is_none(),
        };
        let (Some(i), Ok(b)) = (self.at(id), <&[u8; FRAME_LEN]>::try_from(b)) else {
            return true;
        };
        if b[..6] != GROUP {
            return true;
        }
        if is_lacp {
            self.heard(i, b, now);
        } else {
            self.marker(i, b);
        }
        true
    }

    /// `lacp_pdu_input` and `lacp_sm_rx`.
    fn heard(&mut self, i: usize, b: &[u8; FRAME_LEN], now: u64) {
        // The types are not looked at, for revisions to come.
        let is_whole = b[wire::ACTOR + 1] == wire::PEER_LEN
            && b[wire::PARTNER + 1] == wire::PEER_LEN
            && b[wire::COLLECTOR + 1] == wire::COLLECTOR_LEN
            && b[wire::TERM + 1] == 0;
        let actor = Peer::get(&b[wire::ACTOR + 2..]);
        let partner = Peer::get(&b[wire::PARTNER + 2..]);
        let strict = self.strict;
        let p = &mut self.ports[i];
        if !is_whole
            || self.rx_test && p.new.unit == 0
            || !p.actor.has(state::AGGREGATION)
            // Its own, back again.
            || (actor.prio, actor.mac) == (p.actor.prio, p.actor.mac)
        {
            return;
        }
        p.heard = now;
        p.update_selected(&actor);
        // `lacp_sm_rx_update_ntt`: it has us wrong.
        let mask = state::ACTIVITY | state::SYNC | state::AGGREGATION;
        if !p.actor.is(&partner) || (p.actor.state ^ partner.state) & mask != 0 {
            p.tell = true;
        }
        p.record(&actor, &partner, strict);
        p.current_while = if p.actor.has(state::TIMEOUT) {
            SHORT_TIMEOUT
        } else {
            LONG_TIMEOUT
        };
        p.actor.state &= !state::EXPIRED;
        // Not only at the next tick.
        self.tell(i, now);
    }

    /// `lacp_marker_input`.
    fn marker(&mut self, i: usize, b: &[u8; FRAME_LEN]) {
        let ty = b[wire::INFO];
        let is_whole = b[wire::SUBTYPE + 1] == 1
            && b[wire::INFO + 1] == wire::INFO_LEN
            && b[wire::INFO_TERM..wire::INFO_TERM + 2] == [0, 0];
        if !is_whole {
            return;
        }
        let p = &mut self.ports[i];
        match ty {
            wire::MARKER_INFO => {
                let mut data = *b;
                data[wire::INFO] = wire::MARKER_RESPONSE;
                data[6..12].copy_from_slice(&p.new.lladdr);
                self.out.send.push(Frame {
                    port: p.new.id,
                    kind: Kind::Response,
                    data,
                });
            }
            wire::MARKER_RESPONSE if b[wire::INFO + 2..wire::INFO_TERM] == p.marker => {
                p.marked = false;
                if self.ports.iter().all(|p| !p.marked) {
                    // All that was on its way has arrived.
                    self.quiet_until = 0;
                }
            }
            _ => {}
        }
    }

    /// Frame `kind` did not go out of port `id`.
    pub(crate) fn failed(&mut self, id: u32, kind: Kind) {
        if let Some(i) = self.at(id) {
            match kind {
                Kind::State => self.ports[i].tell = true,
                Kind::Marker => self.ports[i].marked = false,
                Kind::Response => {}
            }
        }
    }

    /// `lacp_sm_tx`: tells the partner how things are, three times a second
    /// at most.
    fn tell(&mut self, i: usize, now: u64) {
        let dropped = self.tx_test && self.ports[i].new.unit == 0;
        let p = &mut self.ports[i];
        if !p.actor.has(state::AGGREGATION)
            || !p.actor.has(state::ACTIVITY) && !p.partner.has(state::ACTIVITY)
        {
            p.tell = false;
        }
        if !p.tell {
            return;
        }
        // `ppsratecheck`.
        if p.window.is_none_or(|w| now.saturating_sub(w) >= SECOND) {
            p.window = Some(now);
            p.sent = 0;
        }
        p.sent += 1;
        if p.sent > 3 {
            return;
        }
        p.tell = false;
        if dropped {
            return;
        }
        let mut data = p.frame(wire::LACP);
        data[wire::ACTOR] = 1;
        data[wire::ACTOR + 1] = wire::PEER_LEN;
        p.actor.put(&mut data[wire::ACTOR + 2..]);
        data[wire::PARTNER] = 2;
        data[wire::PARTNER + 1] = wire::PEER_LEN;
        p.partner.put(&mut data[wire::PARTNER + 2..]);
        data[wire::COLLECTOR] = 3;
        data[wire::COLLECTOR + 1] = wire::COLLECTOR_LEN;
        self.out.send.push(Frame {
            port: p.new.id,
            kind: Kind::State,
            data,
        });
    }

    /// `lacp_suppress_distributing`: nothing is sent until a marker is back
    /// from each port, or for as long as one may take.
    fn be_quiet(&mut self, now: u64) {
        self.quiet_until = now.saturating_add(TRANSIT_DELAY);
        for p in &mut self.ports {
            p.marked = true;
            let n = u32::from_be_bytes([p.marker[8], p.marker[9], p.marker[10], p.marker[11]]);
            p.marker[8..12].copy_from_slice(&n.wrapping_add(1).to_be_bytes());
            let mut data = p.frame(wire::MARKER);
            data[wire::INFO] = wire::MARKER_INFO;
            data[wire::INFO + 1] = wire::INFO_LEN;
            data[wire::INFO + 2..wire::INFO_TERM].copy_from_slice(&p.marker);
            self.out.send.push(Frame {
                port: p.new.id,
                kind: Kind::Marker,
                data,
            });
        }
    }

    /// `lacp_select`: port `i` joins an aggregator, a new one if need be,
    /// once its partner was heard.
    fn select(&mut self, i: usize) {
        let p = &self.ports[i];
        if p.aggregator.is_some() || p.actor.has(state::DEFAULTED) {
            return;
        }
        let both = p.actor.has(state::AGGREGATION) && p.partner.has(state::AGGREGATION);
        // `lacp_aggregator_is_compatible`.
        let found = self.aggregators.iter().find(|a| {
            both && a.actor.has(state::AGGREGATION)
                && a.partner.goes_with(&p.partner)
                && a.actor.goes_with(&p.actor)
        });
        let id = if let Some(a) = found {
            let of = |p: &&Port| p.aggregator == Some(a.id);
            if self.ports.iter().filter(of).count() >= MAX_PORTS {
                return;
            }
            a.id
        } else {
            let id = self.next;
            self.next = id.wrapping_add(1);
            self.aggregators.push(Aggregator {
                id,
                ports: Vec::new(),
                actor: p.actor.group(p.actor.state & state::AGGREGATION),
                partner: p.partner.group(0),
            });
            id
        };
        self.ports[i].aggregator = Some(id);
        self.ports[i].is_selected = true;
    }

    /// Aggregators no port has selected go (`lacp_aggregator_delref`).
    fn drop_unused(&mut self) {
        let ports = &self.ports;
        self.aggregators
            .retain(|a| ports.iter().any(|p| p.aggregator == Some(a.id)));
    }

    /// `lacp_sm_mux`.
    fn run_mux(&mut self, i: usize, now: u64) {
        loop {
            let p = &self.ports[i];
            let selected = p.is_selected;
            let sync = p.partner.has(state::SYNC);
            let collecting = p.partner.has(state::COLLECTING);
            // `la_pending`: it waits for others that may join.
            let pending = self
                .ports
                .iter()
                .any(|o| o.wait_while > 0 && o.aggregator == p.aggregator);
            let to = match p.mux {
                Mux::Detached if selected => Mux::Waiting,
                Mux::Waiting if !selected => Mux::Detached,
                Mux::Waiting if !pending => Mux::Attached,
                Mux::Attached if !selected => Mux::Detached,
                Mux::Attached if sync => Mux::Collecting,
                Mux::Collecting if !selected || !sync => Mux::Attached,
                Mux::Collecting if collecting => Mux::Distributing,
                Mux::Distributing if !selected || !sync || !collecting => {
                    self.out.flapped.push(p.new.id);
                    Mux::Collecting
                }
                _ => return,
            };
            self.set_mux(i, to, now);
        }
    }

    /// `lacp_set_mux`.
    fn set_mux(&mut self, i: usize, to: Mux, now: u64) {
        if self.ports[i].mux == to {
            return;
        }
        match to {
            Mux::Detached => {
                self.stop_sending(i, now);
                let p = &mut self.ports[i];
                p.actor.state &= !(state::SYNC | state::COLLECTING);
                p.tell = true;
                p.wait_while = 0;
                p.aggregator = None;
                self.drop_unused();
            }
            Mux::Waiting => self.ports[i].wait_while = AGGREGATE_WAIT,
            Mux::Attached => {
                let p = &mut self.ports[i];
                p.actor.state |= state::SYNC;
                p.actor.state &= !state::COLLECTING;
                p.tell = true;
            }
            Mux::Collecting => {
                self.ports[i].actor.state |= state::COLLECTING;
                self.stop_sending(i, now);
                self.ports[i].tell = true;
            }
            Mux::Distributing => self.start_sending(i, now),
        }
        self.ports[i].mux = to;
    }

    /// `lacp_disable_distributing`.
    fn stop_sending(&mut self, i: usize, now: u64) {
        let p = &mut self.ports[i];
        let (id, on) = (p.new.id, p.aggregator);
        if on.is_none() || !p.actor.has(state::DISTRIBUTING) {
            return;
        }
        p.actor.state &= !state::DISTRIBUTING;
        for a in self.aggregators.iter_mut().filter(|a| Some(a.id) == on) {
            a.ports.retain(|x| *x != id);
        }
        if self.active == on {
            self.be_quiet(now);
            self.choose_active(now);
        }
        self.out.link = true;
    }

    /// `lacp_enable_distributing`.
    fn start_sending(&mut self, i: usize, now: u64) {
        let p = &mut self.ports[i];
        let (id, on) = (p.new.id, p.aggregator);
        if on.is_none() || p.actor.has(state::DISTRIBUTING) {
            return;
        }
        p.actor.state |= state::DISTRIBUTING;
        for a in self.aggregators.iter_mut().filter(|a| Some(a.id) == on) {
            a.ports.insert(0, id);
        }
        if self.active == on {
            self.be_quiet(now);
        } else {
            self.choose_active(now);
        }
        self.out.link = true;
    }

    /// `lacp_aggregator_bandwidth`.
    fn bandwidth(&self, a: &Aggregator) -> u64 {
        let first = a.ports.first().and_then(|id| self.at(*id));
        let speed = first.map_or(0, |i| self.ports[i].media);
        speed.saturating_mul(a.ports.len() as u64)
    }

    /// `lacp_select_active_aggregator`: the one whose partner's priority is
    /// better, or which is faster, or is the one already.
    fn choose_active(&mut self, now: u64) {
        let mut best: Option<(&Aggregator, u64)> = None;
        for a in self.aggregators.iter().filter(|a| !a.ports.is_empty()) {
            let speed = self.bandwidth(a);
            let than = best.map_or(0, |b| b.1);
            if best.is_some_and(|(b, _)| a.partner.prio < b.partner.prio)
                || speed > than
                || speed == than && self.active == Some(a.id)
            {
                best = Some((a, speed));
            }
        }
        let best = best.map(|(a, _)| a.id);
        if self.active != best {
            self.active = best;
            if best.is_some() {
                self.be_quiet(now);
            }
        }
    }
}

impl Port {
    /// A frame of the protocol, but for what it says.
    fn frame(&self, subtype: u8) -> [u8; FRAME_LEN] {
        let mut b = [0; FRAME_LEN];
        b[..6].copy_from_slice(&GROUP);
        b[6..12].copy_from_slice(&self.new.lladdr);
        b[12..14].copy_from_slice(&ETHERTYPE.to_be_bytes());
        b[wire::SUBTYPE] = subtype;
        b[wire::SUBTYPE + 1] = 1;
        b
    }

    /// `lacp_run_timers`.
    fn run_timers(&mut self, strict: bool, now: u64) {
        // Not in the second in which the partner was heard.
        if self.current_while > 0 && now.saturating_sub(self.heard) >= SECOND {
            self.current_while -= 1;
            if self.current_while == 0 {
                self.not_heard(strict);
            }
        }
        if self.periodic > 0 {
            self.periodic -= 1;
            self.tell |= self.periodic == 0;
        }
        self.wait_while = self.wait_while.saturating_sub(1);
    }

    /// `lacp_sm_rx_timer`: once it has expired, it is as if there were no
    /// partner.
    fn not_heard(&mut self, strict: bool) {
        if self.actor.has(state::EXPIRED) {
            self.update_selected(if strict { &SILENT } else { &AGREEING });
            self.record_default(strict);
            self.actor.state &= !state::EXPIRED;
        } else {
            self.set_expired();
        }
    }

    /// `lacp_sm_rx_set_expired`.
    fn set_expired(&mut self) {
        self.partner.state &= !state::SYNC;
        self.partner.state |= state::TIMEOUT;
        self.current_while = SHORT_TIMEOUT;
        self.actor.state |= state::EXPIRED;
    }

    /// `lacp_sm_rx_update_selected_from_peerinfo`: with another partner it
    /// is to select again.
    fn update_selected(&mut self, partner: &Peer) {
        if !self.partner.is(partner)
            || (self.partner.state ^ partner.state) & state::AGGREGATION != 0
        {
            self.is_selected = false;
        }
    }

    /// `lacp_sm_rx_record_pdu`: the partner is `actor`, and has us as
    /// `partner`.
    fn record(&mut self, actor: &Peer, partner: &Peer, strict: bool) {
        let was = self.partner.state;
        let is_active = actor.has(state::ACTIVITY)
            || self.actor.has(state::ACTIVITY) && partner.has(state::ACTIVITY);
        let knows_us = (self.actor.state ^ partner.state) & state::AGGREGATION == 0
            && self.actor.is(partner)
            || !partner.has(state::AGGREGATION);
        self.partner = *actor;
        if !(is_active && knows_us) {
            self.partner.state &= !state::SYNC;
        } else if strict {
            self.partner.state |= state::SYNC;
        }
        self.actor.state &= !state::DEFAULTED;
        self.update_timeout(was);
    }

    /// `lacp_sm_rx_record_default`.
    fn record_default(&mut self, strict: bool) {
        let was = self.partner.state;
        self.partner = if strict { SILENT } else { AGREEING };
        self.actor.state |= state::DEFAULTED;
        self.update_timeout(was);
    }

    /// `lacp_sm_ptx_update_timeout`: the partner's state was `was`.
    fn update_timeout(&mut self, was: u8) {
        if (was ^ self.partner.state) & state::TIMEOUT != 0 {
            self.periodic = 0;
            self.tell |= self.partner.has(state::TIMEOUT);
        }
    }

    /// `lacp_sm_ptx_tx_schedule`: when the partner is to hear next.
    fn schedule(&mut self) {
        if !self.actor.has(state::ACTIVITY) && !self.partner.has(state::ACTIVITY) {
            self.periodic = 0;
        } else if self.periodic == 0 {
            self.periodic = if self.partner.has(state::TIMEOUT) {
                FAST_PERIODIC
            } else {
                SLOW_PERIODIC
            };
        }
    }
}

/// `lacp_compose_key`: the same for ports that may go together.
fn compose_key(p: &Port, line: Line, lagg: u16) -> u16 {
    if !p.actor.has(state::AGGREGATION) {
        return p.new.index | 0x8000;
    }
    let baud = if line.baudrate == 0 {
        line.media
    } else {
        line.baudrate
    };
    const M: u64 = 1_000_000;
    const SPEEDS: [u64; 15] = [
        10 * M,
        100 * M,
        1000 * M,
        2500 * M,
        5000 * M,
        10_000 * M,
        20_000 * M,
        25_000 * M,
        40_000 * M,
        50_000 * M,
        56_000 * M,
        100_000 * M,
        200_000 * M,
        400_000 * M,
        800_000 * M,
    ];
    // Another speed is FreeBSD's media number; one number does for all.
    let speed = (1..).zip(SPEEDS).find(|(_, s)| *s == baud);
    speed.map_or(0, |(n, _): (u16, u64)| n) | lagg << 5 & 0x7fe0
}
