// SPDX-License-Identifier: BSD-2-Clause
//! A rule: as `pfctl` gives it and gets it back, and its counters.
//!
//! Behavior reference: sys/netpfil/pf/pf_nl.c (`nla_p_rule`,
//! `pf_handle_getrule`), pf_ioctl.c (`pf_ioctl_addrule`, `pf_hash_rule`),
//! sys/net/pfvar.h (`struct pf_krule`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::errno::Errno;
use crypto::md5::Md5;
use net::netlink::Msg;
use sync::PerCpuStats;

use crate::TIMEOUTS;
use crate::pools::{self, Choice, Member};
use crate::rulesets::{PATH, normal};
use crate::sources::{self, For};
use crate::tables::Table;
use crate::tags::Tag;
use crate::wire::{Name, Value, attributes};

/// `AF_INET`, `AF_INET6`.
pub(crate) const INET: u8 = 2;
pub(crate) const INET6: u8 = 28;

/// `PF_PASS`, `PF_DROP`, `PF_MATCH`.
pub(crate) mod action {
    pub(crate) const PASS: u8 = 0;
    pub(crate) const DROP: u8 = 1;
    pub(crate) const SCRUB: u8 = 2;
    pub(crate) const NO_SCRUB: u8 = 3;
    pub(crate) const NAT: u8 = 4;
    pub(crate) const NO_NAT: u8 = 5;
    pub(crate) const BINAT: u8 = 6;
    pub(crate) const NO_BINAT: u8 = 7;
    pub(crate) const RDR: u8 = 8;
    pub(crate) const NO_RDR: u8 = 9;
    pub(crate) const MATCH: u8 = 12;
    /// The rules that keep others from translating.
    pub(crate) const NO: [u8; 3] = [NO_NAT, NO_BINAT, NO_RDR];
}

/// `PF_STATE_*`, in `keep_state`.
pub(crate) mod keep {
    pub(crate) const MODULATE: u8 = 2;
    pub(crate) const SYNPROXY: u8 = 3;
}

/// `PFRULE_*` in `rule_flag`.
pub(crate) mod flag {
    pub(crate) const RETURN_RST: u32 = 0x1;
    pub(crate) const FRAGMENT: u32 = 0x2;
    pub(crate) const RETURN_ICMP: u32 = 0x4;
    pub(crate) const RETURN: u32 = 0x8;
    pub(crate) const NO_SYNC: u32 = 0x10;
    /// Sources are tracked, and for the rule alone.
    pub(crate) const SOURCES: u32 = 0x20;
    pub(crate) const BY_RULE: u32 = 0x40;
    pub(crate) const NO_DF: u32 = 0x100;
    /// `scrub fragment no reassemble`.
    pub(crate) const NOT_REASSEMBLED: u32 = 0x200;
    pub(crate) const RANDOM_ID: u32 = 0x800;
    pub(crate) const REASSEMBLE_TCP: u32 = 0x1000;
    pub(crate) const SET_TOS: u32 = 0x2000;
    pub(crate) const IF_BOUND: u32 = 0x1_0000;
    pub(crate) const SLOPPY: u32 = 0x2_0000;
    pub(crate) const ALLOW_RELATED: u32 = 0x8_0000;
    pub(crate) const AF_TO: u32 = 0x20_0000;
}

/// `PF_ADDR_*`.
pub(crate) mod kind {
    pub(crate) const MASK: u8 = 0;
    /// Without a route.
    pub(crate) const NO_ROUTE: u8 = 1;
    pub(crate) const DYNAMIC: u8 = 2;
    pub(crate) const TABLE: u8 = 3;
    /// By another interface than an answer would leave by.
    pub(crate) const URPF_FAILED: u8 = 4;
    pub(crate) const RANGE: u8 = 5;
}

/// An address as a rule names it (`struct pf_addr_wrap`): an IPv4 one is
/// the first four bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Address {
    pub(crate) addr: [u8; 16],
    /// Its mask, or the last of a range.
    pub(crate) mask: [u8; 16],
    pub(crate) interface: Name<16>,
    pub(crate) table: Name<32>,
    /// `PF_ADDR_*`.
    pub(crate) kind: u8,
    /// `PFI_AFLAG_*`, for a dynamic one.
    pub(crate) flags: u8,
    /// How many addresses its table or interface has, for telling.
    pub(crate) count: u32,
}

impl Address {
    pub(crate) fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut a = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => a.addr = Value::read(d)?,
                2 => a.mask = Value::read(d)?,
                3 => a.interface = Value::read(d)?,
                4 => a.table = Value::read(d)?,
                5 => a.kind = Value::read(d)?,
                6 => a.flags = Value::read(d)?,
                _ => {}
            }
        }
        Ok(a)
    }

    pub(crate) fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        self.addr.write(m, 1);
        self.mask.write(m, 2);
        m.u8(5, self.kind);
        m.u8(6, self.flags);
        match self.kind {
            kind::DYNAMIC => {
                self.interface.write(m, 3);
                m.u32(8, self.count);
            }
            kind::TABLE => {
                self.table.write(m, 4);
                m.u32(7, self.count);
            }
            _ => {}
        }
        m.end_nest(at);
    }
}

/// The addresses and ports at one end (`struct pf_rule_addr`). Ports are in
/// the network's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct End {
    pub(crate) address: Address,
    pub(crate) ports: [u16; 2],
    pub(crate) not: u8,
    /// `PF_OP_*`.
    pub(crate) op: u8,
}

impl Value for End {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut e = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => e.address = Address::read(d)?,
                2 => e.ports[0] = Value::read(d)?,
                3 => e.ports[1] = Value::read(d)?,
                4 => e.not = Value::read(d)?,
                5 => e.op = Value::read(d)?,
                _ => {}
            }
        }
        Ok(e)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        self.address.write(m, 1);
        self.ports[0].write(m, 2);
        self.ports[1].write(m, 3);
        m.u8(4, self.not);
        m.u8(5, self.op);
        m.end_nest(at);
    }
}

impl End {
    /// `pf_validate_range`: whether the ports are ones there can be.
    fn is_valid(&self) -> bool {
        let [a, b] = self.ports.map(u16::from_be);
        match self.op {
            op::IRG => a < b,
            op::XRG | op::RRG => a <= b,
            _ => true,
        }
    }
}

/// `PF_OP_*`.
pub(crate) mod op {
    pub(crate) const IRG: u8 = 1;
    pub(crate) const EQ: u8 = 2;
    pub(crate) const NE: u8 = 3;
    pub(crate) const LT: u8 = 4;
    pub(crate) const LE: u8 = 5;
    pub(crate) const GT: u8 = 6;
    pub(crate) const GE: u8 = 7;
    pub(crate) const XRG: u8 = 8;
    pub(crate) const RRG: u8 = 9;
}

/// Users or groups (`struct pf_rule_uid`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ids {
    pub(crate) low: u32,
    pub(crate) high: u32,
    pub(crate) op: u8,
}

impl Value for Ids {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut i = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => i.low = Value::read(d)?,
                2 => i.high = Value::read(d)?,
                3 => i.op = Value::read(d)?,
                _ => {}
            }
        }
        Ok(i)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        m.u32(1, self.low);
        m.u32(2, self.high);
        m.u8(3, self.op);
        m.end_nest(at);
    }
}

/// `max-pkt-rate` (`struct pf_kthreshold`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rate {
    pub(crate) limit: u32,
    pub(crate) seconds: u32,
}

impl Value for Rate {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut r = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => r.limit = Value::read(d)?,
                2 => r.seconds = Value::read(d)?,
                _ => {}
            }
        }
        Ok(r)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        m.u32(1, self.limit);
        m.u32(2, self.seconds);
        m.u32(3, 0);
        m.end_nest(at);
    }
}

/// What a rule has addresses for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// `nat-to`.
    Nat = 0,
    /// `rdr-to`, and all that `nat`, `rdr` and `binat` rules do.
    Rdr = 1,
    /// `route-to` and its like.
    Route = 2,
}

pub(crate) const USES: usize = Use::Route as usize + 1;

/// How a pool chooses (`struct pf_kpool` without its addresses, which are a
/// [`Choice`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pool {
    pub(crate) key: [u8; 16],
    pub(crate) counter: [u8; 16],
    /// The entry of a table it begins after.
    pub(crate) index: u32,
    /// In the host's order; 0 and 0 to leave a port as it is.
    pub(crate) ports: [u16; 2],
    /// `PF_POOL_*`.
    pub(crate) options: u8,
    /// `struct pf_mape_portset`: the offset, and the length and the value of
    /// this host's own bits.
    pub(crate) mape: (u8, u8, u16),
}

impl Value for Pool {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut p = Self::default();
        for (ty, d) in attributes(b) {
            match ty {
                1 => p.key = Value::read(d)?,
                2 => p.counter = Value::read(d)?,
                3 => p.index = Value::read(d)?,
                4 => p.ports[0] = Value::read(d)?,
                5 => p.ports[1] = Value::read(d)?,
                6 => p.options = Value::read(d)?,
                7 => {
                    for (ty, d) in attributes(d) {
                        match ty {
                            1 => p.mape.0 = Value::read(d)?,
                            2 => p.mape.1 = Value::read(d)?,
                            3 => p.mape.2 = Value::read(d)?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(p)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        self.key.write(m, 1);
        self.counter.write(m, 2);
        m.u32(3, self.index);
        self.ports[0].write(m, 4);
        self.ports[1].write(m, 5);
        m.u8(6, self.options);
        let mape = m.nest(7);
        m.u8(1, self.mape.0);
        m.u8(2, self.mape.1);
        self.mape.2.write(m, 3);
        m.end_nest(mape);
        m.end_nest(at);
    }
}

/// `PF_RULE_MAX_LABEL_COUNT`.
pub(crate) const LABELS: usize = 5;

/// A rule's labels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Labels(pub(crate) [Name<64>; LABELS]);

impl Value for Labels {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut l = Self::default();
        let mut free = l.0.iter_mut();
        for (_, d) in attributes(b).filter(|(ty, _)| *ty == 1) {
            *free.next().ok_or(Errno::E2BIG)? = Value::read(d)?;
        }
        Ok(l)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        for l in self.0.iter().take_while(|l| !l.is_empty()) {
            l.write(m, 1);
        }
        m.end_nest(at);
    }
}

/// A rule's own timeouts, 0 where it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Timeouts(pub(crate) [u32; TIMEOUTS]);

impl Default for Timeouts {
    fn default() -> Self {
        Self([0; TIMEOUTS])
    }
}

impl Value for Timeouts {
    fn read(b: &[u8]) -> Result<Self, Errno> {
        let mut t = Self::default();
        let mut free = t.0.iter_mut();
        for (_, d) in attributes(b).filter(|(ty, _)| *ty == 1) {
            *free.next().ok_or(Errno::E2BIG)? = Value::read(d)?;
        }
        Ok(t)
    }

    fn write(&self, m: &mut Msg, ty: u16) {
        let at = m.nest(ty);
        for t in self.0 {
            m.u32(1, t);
        }
        m.end_nest(at);
    }
}

/// The settings of a rule: each with its attribute number (`PF_RT_*`) and
/// what it is. Reading, telling and storing them all follow this list.
macro_rules! settings {
    ($($name:ident: $t:ty = $ty:literal,)*) => {
        /// What `pfctl` says of a rule.
        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub(crate) struct Settings {
            $(pub(crate) $name: $t,)*
        }

        impl Settings {
            /// `rule_parser`.
            ///
            /// # Errors
            ///
            /// `EINVAL` for a value of the wrong size, `E2BIG` for too many
            /// labels or timeouts.
            pub(crate) fn read(b: &[u8]) -> Result<Self, Errno> {
                let mut s = Self::default();
                for (ty, d) in attributes(b) {
                    match ty {
                        $($ty => s.$name = Value::read(d)?,)*
                        // As older programs give them, in a byte.
                        45 => s.icmp_type = u16::from(<u8 as Value>::read(d)?),
                        46 => s.icmp_code = u16::from(<u8 as Value>::read(d)?),
                        _ => {}
                    }
                }
                Ok(s)
            }

            fn write(&self, m: &mut Msg) {
                // The bytes first: a reader takes the last it knows.
                m.u8(45, self.icmp_type.to_le_bytes()[0]);
                m.u8(46, self.icmp_code.to_le_bytes()[0]);
                $(self.$name.write(m, $ty);)*
            }
        }
    };
}

settings! {
    src: End = 1,
    dst: End = 2,
    ridentifier: u32 = 3,
    labels: Labels = 4,
    interface: Name<16> = 5,
    queue: Name<64> = 6,
    priority_queue: Name<64> = 7,
    tag: Name<64> = 8,
    tagged: Name<64> = 9,
    overload: Name<32> = 10,
    rdr: Pool = 11,
    fingerprint: u32 = 12,
    rtable: u32 = 13,
    timeouts: Timeouts = 14,
    max_states: u32 = 15,
    max_src_nodes: u32 = 16,
    max_src_states: u32 = 17,
    max_src_rate_limit: u32 = 18,
    max_src_rate_seconds: u32 = 19,
    dummynet_pipe: u16 = 20,
    dummynet_return: u16 = 21,
    dummynet_flags: u32 = 22,
    probability: u32 = 24,
    return_icmp: u16 = 27,
    return_icmp6: u16 = 28,
    max_mss: u16 = 29,
    scrub_flags: u16 = 30,
    users: Ids = 31,
    groups: Ids = 32,
    flags: u32 = 33,
    action: u8 = 34,
    direction: u8 = 35,
    log: u8 = 36,
    log_interface: u8 = 37,
    quick: u8 = 38,
    not_interface: u8 = 39,
    not_tagged: u8 = 40,
    nat_pass: u8 = 41,
    keep_state: u8 = 42,
    family: u8 = 43,
    proto: u8 = 44,
    tcp_flags: u8 = 47,
    tcp_flag_set: u8 = 48,
    min_ttl: u8 = 49,
    allow_options: u8 = 50,
    route: u8 = 51,
    return_ttl: u8 = 52,
    tos: u8 = 53,
    set_tos: u8 = 54,
    flush: u8 = 57,
    priority: u8 = 58,
    set_priority: u8 = 59,
    set_priority_reply: u8 = 60,
    divert_address: [u8; 16] = 61,
    divert_port: u16 = 62,
    received_on: Name<16> = 73,
    max_src_connections: u32 = 74,
    nat: Pool = 75,
    new_family: u8 = 76,
    route_pool: Pool = 77,
    not_received_on: u8 = 78,
    rate: Rate = 82,
    max_packet_size: u16 = 83,
    icmp_type: u16 = 84,
    icmp_code: u16 = 85,
}

/// The largest ICMP type (`ICMP_MAXTYPE`).
const MAX_ICMP: u16 = 40;

/// `PFSTATE_SETPRIO` in `scrub_flags`, and `PF_PRIO_MAX`.
pub(crate) const SET_PRIORITY: u16 = 0x200;
const MAX_PRIORITY: u8 = 7;

/// `-1`: the packet's own routing table.
pub(crate) const OWN_TABLE: u32 = u32::MAX;

impl Pool {
    pub(crate) fn is_sticky(&self) -> bool {
        self.options & pools::STICKY != 0
    }
}

impl Settings {
    pub(crate) fn pool(&self, u: Use) -> &Pool {
        match u {
            Use::Nat => &self.nat,
            Use::Rdr => &self.rdr,
            Use::Route => &self.route_pool,
        }
    }

    /// `pf_ioctl_addrule`'s checks of a rule by itself. One that asks for
    /// what is not here yet is refused: accepted and not acted on, it would
    /// leave its writer believing in a protection there is not.
    ///
    /// # Errors
    ///
    /// `EINVAL` for ports or a type that cannot be, `EPFNOSUPPORT` for a
    /// family, `EOPNOTSUPP` for something not here.
    pub(crate) fn check(&self) -> Result<(), Errno> {
        if self.return_icmp >> 8 > MAX_ICMP {
            return Err(Errno::EINVAL);
        }
        // `pf_rule_checkaf`: from one version to the other.
        let to = match self.family {
            INET => INET6,
            INET6 => INET,
            0 => 0,
            _ => return Err(Errno::EPFNOSUPPORT),
        };
        let across = self.flags & flag::AF_TO != 0;
        if across && (to == 0 || self.new_family != to) || !across && self.new_family != 0 {
            return Err(Errno::EPFNOSUPPORT);
        }
        // A `match` rule cannot (FreeBSD's kernel stops at one).
        if across && self.action == action::MATCH {
            return Err(Errno::EINVAL);
        }
        if !self.src.is_valid() || !self.dst.is_valid() {
            return Err(Errno::EINVAL);
        }
        if let Some(what) = self.missing() {
            net::log(4, &alloc::format!("pf: {what} is not supported yet"));
            return Err(Errno::EOPNOTSUPP);
        }
        let prios = [self.set_priority, self.set_priority_reply];
        if self.scrub_flags & SET_PRIORITY != 0 && prios.iter().any(|p| *p > MAX_PRIORITY)
            || [&self.src, &self.dst]
                .iter()
                .any(|e| e.address.kind > kind::RANGE)
        {
            return Err(Errno::EINVAL);
        }
        if self.rtable != OWN_TABLE && self.rtable > 0 && self.rtable >= net::numfibs() {
            return Err(Errno::EBUSY);
        }
        Ok(())
    }

    /// What it asks for that is not here.
    fn missing(&self) -> Option<&'static str> {
        const KNOWN: u32 = flag::RETURN_RST
            | flag::FRAGMENT
            | flag::RETURN_ICMP
            | flag::RETURN
            | flag::NO_SYNC
            | flag::SOURCES
            | flag::BY_RULE
            | flag::NO_DF
            | flag::NOT_REASSEMBLED
            | flag::RANDOM_ID
            | flag::REASSEMBLE_TCP
            | flag::SET_TOS
            | flag::IF_BOUND
            | flag::SLOPPY
            | flag::ALLOW_RELATED
            | flag::AF_TO;
        [
            (self.flags & !KNOWN != 0, "an option of a rule"),
            (self.dummynet_pipe | self.dummynet_return != 0, "dnpipe"),
            (self.divert_port != 0, "divert-to"),
            (!self.queue.is_empty(), "queue"),
        ]
        .into_iter()
        .find_map(|(asked, what)| asked.then_some(what))
    }
}

/// A call of an anchor (`pf_kanchor_setup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Call {
    /// The anchor's path from the main one.
    pub(crate) path: Vec<u8>,
    /// 0 if it was named from the main one; else how many steps up from the
    /// rule's own, and one.
    pub(crate) relative: u8,
    /// All the anchors in it, in turn.
    pub(crate) each: bool,
}

impl Call {
    /// What `name` means in a rule of the anchor at `from`; `None` for a
    /// rule that calls none.
    ///
    /// # Errors
    ///
    /// `EINVAL` for a name above the main one, or of it.
    pub(crate) fn of(name: &[u8], from: &[u8]) -> Result<Option<Self>, Errno> {
        if name.is_empty() {
            return Ok(None);
        }
        let mut relative = 0;
        let mut path = Vec::new();
        if let Some(n) = name.strip_prefix(b"/") {
            path.extend_from_slice(n);
        } else {
            relative = 1u8;
            let mut name = name;
            path.extend_from_slice(from);
            while let Some(n) = name.strip_prefix(b"../") {
                if path.is_empty() {
                    return Err(Errno::EINVAL);
                }
                path.truncate(path.iter().rposition(|&c| c == b'/').unwrap_or(0));
                relative = relative.checked_add(1).ok_or(Errno::EINVAL)?;
                name = n;
            }
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(name);
        }
        let each = path.ends_with(b"/*");
        if each {
            path.truncate(path.len() - 2);
        }
        // As the tree has it, or the call would lead nowhere.
        let path = normal(&path).to_vec();
        if path.is_empty() || path.len() >= PATH {
            return Err(Errno::EINVAL);
        }
        Ok(Some(Self {
            path,
            relative,
            each,
        }))
    }

    /// `pf_kanchor_copyout`: its name in a rule of the anchor at `from`.
    pub(crate) fn name(&self, from: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        if self.relative == 0 {
            out.push(b'/');
            out.extend_from_slice(&self.path);
        } else {
            let mut base = from;
            for _ in 1..self.relative {
                base = &base[..base.iter().rposition(|&c| c == b'/').unwrap_or(0)];
                out.extend_from_slice(b"../");
            }
            let skip = if base.is_empty() { 0 } else { base.len() + 1 };
            out.extend_from_slice(self.path.get(skip..).unwrap_or(&[]));
        }
        if self.each {
            out.extend_from_slice(if out.is_empty() { b"*" } else { b"/*" });
        }
        out
    }
}

/// What is counted of a rule, by place in [`Tally`].
#[derive(Clone, Copy, Debug)]
enum Count {
    Evaluations = 0,
    /// In, then out.
    Packets = 1,
    Bytes = 3,
    /// States it made that are there, and all it made.
    States = 5,
    StatesMade = 6,
}

const COUNTS: usize = Count::StatesMade as usize + 1;

/// What a rule did.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    counts: PerCpuStats<COUNTS>,
    /// The uptime when it last matched, and 1; 0 for never.
    last: AtomicU64,
    rated: Rated,
    sources: [AtomicU64; sources::USES],
}

/// How many packets matched lately, for `max-pkt-rate` (`struct
/// counter_rate`).
#[derive(Debug, Default)]
pub(crate) struct Rated {
    /// When the period began, in milliseconds of uptime.
    since: AtomicU64,
    packets: AtomicU64,
}

impl Rated {
    /// `counter_ratecheck`: counts one more, and whether that is not more
    /// than `r` allows.
    pub(crate) fn may(&self, r: Rate, now: u64) -> bool {
        // Relaxed: at worst two periods that begin at once are one packet
        // off.
        let since = self.since.load(Ordering::Relaxed);
        if now.wrapping_sub(since) >= u64::from(r.seconds) * 1000
            && self
                .since
                .compare_exchange(since, now, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.packets.store(0, Ordering::Relaxed);
        }
        self.packets.fetch_add(1, Ordering::Relaxed) < u64::from(r.limit)
    }
}

impl Rated {
    /// `counter_rate_get`: how many there were in this period.
    pub(crate) fn lately(&self, r: Rate, now: u64) -> u32 {
        let since = self.since.load(Ordering::Relaxed);
        if now.wrapping_sub(since) > u64::from(r.seconds) * 1000 {
            return 0;
        }
        u32::try_from(self.packets.load(Ordering::Relaxed)).unwrap_or(u32::MAX)
    }
}

impl Tally {
    /// How many sources it has for `u`.
    pub(crate) fn sources(&self, u: For) -> u64 {
        self.sources[u as usize].load(Ordering::Relaxed)
    }

    pub(crate) fn source_made(&self, u: For) {
        self.sources[u as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn source_gone(&self, u: For) {
        self.sources[u as usize].fetch_sub(1, Ordering::Relaxed);
    }

    /// What there is to tell of an Ethernet rule: how often it was looked at,
    /// the packets and the bytes in and out, and when it last matched.
    pub(crate) fn frames(&self) -> (u64, [u64; 2], [u64; 2], u64) {
        let two = |c: Count| [0, 1].map(|way| self.counts.get(c as usize + way));
        (
            self.counts.get(Count::Evaluations as usize),
            two(Count::Packets),
            two(Count::Bytes),
            // Relaxed: for display.
            self.last(),
        )
    }

    /// All but the states that are there.
    pub(crate) fn clear(&self) {
        for i in (0..COUNTS).filter(|i| *i != Count::States as usize) {
            self.counts.clear_word(i);
        }
    }

    /// A packet was compared with it.
    pub(crate) fn evaluated(&self) {
        self.counts.add(Count::Evaluations as usize, 1);
    }

    /// It let a connection begin, or one it let begin is forgotten.
    pub(crate) fn state_made(&self) {
        self.counts.add(Count::States as usize, 1);
        self.counts.add(Count::StatesMade as usize, 1);
    }

    pub(crate) fn state_gone(&self) {
        self.counts.sub(Count::States as usize, 1);
    }

    /// The time of day it was at the last packet, 0 for none.
    fn last(&self) -> u64 {
        // Relaxed: for display.
        let Some(at) = self.last.load(Ordering::Relaxed).checked_sub(1) else {
            return 0;
        };
        let ago = net::uptime().saturating_sub(at);
        u64::try_from(net::realtime()).map_or(0, |now| now.saturating_sub(ago))
    }

    /// It decided about a packet of `len` bytes (`pf_rule_counters_inc`).
    pub(crate) fn matched(&self, out: bool, len: u32, now: u64) {
        let way = usize::from(out);
        self.counts.add_all([
            (Count::Packets as usize + way, 1),
            (Count::Bytes as usize + way, u64::from(len)),
        ]);
        // Relaxed: for display; written only when it changes, as every CPU
        // shares it.
        let now = now + 1;
        if self.last.load(Ordering::Relaxed) != now {
            self.last.store(now, Ordering::Relaxed);
        }
    }
}

/// A rule in a set (`struct pf_krule`).
#[derive(Debug)]
pub(crate) struct Rule {
    pub(crate) set: Settings,
    /// Its place in its set.
    pub(crate) number: u32,
    pub(crate) call: Option<Call>,
    /// The tables its source and destination name.
    pub(crate) tables: [Option<Arc<Table>>; 2],
    /// Where it puts who is over its limits.
    pub(crate) overload: Option<Arc<Table>>,
    /// The addresses it translates and routes to, by [`Use`].
    pub(crate) pools: [Choice; USES],
    /// The tag it gives, and the one it asks for.
    pub(crate) tag: Option<Arc<Tag>>,
    pub(crate) tagged: Option<Arc<Tag>>,
    /// Who loaded it.
    pub(crate) user: u32,
    pub(crate) port: u32,
    pub(crate) did: Tally,
    /// What tells it from others, for `set keepcounters`.
    pub(crate) digest: [u8; 16],
}

impl Rule {
    pub(crate) fn new(set: Settings, number: u32, call: Option<Call>, by: (u32, u32)) -> Self {
        Self::pooled(set, number, call, by, Default::default())
    }

    /// One with addresses.
    pub(crate) fn pooled(
        set: Settings,
        number: u32,
        call: Option<Call>,
        by: (u32, u32),
        members: [Vec<Member>; USES],
    ) -> Self {
        let [nat, rdr, route] = members;
        let pools = [
            Choice::new(nat, &set.nat),
            Choice::new(rdr, &set.rdr),
            Choice::new(route, &set.route_pool),
        ];
        let mut r = Self {
            pools,
            set,
            number,
            call,
            tables: [None, None],
            overload: None,
            tag: None,
            tagged: None,
            user: by.0,
            port: by.1,
            did: Tally::default(),
            digest: [0; 16],
        };
        let mut h = Md5::new();
        r.hash(&mut h);
        r.digest = h.finish();
        r
    }

    /// The rule for what no other is about, which passes
    /// (`V_pf_default_rule`).
    pub(crate) fn fallback() -> Arc<Self> {
        let set = Settings {
            rtable: OWN_TABLE,
            ..Settings::default()
        };
        Arc::new(Self::new(set, u32::MAX, None, (0, 0)))
    }

    /// Every table it names.
    pub(crate) fn all_tables(&self) -> impl Iterator<Item = &Arc<Table>> {
        let members = self.pools.iter().flat_map(|p| &p.members);
        let own = self.tables.iter().chain([&self.overload]).flatten();
        own.chain(members.filter_map(|m| m.table.as_ref()))
    }

    /// Whether it translates by itself, being of the kinds before the filter
    /// rules (`nat`, `binat`, `rdr`).
    pub(crate) fn is_translation(&self) -> bool {
        matches!(self.set.action, action::NAT | action::BINAT | action::RDR)
    }

    /// `pf_handle_getrule`'s reply, for a rule of the anchor at `from` whose
    /// tables hold so many addresses, all ones for one that is not there.
    pub(crate) fn tell(&self, m: &mut Msg, from: &[u8], held: [u32; 2]) {
        let mut set = self.set.clone();
        (set.src.address.count, set.dst.address.count) = (held[0], held[1]);
        set.write(m);
        m.u32(23, self.number);
        m.u32(25, self.user);
        m.u32(26, self.port);
        let (relative, each) = self
            .call
            .as_ref()
            .map_or((0, false), |c| (c.relative, c.each));
        m.u8(55, relative);
        m.u8(56, u8::from(each));
        // `PF_RT_PACKETS_IN` to `PF_RT_BYTES_OUT`, `PF_RT_EVALUATIONS`,
        // `PF_RT_STATES_CUR` and `PF_RT_STATES_TOTAL`.
        for (ty, c) in [
            (63, 1),
            (64, 2),
            (65, 3),
            (66, 4),
            (67, 0),
            (69, 5),
            (70, 6),
        ] {
            m.attr(ty, &self.did.counts.get(c).to_ne_bytes());
        }
        // Relaxed: for display.
        m.attr(68, &self.did.last().to_ne_bytes());
        // Source nodes: all, and by what they are for.
        let [a, b, c] = [For::Limit, For::Nat, For::Route].map(|u| self.did.sources(u));
        for (ty, n) in [(71, a + b + c), (79, a), (80, b), (81, c)] {
            m.attr(ty, &n.to_ne_bytes());
        }
        let name = self.call.as_ref().map(|c| c.name(from));
        m.string(72, name.as_deref().unwrap_or(&[]));
    }

    /// Whether one more packet of it is within its `max-pkt-rate`.
    pub(crate) fn may(&self, now: fn() -> u64) -> bool {
        self.set.rate.limit == 0 || self.did.rated.may(self.set.rate, now())
    }

    /// How many of its states there are.
    pub(crate) fn states(&self) -> u64 {
        self.did.counts.get(Count::States as usize)
    }

    /// `pf_krule_clear_counters`: all but the states that are there.
    pub(crate) fn clear(&self) {
        self.did.clear();
    }

    /// `set keepcounters`: goes on from where `old` was.
    pub(crate) fn continue_from(&self, old: &Self) {
        for i in Count::Evaluations as usize..Count::States as usize {
            self.did.counts.add(i, old.did.counts.get(i));
        }
    }

    /// `pf_hash_rule_rolling`: over the very bytes FreeBSD takes, as the sum
    /// is shown (`Checksum`) and compared between machines.
    pub(crate) fn hash(&self, h: &mut Md5) {
        let s = &self.set;
        for e in [&s.src, &s.dst] {
            let a = &e.address;
            h.update(&[a.kind]);
            match a.kind {
                kind::DYNAMIC => {
                    h.update(&padded::<16>(a.interface.bytes()));
                    h.update(&[a.flags]);
                }
                kind::TABLE => h.update(&padded::<32>(a.table.bytes())),
                kind::MASK | kind::RANGE => {
                    h.update(&a.addr);
                    h.update(&a.mask);
                }
                _ => {}
            }
            h.update(&e.ports[0].to_ne_bytes());
            h.update(&e.ports[1].to_ne_bytes());
            h.update(&[e.not, e.op]);
        }
        for l in &s.labels.0 {
            h.update(l.bytes());
        }
        h.update(&s.ridentifier.to_be_bytes());
        for n in [
            s.interface.bytes(),
            s.received_on.bytes(),
            s.queue.bytes(),
            s.priority_queue.bytes(),
            s.tag.bytes(),
            s.tagged.bytes(),
            s.overload.bytes(),
        ] {
            h.update(n);
        }
        for (u, next_hop) in [(Use::Nat, 0), (Use::Rdr, 0), (Use::Route, INET6)] {
            let p = s.pool(u);
            if let Some(m) = self.pools[u as usize].members.first() {
                h.update(&m.raw());
                h.update(m.interface.bytes());
                h.update(&[m.family]);
            }
            h.update(&p.key);
            h.update(&p.counter);
            h.update(&[p.mape.0, p.mape.1]);
            h.update(&p.mape.2.to_be_bytes());
            h.update(&p.index.to_be_bytes());
            h.update(&p.ports[0].to_be_bytes());
            h.update(&p.ports[1].to_be_bytes());
            h.update(&[p.options, next_hop]);
        }
        for v in [s.rate.limit, s.rate.seconds, s.fingerprint, s.rtable] {
            h.update(&v.to_be_bytes());
        }
        for t in s.timeouts.0 {
            h.update(&t.to_be_bytes());
        }
        for v in [
            s.max_states,
            s.max_src_nodes,
            s.max_src_states,
            s.max_src_connections,
            s.max_src_rate_limit,
            s.max_src_rate_seconds,
        ] {
            h.update(&v.to_be_bytes());
        }
        // Given to the hash as 32 bits whose first half is this.
        h.update(&s.max_packet_size.to_be_bytes());
        // The queues' numbers, without ALTQ.
        h.update(&[0; 4]);
        h.update(&s.dummynet_pipe.to_be_bytes());
        h.update(&s.dummynet_return.to_be_bytes());
        h.update(&s.dummynet_flags.to_be_bytes());
        h.update(&s.probability.to_be_bytes());
        // The tags' numbers are not in it here: they are given out as rules
        // are loaded, and the names are in it above.
        for v in [
            s.return_icmp,
            s.return_icmp6,
            s.max_mss,
            0,
            0,
            s.scrub_flags,
        ] {
            h.update(&v.to_be_bytes());
        }
        for i in [&s.users, &s.groups] {
            h.update(&[i.op]);
            h.update(&i.low.to_be_bytes());
            h.update(&i.high.to_be_bytes());
        }
        h.update(&s.flags.to_be_bytes());
        // Whether anything still refers to it: not yet.
        h.update(&[0; 4]);
        let (relative, each) = self
            .call
            .as_ref()
            .map_or((0, false), |c| (c.relative, c.each));
        h.update(&[
            s.action,
            s.direction,
            s.log,
            s.log_interface,
            s.quick,
            s.not_interface,
            s.not_tagged,
            s.nat_pass,
            s.keep_state,
            s.family,
            s.proto,
        ]);
        h.update(&s.icmp_type.to_be_bytes());
        h.update(&s.icmp_code.to_be_bytes());
        h.update(&[
            s.tcp_flags,
            s.tcp_flag_set,
            s.min_ttl,
            s.allow_options,
            s.route,
            s.return_ttl,
            s.tos,
            s.set_tos,
            relative,
            u8::from(each),
            s.flush,
            s.priority,
            s.set_priority,
            s.set_priority_reply,
            s.new_family,
            s.not_received_on,
        ]);
        h.update(&s.divert_address);
        h.update(&s.divert_port.to_be_bytes());
        if let Some(c) = &self.call {
            h.update(&c.path);
        }
    }
}

/// `b` in a field of `N` bytes.
pub(crate) fn padded<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    for (o, b) in out.iter_mut().zip(b) {
        *o = *b;
    }
    out
}
