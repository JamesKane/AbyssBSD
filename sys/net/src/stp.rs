// SPDX-License-Identifier: BSD-2-Clause
// Copyright (c) 2000 Jason L. Wright (jason@thought.net)
// Copyright (c) 2006 Andrew Thompson (thompsa@FreeBSD.org)
// Copyright (c) 2026 The AbyssBSD Project
//! The spanning tree (IEEE 802.1D-2004, rapid and legacy), by which bridges
//! agree which of their ports carry frames, so that no frame goes round in
//! circles (docs/net/networking.md §5.5).
//!
//! [`Stp`] is the protocol alone: it is told of time, of its ports' links and
//! of what they receive, and leaves what is to be done in its ports and in
//! [`Stp::take_frames`]. [`crate::bridge`] does it.
//!
//! What FreeBSD's leaves as it was, this does too: a port that is taken out of
//! the tree keeps its role and state, one that is not in it keeps its
//! protocol when the bridge's changes, and the root port stays named until it
//! is chosen anew.
//!
//! Behavior reference: sys/net/bridgestp.c, sys/net/bridgestp.h.

use alloc::vec::Vec;

use abi::bridge::bstp;

/// Times are in 256ths of a second.
const SECOND: u16 = 256;
/// `BSTP_LINK_TIMER`: how often links that do not report are looked at.
const LINK_TIMER: u16 = 15 * SECOND;
/// `BSTP_DEFAULT_MIGRATE_DELAY`.
const MIGRATE_DELAY: u16 = 3 * SECOND;
/// `BSTP_DEFAULT_FORWARD_DELAY`.
const FORWARD_DELAY: u16 = bstp::DEFAULT_FORWARD_DELAY as u16 * SECOND;
/// `BSTP_MESSAGE_AGE_INCR`.
const AGE_STEP: u16 = SECOND;
/// The largest path cost that legacy STP has room for.
const MAX_STP_COST: u32 = 65535;

/// More of a message than this is not read.
pub(crate) const MAX_PDU: usize = wire::RSTP_LEN;

/// A protocol data unit, from the logical link header on.
mod wire {
    /// `LLC_8021D_LSAP` twice, `LLC_UI`.
    pub(super) const LLC: [u8; 3] = [0x42, 0x42, 0x03];
    pub(super) const PROTOCOL: usize = 3;
    pub(super) const VERSION: usize = 5;
    pub(super) const TYPE: usize = 6;
    /// `struct bstp_tbpdu`, the shortest.
    pub(super) const TCN_LEN: usize = 7;
    pub(super) const FLAGS: usize = 7;
    pub(super) const ROOT: usize = 8;
    pub(super) const COST: usize = 16;
    pub(super) const BRIDGE: usize = 20;
    pub(super) const PORT: usize = 28;
    pub(super) const MESSAGE_AGE: usize = 30;
    pub(super) const MAX_AGE: usize = 32;
    pub(super) const HELLO: usize = 34;
    pub(super) const DELAY: usize = 36;
    pub(super) const STP_LEN: usize = 38;
    pub(super) const RSTP_LEN: usize = 39;

    pub(super) const TYPE_CONFIG: u8 = 0;
    pub(super) const TYPE_RSTP: u8 = 2;
    pub(super) const TYPE_TCN: u8 = 0x80;

    /// `BSTP_PDU_F_*`.
    pub(super) const TOPOLOGY_CHANGE: u8 = 0x01;
    pub(super) const PROPOSAL: u8 = 0x02;
    pub(super) const ROLE_SHIFT: u8 = 2;
    pub(super) const ROLE_MASK: u8 = 0x0c;
    pub(super) const LEARNING: u8 = 0x10;
    pub(super) const FORWARDING: u8 = 0x20;
    pub(super) const AGREEMENT: u8 = 0x40;
    pub(super) const TOPOLOGY_CHANGE_ACK: u8 = 0x80;
    /// What legacy STP has of them, and rapid STP.
    pub(super) const STP_MASK: u8 = 0x81;
    pub(super) const RSTP_MASK: u8 = 0x7f;
}

/// `BSTP_IFSTATE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Learning,
    Forwarding,
    Discarding,
}

impl State {
    pub(crate) const fn number(self) -> u8 {
        match self {
            Self::Learning => bstp::IFSTATE_LEARNING,
            Self::Forwarding => bstp::IFSTATE_FORWARDING,
            Self::Discarding => bstp::IFSTATE_DISCARDING,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Learning => "learning",
            Self::Forwarding => "forwarding",
            Self::Discarding => "discarding",
        }
    }
}

/// `BSTP_ROLE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Disabled,
    Root,
    Designated,
    Alternate,
    Backup,
}

impl Role {
    pub(crate) const fn number(self) -> u8 {
        match self {
            Self::Disabled => bstp::ROLE_DISABLED,
            Self::Root => bstp::ROLE_ROOT,
            Self::Designated => bstp::ROLE_DESIGNATED,
            Self::Alternate => bstp::ROLE_ALTERNATE,
            Self::Backup => bstp::ROLE_BACKUP,
        }
    }

    const fn is_in_topology(self) -> bool {
        matches!(self, Self::Designated | Self::Root)
    }
}

/// `BSTP_TCSTATE_*` that last: where a port is in telling of a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Topology {
    Active,
    Inactive,
    Learning,
}

/// `BSTP_TCSTATE_*` that lead straight back to [`Topology::Active`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Detected,
    Notified,
    Received,
    Propagated,
    Acknowledged,
}

/// `BSTP_INFO_*`: whose a port's vector is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Info {
    Received,
    Mine,
    Aged,
    Disabled,
}

/// `BSTP_PDU_SUPERIOR` and its siblings: what a message is to a port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Superior,
    Inferior,
    InferiorAlternate,
    Other,
}

/// `struct bstp_timer`.
#[derive(Clone, Copy, Debug, Default)]
struct Timer {
    active: bool,
    /// Active, and stays so.
    latched: bool,
    left: u16,
}

impl Timer {
    fn start(&mut self, left: u16) {
        *self = Self {
            active: true,
            latched: false,
            left,
        };
    }

    fn stop(&mut self) {
        *self = Self::default();
    }

    fn latch(&mut self) {
        self.active = true;
        self.latched = true;
    }

    /// A second has passed: whether it ran out.
    fn tick(&mut self) -> bool {
        if !self.active || self.latched {
            return false;
        }
        self.left = self.left.saturating_sub(SECOND);
        if self.left == 0 {
            self.stop();
            return true;
        }
        false
    }
}

/// `struct bstp_pri_vector`, in the order they are compared: the least is the
/// best. `pv_port_id` is not among them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Vector {
    pub(crate) root: u64,
    pub(crate) cost: u32,
    pub(crate) bridge: u64,
    pub(crate) port: u16,
}

impl Vector {
    /// `bstp_info_superior`: whether `new` takes this one's place, as it is
    /// better or from the same port of the same bridge.
    fn yields_to(&self, new: &Self) -> bool {
        new < self || same_bridge(self.bridge, new.bridge) && self.port & 0xfff == new.port & 0xfff
    }
}

/// `bstp_same_bridgeid`: but for their priorities.
const fn same_bridge(a: u64, b: u64) -> bool {
    a << 16 == b << 16
}

/// The times that go with a vector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Times {
    message_age: u16,
    max_age: u16,
    delay: u16,
    hello: u16,
}

/// `struct bstp_config_unit`: the last message a port received.
#[derive(Clone, Copy, Debug)]
struct Message {
    vector: Vector,
    times: Times,
    /// It stays as it was when a message does not say.
    role: Role,
    flags: u8,
}

impl Message {
    const NONE: Self = Self {
        vector: Vector {
            root: 0,
            cost: 0,
            bridge: 0,
            port: 0,
        },
        times: Times {
            message_age: 0,
            max_age: 0,
            delay: 0,
            hello: 0,
        },
        role: Role::Disabled,
        flags: 0,
    };

    const fn has(&self, f: u8) -> bool {
        self.flags & f != 0
    }

    /// `bstp_decode_bpdu`: `b` of at least [`wire::STP_LEN`] bytes.
    fn read(&mut self, b: &[u8; wire::STP_LEN]) {
        let two = |at: usize| u16::from_be_bytes([b[at], b[at + 1]]);
        let four = |at: usize| u32::from(two(at)) << 16 | u32::from(two(at + 2));
        let eight = |at: usize| u64::from(four(at)) << 32 | u64::from(four(at + 4));
        self.vector = Vector {
            root: eight(wire::ROOT),
            cost: four(wire::COST),
            bridge: eight(wire::BRIDGE),
            port: two(wire::PORT),
        };
        self.times = Times {
            message_age: two(wire::MESSAGE_AGE),
            max_age: two(wire::MAX_AGE),
            hello: two(wire::HELLO),
            delay: two(wire::DELAY),
        };
        self.flags = b[wire::FLAGS];
        match b[wire::VERSION] {
            bstp::PROTO_STP => {
                self.flags &= wire::STP_MASK;
                // It is of a designated port, always.
                self.role = Role::Designated;
            }
            bstp::PROTO_RSTP => self.flags &= wire::RSTP_MASK,
            _ => {}
        }
        match (self.flags & wire::ROLE_MASK) >> wire::ROLE_SHIFT {
            1 => self.role = Role::Alternate,
            2 => self.role = Role::Root,
            3 => self.role = Role::Designated,
            _ => {}
        }
    }

    /// The range checks of `bstp_received_bpdu`.
    fn is_valid(&self) -> bool {
        let within = |v: u16, min: u8, max: u8| {
            (u16::from(min) * SECOND..=u16::from(max) * SECOND).contains(&v)
        };
        let t = &self.times;
        t.message_age < t.max_age
            && within(t.max_age, bstp::MIN_MAX_AGE, bstp::MAX_MAX_AGE)
            && within(t.delay, bstp::MIN_FORWARD_DELAY, bstp::MAX_FORWARD_DELAY)
            && within(t.hello, bstp::MIN_HELLO_TIME, bstp::MAX_HELLO_TIME)
    }
}

/// What a port's interface is, that its cost comes of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Speed {
    /// Its link is down (`LINK_STATE_DOWN`).
    pub(crate) down: bool,
    pub(crate) baudrate: u64,
}

/// What `bstp_ifupdstatus` sees of a port's interface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    /// Whether it is up and has media; if so, whether that is active, and
    /// whether it goes both ways at once.
    pub(crate) media: Option<(bool, bool)>,
    pub(crate) speed: Speed,
}

/// `struct bstp_port`.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools, reason = "802.1D's port variables")]
pub(crate) struct Port {
    /// Its interface's index.
    pub(crate) id: u16,
    /// It reports its link's changes (`IFCAP_LINKSTATE`).
    reports: bool,
    /// It is in the tree.
    active: bool,
    pub(crate) protocol: u8,
    /// `BSTP_PORT_*`.
    pub(crate) flags: u32,
    pub(crate) cost: u32,
    pub(crate) priority: u8,
    pub(crate) state: State,
    pub(crate) role: Role,
    pub(crate) forwarded: u32,
    pub(crate) operedge: bool,
    pub(crate) point_to_point: bool,
    /// What it sends (`bp_desg_pv`), and what it goes by (`bp_port_pv`).
    pub(crate) designated: Vector,
    vector: Vector,
    designated_times: Times,
    times: Times,
    message: Message,
    port_id: u16,
    topology: Topology,
    info: Info,
    tc_ack: bool,
    tc_prop: bool,
    agree: bool,
    agreed: bool,
    sync: bool,
    synced: bool,
    proposing: bool,
    proposed: bool,
    reroot: bool,
    received_tc: bool,
    received_ack: bool,
    received_tcn: bool,
    sent: u8,
    edge_delay: Timer,
    forward_delay: Timer,
    hello: Timer,
    message_age: Timer,
    migrate_delay: Timer,
    recent_backup: Timer,
    recent_root: Timer,
    tc_while: Timer,
    /// `bp_statetask`: its state is to be told of.
    pub(crate) told: bool,
    /// `bp_rtagetask`: what was learned on it is to be forgotten.
    flush: bool,
    /// `bp_mediatask`: its interface is to be looked at; and `bstp_linkstate`
    /// that its link changed.
    look: Option<Look>,
}

/// Why a port's interface is to be looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Media,
    Link,
}

impl Port {
    /// The addresses learned on it go once this old, in seconds: 0 is now.
    fn flush_age(&self) -> u64 {
        if self.protocol == bstp::PROTO_STP {
            u64::from(self.designated_times.delay / SECOND)
        } else {
            0
        }
    }

    fn has(&self, f: u32) -> bool {
        self.flags & f != 0
    }

    fn is_rapid(&self) -> bool {
        self.protocol == bstp::PROTO_RSTP
    }

    /// How long it learns, or waits to.
    fn wait(&self) -> u16 {
        if self.is_rapid() {
            self.designated_times.hello
        } else {
            self.designated_times.delay
        }
    }

    /// `bstp_calc_path_cost`: 20 Tb/s over its speed.
    fn set_auto_cost(&mut self, s: Speed) {
        self.cost = if s.down {
            self.flags |= bstp::PORT_PNDCOST;
            bstp::DEFAULT_PATH_COST
        } else if s.baudrate < 1000 {
            bstp::DEFAULT_PATH_COST
        } else {
            let c = 20_000_000_000 / (s.baudrate / 1000);
            let c = u32::try_from(c).map_or(bstp::MAX_PATH_COST, |c| c.min(bstp::MAX_PATH_COST));
            self.fit_cost(c)
        };
    }

    fn fit_cost(&self, c: u32) -> u32 {
        if self.protocol == bstp::PROTO_STP {
            c.min(MAX_STP_COST)
        } else {
            c
        }
    }

    /// `bstp_set_port_state`.
    fn set_state(&mut self, s: State) {
        if self.state == s {
            return;
        }
        self.state = s;
        match s {
            State::Discarding => {}
            State::Learning => self.forward_delay.start(self.wait()),
            State::Forwarding => {
                self.forward_delay.stop();
                self.forwarded = self.forwarded.wrapping_add(1);
            }
        }
        self.told = true;
    }

    /// `bstp_set_port_proto`.
    fn set_protocol(&mut self, p: u8) {
        match p {
            bstp::PROTO_STP => {
                self.migrate_delay.stop();
                self.operedge = false;
                self.cost = self.cost.min(MAX_STP_COST);
            }
            bstp::PROTO_RSTP => self.migrate_delay.start(MIGRATE_DELAY),
            _ => return,
        }
        self.protocol = p;
        self.flags &= !bstp::PORT_CANMIGRATE;
    }

    /// `bstp_pdu_rcvtype` of the message it holds.
    fn kind(&self) -> Kind {
        let m = &self.message;
        match m.role {
            // One said again is so too, though no news: FreeBSD's
            // `BSTP_PDU_REPEATED` never comes about.
            Role::Designated if self.vector.yields_to(&m.vector) => Kind::Superior,
            Role::Designated => Kind::Inferior,
            Role::Root | Role::Alternate | Role::Backup if m.vector >= self.vector => {
                Kind::InferiorAlternate
            }
            _ => Kind::Other,
        }
    }

    /// `bstp_set_timer_msgage`.
    fn start_message_age(&mut self) {
        let t = &self.times;
        let left = if t.message_age.saturating_add(AGE_STEP) <= t.max_age {
            t.hello * 3
        } else {
            0
        };
        self.message_age.start(left);
    }

    /// `bstp_edge_delay_expiry`: nobody answered, so no bridge is there.
    fn edge_delay_over(&mut self) {
        if self.has(bstp::PORT_AUTOEDGE)
            && self.is_rapid()
            && self.proposing
            && self.role == Role::Designated
        {
            self.operedge = true;
        }
    }

    /// The flags of a message it sends (`bstp_pdu_flags`).
    fn pdu_flags(&self) -> u8 {
        let mut f = match self.state {
            State::Discarding => 0,
            State::Learning => wire::LEARNING,
            State::Forwarding => wire::LEARNING | wire::FORWARDING,
        };
        f |= match self.role {
            Role::Disabled => 0,
            Role::Alternate | Role::Backup => 1,
            Role::Root => 2,
            Role::Designated => 3,
        } << wire::ROLE_SHIFT;
        for (on, bit) in [
            (
                self.proposing && self.state != State::Forwarding,
                wire::PROPOSAL,
            ),
            (self.agree, wire::AGREEMENT),
            (self.tc_while.active, wire::TOPOLOGY_CHANGE),
            (self.tc_ack, wire::TOPOLOGY_CHANGE_ACK),
        ] {
            if on {
                f |= bit;
            }
        }
        f & if self.is_rapid() {
            wire::RSTP_MASK
        } else {
            wire::STP_MASK
        }
    }

    /// `bstp_transmit_bpdu`'s message.
    fn pdu(&self) -> Vec<u8> {
        let (v, t) = (&self.designated, &self.designated_times);
        let mut b = Vec::with_capacity(wire::RSTP_LEN);
        b.extend_from_slice(&wire::LLC);
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&if self.is_rapid() {
            [bstp::PROTO_RSTP, wire::TYPE_RSTP]
        } else {
            [bstp::PROTO_STP, wire::TYPE_CONFIG]
        });
        b.push(self.pdu_flags());
        b.extend_from_slice(&v.root.to_be_bytes());
        b.extend_from_slice(&v.cost.to_be_bytes());
        b.extend_from_slice(&v.bridge.to_be_bytes());
        for x in [self.port_id, t.message_age, t.max_age, t.hello, t.delay] {
            b.extend_from_slice(&x.to_be_bytes());
        }
        if self.is_rapid() {
            b.push(0);
        }
        b
    }
}

/// `struct bstp_state`: a bridge in the spanning tree.
#[derive(Debug)]
pub(crate) struct Stp {
    running: bool,
    /// Seconds count (`bs_bstpcallout`).
    ticks: bool,
    /// `bs_bridge_pv` and `bs_root_pv`.
    pub(crate) bridge: Vector,
    pub(crate) root: Vector,
    pub(crate) root_port: Option<u16>,
    root_times: Times,
    pub(crate) protocol: u8,
    pub(crate) priority: u16,
    /// What it says as the root, but for the message's age.
    times: Times,
    pub(crate) hold: u8,
    allsynced: bool,
    link_timer: Timer,
    /// When the topology last changed, in seconds since the epoch.
    pub(crate) last_change: i64,
    /// Those in the tree in its order, newest first; the others among them.
    ports: Vec<Port>,
    frames: Vec<(u16, Vec<u8>)>,
}

/// Seconds of a setting.
const fn ticks(s: u8) -> u16 {
    s as u16 * SECOND
}

#[allow(clippy::cast_possible_truncation, reason = "from at most 255 seconds")]
const fn seconds(t: u16) -> u8 {
    (t / SECOND) as u8
}

impl Stp {
    /// `bstp_attach`, at `now`.
    pub(crate) fn new(now: i64) -> Self {
        Self {
            running: false,
            ticks: false,
            bridge: Vector::default(),
            root: Vector::default(),
            root_port: None,
            root_times: Times::default(),
            protocol: bstp::PROTO_RSTP,
            priority: bstp::DEFAULT_BRIDGE_PRIORITY,
            times: Times {
                message_age: 0,
                max_age: ticks(bstp::DEFAULT_MAX_AGE),
                delay: ticks(bstp::DEFAULT_FORWARD_DELAY),
                hello: ticks(bstp::DEFAULT_HELLO_TIME),
            },
            hold: bstp::DEFAULT_HOLD_COUNT,
            allsynced: false,
            link_timer: Timer::default(),
            last_change: now,
            ports: Vec::new(),
            frames: Vec::new(),
        }
    }

    pub(crate) fn port(&self, id: u16) -> Option<&Port> {
        self.ports.iter().find(|p| p.id == id)
    }

    fn at(&self, id: u16) -> Option<usize> {
        self.ports.iter().position(|p| p.id == id)
    }

    /// The places of those in the tree.
    fn active(&self) -> impl Iterator<Item = usize> + use<> {
        let all = self.ports.iter().enumerate();
        let all: Vec<usize> = all.filter(|(_, p)| p.active).map(|(i, _)| i).collect();
        all.into_iter()
    }

    pub(crate) fn hello(&self) -> u8 {
        seconds(self.times.hello)
    }

    pub(crate) fn delay(&self) -> u8 {
        seconds(self.times.delay)
    }

    pub(crate) fn max_age(&self) -> u8 {
        seconds(self.times.max_age)
    }

    // ---- What is to be done ----

    /// Messages to send, each out of its port, from the logical link header
    /// on.
    pub(crate) fn take_frames(&mut self) -> Vec<(u16, Vec<u8>)> {
        core::mem::take(&mut self.frames)
    }

    /// Ports whose addresses go, once as old as this in seconds. They are
    /// taken to be gone when this returns (`bstp_notify_rtage`).
    pub(crate) fn take_flushes(&mut self) -> Vec<(u16, u64)> {
        let mut all = Vec::new();
        for p in &mut self.ports {
            if core::mem::take(&mut p.flush) && p.active {
                all.push((p.id, p.flush_age()));
            }
        }
        all
    }

    /// Ports whose state is to be told of (`bstp_notify_state`).
    pub(crate) fn take_told(&mut self) -> Vec<(u16, State)> {
        let mut all = Vec::new();
        for p in &mut self.ports {
            if core::mem::take(&mut p.told) && p.active {
                all.push((p.id, p.state));
            }
        }
        all
    }

    /// Ports whose interfaces are to be looked at, for [`Stp::saw`].
    pub(crate) fn looks(&self) -> Vec<u16> {
        let due = self.ports.iter().filter(|p| p.look.is_some());
        due.map(|p| p.id).collect()
    }

    /// Whether any of these is there.
    pub(crate) fn has_work(&self) -> bool {
        !self.frames.is_empty() || self.ports.iter().any(|p| p.told || p.look.is_some())
    }

    // ---- What happens ----

    /// `bstp_create`: a member that is not in the tree.
    pub(crate) fn create(&mut self, id: u16, reports: bool, speed: Speed) {
        let mut p = Port {
            id,
            reports,
            active: false,
            protocol: self.protocol,
            flags: bstp::PORT_AUTOEDGE | bstp::PORT_AUTOPTP,
            cost: 0,
            priority: bstp::DEFAULT_PORT_PRIORITY,
            state: State::Discarding,
            role: Role::Disabled,
            forwarded: 0,
            operedge: false,
            point_to_point: false,
            designated: Vector::default(),
            vector: Vector::default(),
            designated_times: Times::default(),
            times: Times::default(),
            message: Message::NONE,
            port_id: 0,
            topology: Topology::Inactive,
            info: Info::Disabled,
            tc_ack: false,
            tc_prop: false,
            agree: false,
            agreed: false,
            sync: false,
            synced: false,
            proposing: false,
            proposed: false,
            reroot: false,
            received_tc: false,
            received_ack: false,
            received_tcn: false,
            sent: 0,
            edge_delay: Timer::default(),
            forward_delay: Timer::default(),
            hello: Timer::default(),
            message_age: Timer::default(),
            migrate_delay: Timer::default(),
            recent_backup: Timer::default(),
            recent_root: Timer::default(),
            tc_while: Timer::default(),
            told: false,
            flush: false,
            look: None,
        };
        p.set_protocol(self.protocol);
        p.set_auto_cost(speed);
        self.ports.push(p);
    }

    /// `bstp_destroy`: the member leaves the bridge.
    pub(crate) fn destroy(&mut self, id: u16) {
        self.ports.retain(|p| p.id != id);
        if self.root_port == Some(id) {
            self.assign_roles();
        }
    }

    /// `bstp_enable`: member `id` is to be in the tree. `mac` is the least
    /// address of the bridge's members, here as elsewhere.
    pub(crate) fn enable(&mut self, id: u16, mac: Option<[u8; 6]>) {
        let Some(i) = self.at(id) else {
            return;
        };
        let mut p = self.ports.remove(i);
        p.active = true;
        p.flags |= bstp::PORT_NEWINFO;
        self.ports.insert(0, p);
        self.reinit(mac);
        self.update_roles(0);
    }

    /// `bstp_disable`.
    pub(crate) fn disable(&mut self, id: u16, mac: Option<[u8; 6]>) {
        let Some(i) = self.at(id) else {
            return;
        };
        self.ports[i].info = Info::Disabled;
        self.ports[i].active = false;
        self.reinit(mac);
    }

    /// `bstp_init`: the bridge runs.
    pub(crate) fn start(&mut self, mac: Option<[u8; 6]>) {
        self.running = true;
        self.ticks = true;
        self.reinit(mac);
    }

    /// `bstp_stop`.
    pub(crate) fn stop(&mut self) {
        for i in self.active() {
            self.ports[i].set_state(State::Discarding);
        }
        self.running = false;
        self.ticks = false;
    }

    /// `bstp_linkstate`: port `id`'s link changed.
    pub(crate) fn link_changed(&mut self, id: u16) {
        if let Some(p) = self.ports.iter_mut().find(|p| p.id == id && p.active) {
            p.look = Some(Look::Link);
        }
    }

    /// `bstp_ifupdstatus`: what port `id`'s interface is found to be.
    pub(crate) fn saw(&mut self, id: u16, seen: Seen) {
        let Some(i) = self.at(id) else {
            return;
        };
        let why = self.ports[i].look.take();
        if !self.ports[i].active {
            return;
        }
        let p = &mut self.ports[i];
        let mut changed = false;
        match seen.media {
            Some((true, duplex)) => {
                if p.has(bstp::PORT_AUTOPTP) && p.point_to_point != duplex {
                    p.point_to_point = duplex;
                    changed = true;
                }
                if p.has(bstp::PORT_PNDCOST) {
                    p.flags &= !bstp::PORT_PNDCOST;
                    let old = p.cost;
                    if !p.has(bstp::PORT_ADMCOST) {
                        p.set_auto_cost(seen.speed);
                        p.flags &= !bstp::PORT_PNDCOST;
                    }
                    changed |= p.cost != old;
                }
                if p.role == Role::Disabled {
                    p.info = Info::Aged;
                    changed = true;
                }
            }
            Some((false, _)) => {
                if p.role != Role::Disabled {
                    p.info = Info::Disabled;
                    changed = true;
                    if p.has(bstp::PORT_ADMEDGE) && p.is_rapid() {
                        p.operedge = true;
                    }
                }
            }
            None => {
                if p.info != Info::Disabled {
                    p.info = Info::Disabled;
                    changed = true;
                }
            }
        }
        if changed {
            self.assign_roles();
        }
        if why == Some(Look::Link) {
            self.update_state(i);
        }
    }

    /// `bstp_tick`: a second passed.
    pub(crate) fn tick(&mut self) {
        if !self.running || !self.ticks {
            return;
        }
        if self.link_timer.tick() {
            for i in self.active() {
                let p = &mut self.ports[i];
                if !p.reports {
                    p.look.get_or_insert(Look::Media);
                }
            }
            self.link_timer.start(LINK_TIMER);
        }
        for i in self.active() {
            let p = &mut self.ports[i];
            for t in [
                &mut p.tc_while,
                &mut p.recent_root,
                &mut p.forward_delay,
                &mut p.recent_backup,
            ] {
                t.tick();
            }
            if p.hello.tick() {
                self.hello_over(i);
            }
            let p = &mut self.ports[i];
            if p.message_age.tick() && p.info == Info::Received {
                p.info = Info::Aged;
                self.assign_roles();
            }
            let p = &mut self.ports[i];
            if p.migrate_delay.tick() {
                p.flags |= bstp::PORT_CANMIGRATE;
            }
            if p.edge_delay.tick() {
                p.edge_delay_over();
            }
            self.update_state(i);
            let p = &mut self.ports[i];
            p.sent = p.sent.saturating_sub(1);
        }
    }

    /// `bstp_input`: a frame for the bridges' group arrived on port `id`:
    /// what follows its Ethernet header, whose type is `len`.
    pub(crate) fn input(&mut self, id: u16, len: u16, b: &[u8]) {
        let Some(i) = self.at(id).filter(|i| self.ports[*i].active) else {
            return;
        };
        let b = &b[..b.len().min(usize::from(len))];
        let Some(head) = b.first_chunk::<{ wire::TCN_LEN }>() else {
            return;
        };
        if head[..wire::PROTOCOL] != wire::LLC || head[wire::PROTOCOL..wire::VERSION] != [0, 0] {
            return;
        }
        // Later versions are to be read as the latest that is known.
        let version = head[wire::VERSION].min(bstp::PROTO_RSTP);
        let p = &mut self.ports[i];
        if version != p.protocol {
            // Not at once, or two bridges would change by turns.
            if !p.has(bstp::PORT_CANMIGRATE) {
                return;
            }
            p.set_protocol(version);
        }
        // There is a bridge.
        p.operedge = false;
        p.edge_delay.start(MIGRATE_DELAY);
        match (version, head[wire::TYPE]) {
            (bstp::PROTO_STP, wire::TYPE_TCN) => {
                p.received_tcn = true;
                self.update_topology(i);
            }
            (bstp::PROTO_STP, wire::TYPE_CONFIG) => {}
            (bstp::PROTO_RSTP, wire::TYPE_RSTP) if b.len() >= wire::RSTP_LEN => {}
            _ => return,
        }
        if head[wire::TYPE] != wire::TYPE_TCN
            && let Some(b) = b.first_chunk::<{ wire::STP_LEN }>()
        {
            self.ports[i].message.read(b);
            self.received(i);
        }
    }

    /// `bstp_received_bpdu`: port `i` has a new message.
    fn received(&mut self, i: usize) {
        let p = &mut self.ports[i];
        if matches!(p.info, Info::Disabled | Info::Aged) || !p.message.is_valid() {
            return;
        }
        let m = p.message;
        let kind = p.kind();
        if matches!(kind, Kind::Superior | Kind::InferiorAlternate) {
            p.received_tc |= m.has(wire::TOPOLOGY_CHANGE);
            p.received_ack |= m.has(wire::TOPOLOGY_CHANGE_ACK);
        }
        match kind {
            Kind::Superior => {
                p.agreed = false;
                p.proposing = false;
                p.proposed |= m.has(wire::PROPOSAL) && !m.has(wire::FORWARDING);
                // `bstp_pdu_bettersame`.
                if p.agree && !(p.info == Info::Received && m.vector <= p.vector) {
                    p.agree = false;
                }
                p.vector = m.vector;
                p.times = m.times;
                p.start_message_age();
                p.info = Info::Received;
                self.allsynced = false;
                self.assign_roles();
            }
            Kind::Inferior => {
                if m.has(wire::LEARNING) {
                    p.agreed = true;
                    p.proposing = false;
                }
            }
            Kind::InferiorAlternate => {
                // Only a link between two may go to forwarding at once.
                p.agreed = m.has(wire::AGREEMENT) && p.point_to_point;
                if p.agreed {
                    p.proposing = false;
                }
            }
            Kind::Other => return,
        }
        self.update_state(i);
    }

    // ---- Sending ----

    /// `bstp_transmit`.
    fn transmit(&mut self, i: usize) {
        if !self.running {
            return;
        }
        if !self.ports[i].hello.active {
            self.hello_over(i);
            return;
        }
        let p = &mut self.ports[i];
        if p.sent > self.hold {
            return;
        }
        if p.is_rapid() || p.role == Role::Designated {
            self.frames.push((p.id, p.pdu()));
            p.sent += 1;
            p.tc_ack = false;
        } else if p.role == Role::Root {
            // `bstp_transmit_tcn`.
            let [a, b, c] = wire::LLC;
            let tcn = [a, b, c, 0, 0, bstp::PROTO_STP, wire::TYPE_TCN];
            self.frames.push((p.id, tcn.to_vec()));
            p.sent += 1;
        }
        p.hello.start(p.designated_times.hello);
        p.flags &= !bstp::PORT_NEWINFO;
    }

    /// `bstp_hello_timer_expiry`.
    fn hello_over(&mut self, i: usize) {
        let p = &mut self.ports[i];
        if p.has(bstp::PORT_NEWINFO)
            || p.role == Role::Designated
            || p.role == Role::Root && p.tc_while.active
        {
            p.hello.start(p.designated_times.hello);
            p.flags |= bstp::PORT_NEWINFO;
            self.transmit(i);
        }
    }

    // ---- Roles and states ----

    /// `bstp_reinit`: the bridge's identity and its ports', and all roles.
    fn reinit(&mut self, mac: Option<[u8; 6]>) {
        let active = self.active();
        let mac = mac.filter(|_| self.ports.iter().any(|p| p.active));
        let [a, b, c, d, e, f] = mac.unwrap_or_default();
        let id = u64::from(self.priority) << 48 | u64::from_be_bytes([0, 0, a, b, c, d, e, f]);
        self.bridge = Vector {
            root: id,
            cost: 0,
            bridge: id,
            port: 0,
        };
        if mac.is_none() {
            self.root = self.bridge;
            for i in active {
                self.ports[i].info = Info::Disabled;
                self.set_role(i, Role::Disabled);
            }
            self.ticks = false;
            return;
        }
        self.ticks |= self.running;
        for i in active {
            let p = &mut self.ports[i];
            p.port_id = u16::from(p.priority) << 8 | p.id & 0xfff;
            p.look.get_or_insert(Look::Media);
        }
        self.assign_roles();
        self.link_timer.start(LINK_TIMER);
    }

    /// `bstp_assign_roles`: which port leads to the root, and what that makes
    /// the others.
    fn assign_roles(&mut self) {
        self.root = self.bridge;
        self.root_times = self.times;
        self.root_port = None;
        let mut best = None;
        for i in self.active() {
            let p = &self.ports[i];
            if p.info != Info::Received {
                continue;
            }
            let mut v = p.vector;
            v.cost = v.cost.wrapping_add(p.cost);
            if !same_bridge(v.bridge, self.bridge.bridge) && v < self.root {
                self.root = v;
                self.root_times = p.times;
                self.root_times.message_age = p.times.message_age.wrapping_add(AGE_STEP);
                best = Some(i);
            }
        }
        let best_times = best.map(|i| self.ports[i].times);
        for i in self.active() {
            let p = &mut self.ports[i];
            p.designated = Vector {
                root: self.root.root,
                cost: self.root.cost,
                bridge: self.bridge.bridge,
                port: p.port_id,
            };
            p.designated_times = Times {
                hello: self.times.hello,
                ..self.root_times
            };
            match p.info {
                Info::Disabled => self.set_role(i, Role::Disabled),
                Info::Aged => {
                    self.set_role(i, Role::Designated);
                    self.update_info(i);
                }
                Info::Mine => {
                    self.set_role(i, Role::Designated);
                    let p = &self.ports[i];
                    if p.vector != p.designated || best_times.is_some_and(|t| t != p.times) {
                        self.update_info(i);
                    }
                }
                Info::Received if best == Some(i) => {
                    let id = p.id;
                    self.set_role(i, Role::Root);
                    self.root_port = Some(id);
                }
                Info::Received if p.designated < p.vector => {
                    self.set_role(i, Role::Designated);
                    self.update_info(i);
                }
                // What is there is better than what this would say: of
                // another port of this bridge, or on another way to the root.
                Info::Received if same_bridge(p.vector.bridge, self.bridge.bridge) => {
                    self.set_role(i, Role::Backup);
                }
                Info::Received => self.set_role(i, Role::Alternate),
            }
        }
    }

    /// `bstp_update_info`: port `i` goes by what it says itself.
    fn update_info(&mut self, i: usize) {
        let p = &mut self.ports[i];
        p.proposing = false;
        p.proposed = false;
        // `bstp_pdu_bettersame`.
        if p.agreed && !(p.info == Info::Mine && p.designated <= p.vector) {
            p.agreed = false;
        }
        if p.synced && !p.agreed {
            p.synced = false;
            self.allsynced = false;
        }
        p.vector = p.designated;
        p.times = p.designated_times;
        p.info = Info::Mine;
        p.flags |= bstp::PORT_NEWINFO;
    }

    /// `bstp_update_state`.
    fn update_state(&mut self, i: usize) {
        if !self.allsynced {
            let mut active = self.ports.iter().filter(|p| p.active);
            self.allsynced = active.all(|p| p.synced || p.role == Role::Root);
        }
        self.update_roles(i);
        self.update_topology(i);
    }

    /// `bstp_update_roles`: what port `i`'s role has it do now.
    fn update_roles(&mut self, i: usize) {
        match self.ports[i].role {
            Role::Disabled => self.settle(i),
            Role::Alternate | Role::Backup => {
                self.agree(i);
                self.settle(i);
            }
            Role::Root => self.update_root(i),
            Role::Designated => self.update_designated(i),
        }
        if self.ports[i].has(bstp::PORT_NEWINFO) {
            self.transmit(i);
        }
    }

    /// A port that carries nothing has nothing to wait for.
    fn settle(&mut self, i: usize) {
        let p = &mut self.ports[i];
        p.sync = false;
        p.synced = true;
        p.reroot = false;
    }

    /// Port `i`, which leads to the root, agrees to what the bridge there
    /// proposed, once this bridge's others are in step.
    fn agree(&mut self, i: usize) {
        let allsynced = self.allsynced;
        let p = &mut self.ports[i];
        if allsynced && !p.agree || p.proposed && p.agree {
            p.proposed = false;
            if p.role == Role::Root {
                p.sync = false;
            }
            p.agree = true;
            p.flags |= bstp::PORT_NEWINFO;
        }
        if p.proposed && !p.agree {
            p.proposed = false;
            for i in self.active() {
                let p = &mut self.ports[i];
                p.sync = true;
                p.synced = false;
            }
            self.allsynced = false;
        }
    }

    fn update_root(&mut self, i: usize) {
        let p = &self.ports[i];
        if p.state != State::Forwarding && !p.reroot {
            for i in self.active() {
                self.ports[i].reroot = true;
            }
        }
        self.agree(i);
        // `bstp_rerooted`: no other was the root port lately.
        let mut others = self.ports.iter().enumerate();
        let rerooted = !others.any(|(k, p)| k != i && p.active && p.recent_root.active);
        let p = &mut self.ports[i];
        if !p.forward_delay.active || rerooted && !p.recent_backup.active && p.is_rapid() {
            match p.state {
                State::Discarding => p.set_state(State::Learning),
                State::Learning => p.set_state(State::Forwarding),
                State::Forwarding => {}
            }
        }
        if p.state == State::Forwarding {
            p.reroot = false;
        }
    }

    fn update_designated(&mut self, i: usize) {
        let p = &mut self.ports[i];
        if !p.recent_root.active {
            p.reroot = false;
        }
        if !p.synced && (p.state == State::Discarding || p.agreed || p.operedge)
            || p.sync && p.synced
        {
            p.recent_root.stop();
            p.synced = true;
            p.sync = false;
        }
        if p.state != State::Forwarding && !p.agreed && !p.proposing && !p.operedge {
            p.proposing = true;
            p.flags |= bstp::PORT_NEWINFO;
            p.edge_delay.start(if p.point_to_point {
                MIGRATE_DELAY
            } else {
                p.designated_times.max_age
            });
        }
        if p.state != State::Forwarding
            && (!p.forward_delay.active || p.agreed || p.operedge)
            && (!p.recent_root.active || !p.reroot)
            && !p.sync
        {
            if p.agreed || p.operedge || p.state == State::Learning {
                p.set_state(State::Forwarding);
                p.agreed = p.is_rapid();
            } else {
                p.set_state(State::Learning);
            }
        }
        if (p.sync && !p.synced || p.reroot && p.recent_root.active)
            && !p.operedge
            && p.state != State::Discarding
        {
            p.set_state(State::Discarding);
            p.forward_delay.start(p.wait());
        }
    }

    /// `bstp_set_port_role`.
    fn set_role(&mut self, i: usize, role: Role) {
        let p = &mut self.ports[i];
        if p.role == role {
            return;
        }
        let t = p.designated_times;
        match p.role {
            Role::Disabled => p.forward_delay.start(t.max_age),
            Role::Backup | Role::Alternate => {
                if p.role == Role::Backup {
                    p.recent_backup.start(t.hello * 2);
                }
                p.forward_delay.start(t.delay);
                p.sync = false;
                p.synced = true;
                p.reroot = false;
            }
            Role::Root => p.recent_root.start(FORWARD_DELAY),
            Role::Designated => {}
        }
        p.role = role;
        p.proposing = false;
        match role {
            Role::Disabled | Role::Alternate | Role::Backup => {
                p.set_state(State::Discarding);
                p.recent_root.stop();
                p.forward_delay.latch();
                p.sync = false;
                p.synced = true;
                p.reroot = false;
            }
            Role::Root => {
                p.set_state(State::Discarding);
                p.recent_root.latch();
            }
            Role::Designated => {
                p.hello.start(t.hello);
                p.agree = false;
            }
        }
        self.allsynced = false;
        self.update_topology(i);
    }

    // ---- Changes of the topology ----

    /// `bstp_update_tc`.
    fn update_topology(&mut self, i: usize) {
        let p = &self.ports[i];
        match p.topology {
            Topology::Active => {
                if !p.role.is_in_topology() || p.operedge {
                    self.learn(i);
                }
                if self.ports[i].received_tcn {
                    self.change(i, Change::Notified);
                }
                if self.ports[i].received_tc {
                    self.change(i, Change::Received);
                }
                if self.ports[i].tc_prop && !self.ports[i].operedge {
                    self.change(i, Change::Propagated);
                }
                if self.ports[i].received_ack {
                    self.change(i, Change::Acknowledged);
                }
            }
            Topology::Inactive => {
                if p.state != State::Discarding && !p.flush {
                    self.learn(i);
                }
            }
            Topology::Learning => {
                if p.received_tc || p.received_tcn || p.received_ack || p.tc_prop {
                    self.learn(i);
                } else if !p.role.is_in_topology() && p.state == State::Discarding {
                    self.go_inactive(i);
                }
                let p = &self.ports[i];
                if p.role.is_in_topology() && p.state == State::Forwarding && !p.operedge {
                    self.change(i, Change::Detected);
                }
            }
        }
    }

    /// `bstp_set_port_tc` to `BSTP_TCSTATE_LEARNING`.
    fn learn(&mut self, i: usize) {
        let p = &mut self.ports[i];
        p.topology = Topology::Learning;
        p.received_tc = false;
        p.received_tcn = false;
        p.received_ack = false;
        p.tc_prop = false;
    }

    /// The same to `BSTP_TCSTATE_INACTIVE`.
    fn go_inactive(&mut self, i: usize) {
        let p = &mut self.ports[i];
        p.topology = Topology::Inactive;
        p.tc_while.stop();
        p.flush = true;
        p.tc_ack = false;
    }

    /// The same to one of those that lead back to `BSTP_TCSTATE_ACTIVE`.
    fn change(&mut self, i: usize, c: Change) {
        match c {
            Change::Detected => {
                self.start_tc(i);
                self.tell_others(i);
                self.ports[i].flags |= bstp::PORT_NEWINFO;
                self.transmit(i);
                self.last_change = crate::realtime();
            }
            Change::Notified | Change::Received => {
                if c == Change::Notified {
                    self.start_tc(i);
                }
                let p = &mut self.ports[i];
                p.received_tc = false;
                p.received_tcn = false;
                if p.role == Role::Designated {
                    p.tc_ack = true;
                }
                self.tell_others(i);
            }
            Change::Propagated => {
                let p = &mut self.ports[i];
                p.flush = true;
                p.tc_prop = false;
                self.start_tc(i);
            }
            Change::Acknowledged => {
                let p = &mut self.ports[i];
                p.tc_while.stop();
                p.received_ack = false;
            }
        }
        self.ports[i].topology = Topology::Active;
    }

    /// `bstp_set_other_tcprop`.
    fn tell_others(&mut self, i: usize) {
        for k in self.active().filter(|k| *k != i) {
            self.ports[k].tc_prop = true;
        }
    }

    /// `bstp_set_timer_tc`.
    fn start_tc(&mut self, i: usize) {
        let root = self.root_times;
        let p = &mut self.ports[i];
        if p.tc_while.active {
            return;
        }
        if p.is_rapid() {
            p.tc_while.start(p.designated_times.hello + SECOND);
            p.flags |= bstp::PORT_NEWINFO;
        } else {
            p.tc_while.start(root.max_age + root.delay);
        }
    }

    // ---- Settings, which the caller has checked ----

    pub(crate) fn set_hello(&mut self, s: u8, mac: Option<[u8; 6]>) {
        self.times.hello = ticks(s);
        self.reinit(mac);
    }

    pub(crate) fn set_delay(&mut self, s: u8, mac: Option<[u8; 6]>) {
        self.times.delay = ticks(s);
        self.reinit(mac);
    }

    pub(crate) fn set_max_age(&mut self, s: u8, mac: Option<[u8; 6]>) {
        self.times.max_age = ticks(s);
        self.reinit(mac);
    }

    pub(crate) fn set_priority(&mut self, p: u16, mac: Option<[u8; 6]>) {
        self.priority = p;
        self.reinit(mac);
    }

    /// `bstp_set_holdcount`.
    pub(crate) fn set_hold(&mut self, c: u8) {
        self.hold = c;
        for i in self.active() {
            self.ports[i].sent = 0;
        }
    }

    /// `bstp_set_protocol`.
    pub(crate) fn set_protocol(&mut self, p: u8, mac: Option<[u8; 6]>) {
        self.protocol = p;
        self.times.hello = ticks(bstp::DEFAULT_HELLO_TIME);
        for i in self.active() {
            let q = &mut self.ports[i];
            q.info = Info::Disabled;
            q.sent = 0;
            q.set_protocol(p);
            self.set_role(i, Role::Disabled);
            self.go_inactive(i);
            self.ports[i].recent_backup.stop();
        }
        self.reinit(mac);
    }

    pub(crate) fn set_port_priority(&mut self, id: u16, pri: u8, mac: Option<[u8; 6]>) {
        if let Some(i) = self.at(id) {
            self.ports[i].priority = pri;
            self.reinit(mac);
        }
    }

    /// `bstp_set_path_cost`: 0 for what the interface's `speed` makes it.
    pub(crate) fn set_cost(&mut self, id: u16, cost: u32, speed: Speed, mac: Option<[u8; 6]>) {
        let Some(i) = self.at(id) else {
            return;
        };
        let p = &mut self.ports[i];
        if cost == 0 {
            p.flags &= !bstp::PORT_ADMCOST;
            p.set_auto_cost(speed);
        } else {
            p.cost = p.fit_cost(cost);
            p.flags |= bstp::PORT_ADMCOST;
        }
        self.reinit(mac);
    }

    /// `bstp_set_edge`, `bstp_set_autoedge`, `bstp_set_ptp` and
    /// `bstp_set_autoptp`.
    pub(crate) fn set_kind(&mut self, id: u16, k: LinkKind) {
        let Some(i) = self.at(id) else {
            return;
        };
        let p = &mut self.ports[i];
        for (on, f) in [
            (k.edge, bstp::PORT_ADMEDGE),
            (k.auto_edge, bstp::PORT_AUTOEDGE),
            (k.auto_point_to_point, bstp::PORT_AUTOPTP),
        ] {
            p.flags = p.flags & !f | if on { f } else { 0 };
        }
        p.operedge = k.edge;
        if k.auto_edge && !p.edge_delay.active {
            p.edge_delay_over();
        }
        p.point_to_point = k.point_to_point;
        if k.auto_point_to_point && p.role != Role::Disabled {
            p.look.get_or_insert(Look::Media);
        }
    }
}

/// What a port's link is said to be: with no bridge at its other end, or with
/// one alone; each as set, or found out.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools, reason = "four settings")]
pub(crate) struct LinkKind {
    pub(crate) edge: bool,
    pub(crate) auto_edge: bool,
    pub(crate) point_to_point: bool,
    pub(crate) auto_point_to_point: bool,
}
