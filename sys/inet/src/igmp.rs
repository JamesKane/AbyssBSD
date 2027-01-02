// SPDX-License-Identifier: BSD-2-Clause
//! IGMP, a host's side of it: the IPv4 groups each interface has joined
//! (`struct in_multi`), the IGMPv3 reports of joins and leaves, sent as many
//! times as the network's robustness asks, and the answers to a router's
//! queries (RFC 3376), falling back to IGMPv2 and IGMPv1 while a querier of
//! that version is heard. Everything is sent with TTL 1 and the Router Alert
//! option. Timers run in IGMP's fast ticks, five a second. A received
//! message goes on to the raw sockets that want it (a multicast router's).
//!
//! Every join is for any source, so a query about particular sources asks
//! about none that are kept. An interface takes
//! `net.inet.igmp.default_version` when it first joins a group or hears a
//! query, where FreeBSD takes it when the interface is made.
//!
//! Behavior reference: sys/netinet/igmp.c (`igmp_input`,
//! `igmp_input_v1_query`, `igmp_input_v2_query`, `igmp_input_v3_query`,
//! `igmp_input_v1_report`, `igmp_input_v2_report`, `igmp_initial_join`,
//! `igmp_final_leave`, `igmp_fasttimo_vnet`, `igmp_slowtimo_vnet`,
//! `igmp_set_version`, `igmp_v3_cancel_link_timers`,
//! `igmp_v3_dispatch_general_query`, `igmp_v1v2_queue_report`,
//! `igmp_v3_encap_report`, `igmp_intr`, `igmp_isgroupreported`),
//! sys/netinet/in_mcast.c (`in_joingroup`, `in_leavegroup`).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use abi::net::iff;
use mbuf::Packet;
use net::addr::{is_multicast4, v4_of};
use net::{Family, Vnet};

use crate::cksum;
use crate::ip::{self, HDR_LEN, Ip};
use crate::state::{self, State, on};

/// Message types (`IGMP_*`).
const QUERY: u8 = 0x11;
const V1_REPORT: u8 = 0x12;
const DVMRP: u8 = 0x13;
const V2_REPORT: u8 = 0x16;
const V2_LEAVE: u8 = 0x17;
const V3_REPORT: u8 = 0x22;
/// Group records' types: `MODE_IS_EXCLUDE`, `CHANGE_TO_INCLUDE_MODE`,
/// `CHANGE_TO_EXCLUDE_MODE`.
const IS_EX: u8 = 2;
const TO_IN: u8 = 3;
const TO_EX: u8 = 4;
/// `INADDR_ALLHOSTS_GROUP`, `INADDR_ALLRTRS_GROUP`,
/// `INADDR_ALLRPTS_GROUP`.
const ALLHOSTS: [u8; 4] = [224, 0, 0, 1];
const ALLRTRS: [u8; 4] = [224, 0, 0, 2];
const ALLRPTS: [u8; 4] = [224, 0, 0, 22];
/// `IPTOS_PREC_INTERNETCONTROL`.
const TOS_INTERNETCONTROL: u8 = 0xc0;
/// `IGMP_MINLEN`, `IGMP_V3_QUERY_MINLEN`.
const MINLEN: usize = 8;
const V3_QUERY_MINLEN: usize = 12;
/// A report's header, one group's record in it, and the Router Alert option.
const REPORT_LEN: usize = 8;
const RECORD_LEN: usize = 8;
const ALERT_LEN: usize = 4;
/// `IGMP_FASTHZ`: fast ticks a second; one tick in nanoseconds.
const FASTHZ: u32 = 5;
const SEC: u64 = 1_000_000_000;
const TICK: u64 = SEC / FASTHZ as u64;
/// `IGMP_TIMER_SCALE`: queries' delays are in tenths of a second.
const TIMER_SCALE: u32 = 10;
/// `IGMP_RV_INIT`, `IGMP_QI_INIT`, `IGMP_QRI_INIT`, `IGMP_URI_INIT`,
/// `IGMP_V1V2_MAX_RI` (seconds).
const RV_INIT: u32 = 2;
const QI_INIT: u32 = 125;
const QRI_INIT: u32 = 10;
const URI_INIT: u32 = 3;
const V1V2_MAX_RI: u32 = 10;

/// The IGMP version an interface speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Version {
    V1,
    V2,
    V3,
}

/// A group's state (`IGMP_*_MEMBER`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Member {
    /// Not reported (loopback, all hosts).
    Silent,
    /// We reported last.
    Idle,
    /// Another host did, in IGMPv2.
    Lazy,
    /// Another did, and no query has come since.
    Sleeping,
    /// One has.
    Awakening,
    /// IGMPv3: a member; older: the next report is ours to send.
    Reporting,
    /// IGMPv3: a query for the group waits for its answer.
    QueryPending,
    /// IGMPv3: leaving, its last reports still to go.
    Leaving,
}

/// A group an interface joined (`struct in_multi`).
#[derive(Clone, Copy, Debug)]
struct Group {
    ifindex: u16,
    addr: [u8; 4],
    refs: u32,
    state: Member,
    /// Fast ticks to a query's answer (`inm_timer`), and to the next
    /// state-change report (`inm_sctimer`) with those left to send
    /// (`inm_scrv`).
    timer: u32,
    sctimer: u32,
    scrv: u32,
}

/// An interface's IGMP state (`struct igmp_ifsoftc`).
#[derive(Clone, Copy, Debug)]
struct IgmpIf {
    ifindex: u16,
    version: Version,
    /// Robustness, query interval, query response interval (tenths of a
    /// second once a query told it, as FreeBSD keeps it).
    rv: u32,
    qi: u32,
    qri: u32,
    /// Fast ticks to the answer of a general query (`igi_v3_timer`).
    v3_timer: u32,
    /// When an older querier is taken to be gone, nanoseconds; 0 for none
    /// heard (`igi_v1_timer`, `igi_v2_timer`).
    v1_until: u64,
    v2_until: u64,
}

/// A VNET's IGMP state.
#[derive(Debug)]
pub(crate) struct Igmp {
    groups: Vec<Group>,
    ifs: Vec<IgmpIf>,
    /// When the next fast tick is due, 0 while no timer runs.
    tick_at: u64,
}

/// A message to send, once the lock is let go.
enum Send {
    /// An IGMPv1 or IGMPv2 message of a type about a group.
    Old(u8, [u8; 4]),
    /// An IGMPv3 report of records.
    V3(Vec<(u8, [u8; 4])>),
}

/// `IGMP_RANDOM_DELAY`: 1 to `x` ticks.
fn random_delay(x: u32) -> u32 {
    crate::random() % x.max(1) + 1
}

/// A query's 8-bit time: a number, or a mantissa and an exponent
/// (`IGMP_MANT`, `IGMP_EXP`).
const fn time_of(code: u8) -> u32 {
    let c = code as u32;
    if c < 128 {
        c
    } else {
        ((c & 0x0f) | 0x10) << (((c >> 4) & 7) + 3)
    }
}

impl Igmp {
    pub(crate) const fn new() -> Self {
        Self {
            groups: Vec::new(),
            ifs: Vec::new(),
            tick_at: 0,
        }
    }

    /// The next fast tick, `u64::MAX` for none.
    pub(crate) const fn next_tick(&self) -> u64 {
        if self.tick_at == 0 {
            u64::MAX
        } else {
            self.tick_at
        }
    }

    /// Interface `ifindex`'s state, with an older querier that has not been
    /// heard for long enough forgotten (`igmp_v1v2_process_querier_timers`).
    fn igi(&mut self, conf: &state::Conf, ifindex: u16, now: u64) -> &mut IgmpIf {
        let default = conf.igmp_version.load(Ordering::Relaxed);
        let at = self.ifs.iter().position(|i| i.ifindex == ifindex);
        let at = at.unwrap_or_else(|| {
            self.ifs.push(IgmpIf {
                ifindex,
                version: match default {
                    1 => Version::V1,
                    2 => Version::V2,
                    _ => Version::V3,
                },
                rv: RV_INIT,
                qi: QI_INIT,
                qri: QRI_INIT,
                v3_timer: 0,
                v1_until: 0,
                v2_until: 0,
            });
            self.ifs.len() - 1
        });
        let i = &mut self.ifs[at];
        for (until, enabled) in [
            (&mut i.v1_until, &conf.igmp_v1enable),
            (&mut i.v2_until, &conf.igmp_v2enable),
        ] {
            if *until <= now || default == 3 && !on(enabled) {
                *until = 0;
            }
        }
        if i.v1_until == 0 && i.v2_until == 0 && default == 3 {
            i.version = Version::V3;
        }
        i
    }

    /// `igmp_set_version`, for a querier of version `v` just heard:
    /// `igmp_v3_cancel_link_timers` if it is a change.
    fn heard(&mut self, conf: &state::Conf, ifindex: u16, v: Version, now: u64) {
        let i = self.igi(conf, ifindex, now);
        // RFC 3376 8.12, the "Older Version Querier Present" time.
        let until = now + u64::from(i.rv * i.qi + i.qri) * SEC;
        (i.v1_until, i.v2_until) = match v {
            Version::V1 => (until, 0),
            Version::V2 => (0, until),
            Version::V3 => return,
        };
        if i.version == v {
            return;
        }
        i.version = v;
        i.v3_timer = 0;
        self.groups
            .retain(|g| g.ifindex != ifindex || g.state != Member::Leaving);
        for g in self.groups.iter_mut().filter(|g| g.ifindex == ifindex) {
            if g.state == Member::QueryPending {
                g.state = Member::Reporting;
            }
            g.timer = 0;
            g.sctimer = 0;
            g.scrv = 0;
        }
    }

    /// The group `addr` that `ifindex` is in (`inm_lookup`).
    fn find(&mut self, ifindex: u16, addr: [u8; 4]) -> Option<&mut Group> {
        self.groups
            .iter_mut()
            .find(|g| g.ifindex == ifindex && g.addr == addr && g.refs > 0)
    }

    /// Starts the fast ticks if they are not running.
    fn run(&mut self) {
        if self.tick_at == 0 {
            self.tick_at = crate::now() + TICK;
            crate::nd6::arm(self.tick_at);
        }
    }

    /// `igmp_input_v1_query`, `igmp_input_v2_query`.
    fn old_query(&mut self, conf: &state::Conf, ifindex: u16, dst: [u8; 4], code: u8, g: [u8; 4]) {
        let now = crate::now();
        let general = g == [0; 4];
        let v = if code == 0 { Version::V1 } else { Version::V2 };
        if general && dst != ALLHOSTS || !general && v == Version::V1 {
            return;
        }
        // While an IGMPv1 querier is there, IGMPv2's are not listened to.
        if v == Version::V2 && self.igi(conf, ifindex, now).version == Version::V1 {
            return;
        }
        self.heard(conf, ifindex, v, now);
        let mut started = false;
        let about = |x: &&mut Group| x.ifindex == ifindex && (general || x.addr == g);
        for x in self.groups.iter_mut().filter(about) {
            let within = match v {
                Version::V1 if x.timer != 0 => continue,
                Version::V1 => V1V2_MAX_RI * FASTHZ,
                _ => (u32::from(code) * FASTHZ / TIMER_SCALE).max(1),
            };
            match x.state {
                Member::Silent | Member::Leaving => continue,
                Member::Reporting if x.timer != 0 && x.timer <= within => continue,
                Member::Sleeping if v == Version::V2 => {
                    x.state = Member::Awakening;
                    continue;
                }
                _ => {}
            }
            x.state = Member::Reporting;
            x.timer = random_delay(within);
            started = true;
        }
        if started {
            self.run();
        }
    }

    /// `igmp_input_v3_query`, of the message `q`.
    fn v3_query(
        &mut self,
        conf: &state::Conf,
        ifindex: u16,
        dst: [u8; 4],
        q: &[u8; V3_QUERY_MINLEN],
    ) {
        let addr = [q[4], q[5], q[6], q[7]];
        let sources = u16::from_be_bytes([q[10], q[11]]);
        let general = addr == [0; 4];
        if general && (dst != ALLHOSTS || sources > 0) {
            return;
        }
        let maxresp = time_of(q[1]);
        let within = (maxresp * FASTHZ / TIMER_SCALE).max(1);
        let i = self.igi(conf, ifindex, crate::now());
        // An older querier's time is not over yet.
        if i.version != Version::V3 {
            return;
        }
        // Never less than 2 on the wire.
        let rv = u32::from(q[8] & 7);
        i.rv = if rv < 2 { RV_INIT } else { rv };
        i.qi = time_of(q[9]);
        i.qri = maxresp;
        // The answer to a general query that goes sooner answers this one.
        if i.v3_timer != 0 && i.v3_timer < within {
            return;
        }
        if general {
            i.v3_timer = random_delay(within);
            return self.run();
        }
        let Some(g) = self.find(ifindex, addr) else {
            return;
        };
        g.timer = match g.state {
            Member::QueryPending => random_delay(g.timer.min(within)),
            // Of these sources none is one we keep.
            Member::Reporting if sources > 0 => return,
            Member::Reporting => random_delay(within),
            _ => return,
        };
        g.state = Member::QueryPending;
        self.run();
    }

    /// Another host's report of group `addr` (`igmp_input_v1_report`,
    /// `igmp_input_v2_report`): ours need not be sent. In IGMPv3 mode it
    /// changes nothing: `igmp_v3_suppress_group_record`, which
    /// `net.inet.igmp.legacysupp` asks for, never gets past its first test.
    fn report_heard(&mut self, conf: &state::Conf, ifindex: u16, v: Version, addr: [u8; 4]) {
        let mode = self.igi(conf, ifindex, crate::now()).version;
        let Some(g) = self.find(ifindex, addr) else {
            return;
        };
        if mode == Version::V3 {
            return;
        }
        g.timer = 0;
        g.state = match (v, g.state) {
            (_, s @ (Member::Silent | Member::QueryPending | Member::Leaving)) => s,
            (Version::V1, Member::Reporting) if mode == Version::V1 => Member::Lazy,
            (Version::V1, _) | (_, Member::Sleeping) => Member::Sleeping,
            _ => Member::Lazy,
        };
    }

    /// One fast tick (`igmp_fasttimo_vnet`): what is to be sent, and by
    /// which interface.
    fn tick(&mut self, conf: &state::Conf, now: u64) -> Vec<(u16, Send)> {
        let mut out = Vec::new();
        let mut running = false;
        let ifs: Vec<u16> = self.ifs.iter().map(|i| i.ifindex).collect();
        for ifindex in ifs {
            let i = self.igi(conf, ifindex, now);
            let version = i.version;
            let mut general = false;
            if i.v3_timer > 0 {
                i.v3_timer -= 1;
                general = i.v3_timer == 0;
                running |= !general;
            }
            let again = random_delay(URI_INIT * FASTHZ);
            let (mut answers, mut changes) = (Vec::new(), Vec::new());
            self.groups.retain_mut(|g| {
                if g.ifindex != ifindex {
                    return true;
                }
                // `igmp_v3_dispatch_general_query`.
                if general
                    && !matches!(
                        g.state,
                        Member::Silent | Member::QueryPending | Member::Leaving
                    )
                {
                    g.state = Member::Reporting;
                    answers.push((IS_EX, g.addr));
                }
                let mut over = |t: &mut u32| {
                    let was = *t;
                    *t = was.saturating_sub(1);
                    running |= *t > 0;
                    was == 1
                };
                let answer = over(&mut g.timer);
                if version != Version::V3 {
                    if answer && g.state == Member::Reporting {
                        g.state = Member::Idle;
                        out.push((ifindex, Send::Old(report_type(version), g.addr)));
                    }
                    return true;
                }
                let change = over(&mut g.sctimer);
                if answer && g.state == Member::QueryPending {
                    answers.push((IS_EX, g.addr));
                    g.state = Member::Reporting;
                }
                let reported = matches!(
                    g.state,
                    Member::Reporting | Member::QueryPending | Member::Leaving
                );
                if !change || !reported {
                    return true;
                }
                g.scrv = g.scrv.saturating_sub(1);
                if g.scrv > 0 {
                    g.sctimer = again;
                    running = true;
                }
                let leaving = g.state == Member::Leaving;
                changes.push((if leaving { TO_IN } else { TO_EX }, g.addr));
                !leaving || g.scrv > 0
            });
            for r in [answers, changes] {
                if !r.is_empty() {
                    out.push((ifindex, Send::V3(r)));
                }
            }
        }
        self.tick_at = if running { now + TICK } else { 0 };
        out
    }
}

/// The report an older version sends.
const fn report_type(v: Version) -> u8 {
    match v {
        Version::V1 => V1_REPORT,
        Version::V2 | Version::V3 => V2_REPORT,
    }
}

/// A received IGMP message (`igmp_input`): a query is answered in time, and
/// a valid message goes to the raw sockets.
pub(crate) fn input(vnet: &Arc<Vnet>, mut m: Packet, ip: &Ip) {
    let st = state::of(vnet);
    let (hlen, whole) = (usize::from(ip.hl), usize::from(ip.len));
    let len = whole.saturating_sub(hlen);
    if len < MINLEN {
        return;
    }
    let mut body = alloc::vec![0; len];
    if m.data.copy_out(hlen, &mut body) != len || cksum::of(&body) != 0 {
        return;
    }
    // Link-scope, but for DVMRP's (mrinfo, mtrace).
    if body[0] != DVMRP && ip.ttl != 1 {
        return;
    }
    let mut ip = *ip;
    let ifindex = m.hdr.rcvif;
    let group = [body[4], body[5], body[6], body[7]];
    let c = &st.conf;
    match body[0] {
        QUERY => {
            let loopback = {
                let n = vnet.net.lock();
                n.by_index(ifindex)
                    .is_none_or(|i| i.flags & iff::LOOPBACK != 0)
            };
            if let Some(q) = body.first_chunk::<V3_QUERY_MINLEN>() {
                let sources = usize::from(u16::from_be_bytes([q[10], q[11]]));
                if len < V3_QUERY_MINLEN + 4 * sources {
                    return;
                }
                if !loopback {
                    st.igmp.lock().v3_query(c, ifindex, ip.dst, q);
                }
            } else if len != MINLEN {
                return;
            } else {
                let enabled = if body[1] == 0 {
                    &c.igmp_v1enable
                } else {
                    &c.igmp_v2enable
                };
                if on(enabled) && !loopback {
                    let mut g = st.igmp.lock();
                    g.old_query(c, ifindex, ip.dst, body[1], group);
                }
            }
        }
        t @ (V1_REPORT | V2_REPORT) => {
            let (v, enabled) = if t == V1_REPORT {
                (Version::V1, &c.igmp_v1enable)
            } else {
                (Version::V2, &c.igmp_v2enable)
            };
            if on(enabled) && !report(vnet, st, &mut m, &mut ip, v, group) {
                return;
            }
        }
        _ => {}
    }
    crate::raw::input4(vnet, m, &ip, true);
}

/// Another host's report of version `v`; whether the raw sockets see it.
fn report(
    vnet: &Arc<Vnet>,
    st: &State,
    m: &mut Packet,
    ip: &mut Ip,
    v: Version,
    group: [u8; 4],
) -> bool {
    let ifindex = m.hdr.rcvif;
    // `in_ifprimaryaddr`, and its subnet.
    let (loopback, primary) = {
        let n = vnet.net.lock();
        let Some(i) = n.by_index(ifindex) else {
            return false;
        };
        let a = i.addrs.iter().find(|a| a.family == Family::Inet);
        let of = a.map(|a| {
            let addr = u32::from_be_bytes(v4_of(&a.addr));
            let net = addr & u32::MAX.checked_shl(32 - u32::from(a.plen)).unwrap_or(0);
            (addr.to_be_bytes(), net.to_be_bytes())
        });
        (i.flags & iff::LOOPBACK != 0, of)
    };
    // Our own is not another's.
    if v == Version::V2 && primary.is_some_and(|(a, _)| a == ip.src) || loopback {
        return true;
    }
    if !is_multicast4(&group) || group != ip.dst {
        return false;
    }
    // A host still without an address: a routing daemon tells the interface
    // by the subnet.
    if let Some((_, net)) = primary.filter(|_| ip.src == [0; 4] && on(&st.conf.igmp_recvifkludge)) {
        ip.src = net;
        if m.data.copy_in(12, &net).is_err() {
            return false;
        }
    }
    st.igmp.lock().report_heard(&st.conf, ifindex, v, group);
    true
}

/// `ETHER_MAP_IP_MULTICAST`: the link-layer group IPv4 group `g` maps to.
#[must_use]
pub const fn ether_group(g: [u8; 4]) -> [u8; 6] {
    [1, 0, 0x5e, g[1] & 0x7f, g[2], g[3]]
}

/// `igmp_isgroupreported`: never the all-hosts group; the link-local
/// ones only with `net.inet.igmp.sendlocal`.
fn reported(st: &State, g: [u8; 4]) -> bool {
    g != ALLHOSTS && (on(&st.conf.igmp_sendlocal) || g[..3] != [224, 0, 0])
}

/// A socket joined `group` on interface `ifindex` (`in_joingroup`,
/// `igmp_initial_join`): the interface's first member reports it.
pub(crate) fn join(vnet: &Arc<Vnet>, ifindex: u16, group: [u8; 4]) {
    let st = state::of(vnet);
    let loopback = {
        let n = vnet.net.lock();
        n.by_index(ifindex)
            .is_none_or(|i| i.flags & iff::LOOPBACK != 0)
    };
    let mut now = None;
    {
        let mut s = st.igmp.lock();
        if let Some(g) = s.find(ifindex, group) {
            g.refs += 1;
            return;
        }
        // One still saying its goodbyes is joined again.
        s.groups.retain(|g| g.ifindex != ifindex || g.addr != group);
        let (version, rv) = {
            let i = s.igi(&st.conf, ifindex, crate::now());
            (i.version, i.rv)
        };
        let mut g = Group {
            ifindex,
            addr: group,
            refs: 1,
            state: Member::Silent,
            timer: 0,
            sctimer: 0,
            scrv: 0,
        };
        if !loopback && reported(st, group) {
            if version == Version::V3 {
                g.state = Member::Reporting;
                g.scrv = rv;
                g.sctimer = 1;
            } else {
                g.state = Member::Idle;
                g.timer = random_delay(V1V2_MAX_RI * FASTHZ);
                now = Some(Send::Old(report_type(version), group));
            }
            s.run();
        }
        s.groups.push(g);
    }
    if let Some(r) = now {
        send(vnet, st, ifindex, &r);
    }
}

/// A socket left it (`in_leavegroup`, `igmp_final_leave`): the last
/// member's leave is reported.
pub(crate) fn leave(vnet: &Arc<Vnet>, ifindex: u16, group: [u8; 4]) {
    let st = state::of(vnet);
    let now = {
        let mut s = st.igmp.lock();
        let (version, rv) = {
            let i = s.igi(&st.conf, ifindex, crate::now());
            (i.version, i.rv)
        };
        let Some(g) = s.find(ifindex, group) else {
            return;
        };
        g.refs -= 1;
        if g.refs > 0 {
            return;
        }
        let ours = matches!(
            g.state,
            Member::Reporting | Member::Idle | Member::QueryPending
        );
        if ours && version == Version::V3 {
            g.state = Member::Leaving;
            g.timer = 0;
            g.scrv = rv;
            g.sctimer = 1;
            s.run();
            return;
        }
        s.groups.retain(|g| g.ifindex != ifindex || g.addr != group);
        ours && version == Version::V2
    };
    if now {
        send(vnet, st, ifindex, &Send::Old(V2_LEAVE, group));
    }
}

/// An interface's groups go with it (`igmp_ifdetach`).
pub(crate) fn purge(st: &State, ifindex: u16) {
    let mut s = st.igmp.lock();
    s.groups.retain(|g| g.ifindex != ifindex);
    s.ifs.retain(|i| i.ifindex != ifindex);
}

/// One fast tick, if it is due at `now`; when the next one is.
pub(crate) fn fasttimo(vnet: &Arc<Vnet>, st: &State, now: u64) -> u64 {
    let (out, next) = {
        let mut s = st.igmp.lock();
        let out = if s.next_tick() <= now {
            s.tick(&st.conf, now)
        } else {
            Vec::new()
        };
        (out, s.next_tick())
    };
    for (ifindex, m) in out {
        send(vnet, st, ifindex, &m);
    }
    next
}

/// Sends `s` out of `ifindex`, an IGMPv3 report in as many packets as its
/// records need.
fn send(vnet: &Arc<Vnet>, st: &State, ifindex: u16, s: &Send) {
    match s {
        Send::Old(t, group) => {
            let mut b = alloc::vec![*t, 0, 0, 0];
            b.extend_from_slice(group);
            let dst = if *t == V2_LEAVE { ALLRTRS } else { *group };
            transmit(vnet, st, ifindex, b, dst, 0, 0);
        }
        Send::V3(records) => {
            let Some(mtu) = vnet.net.lock().by_index(ifindex).map(|i| i.mtu) else {
                return;
            };
            let room = usize::try_from(mtu)
                .unwrap_or(0)
                .saturating_sub(HDR_LEN + ALERT_LEN + REPORT_LEN);
            for r in records.chunks((room / RECORD_LEN).max(1)) {
                // `struct igmp_report`, and an `igmp_grouprec` with no
                // sources for each group.
                let mut b = alloc::vec![V3_REPORT, 0, 0, 0, 0, 0];
                b.extend_from_slice(&u16::try_from(r.len()).unwrap_or(0).to_be_bytes());
                for (t, g) in r {
                    b.extend_from_slice(&[*t, 0, 0, 0]);
                    b.extend_from_slice(g);
                }
                transmit(vnet, st, ifindex, b, ALLRPTS, TOS_INTERNETCONTROL, ip::DF);
            }
        }
    }
}

/// `igmp_intr`: message `msg` to `dst` with TTL 1, no loopback, and the
/// Router Alert option.
fn transmit(
    vnet: &Arc<Vnet>,
    st: &State,
    ifindex: u16,
    mut msg: Vec<u8>,
    dst: [u8; 4],
    tos: u8,
    off: u16,
) {
    let c = cksum::of(&msg);
    msg[2..4].copy_from_slice(&c.to_be_bytes());
    let Ok(mut m) = Packet::for_output(msg.len()) else {
        return;
    };
    if m.data.extend_from_slice(&msg).is_err() {
        return;
    }
    let Ok(len) = u16::try_from(HDR_LEN + msg.len()) else {
        return;
    };
    let mut h = Ip::new(ip::proto::IGMP, [0; 4], dst, len, 1, tos);
    h.off = off;
    let Ok(b) = m.prepend(HDR_LEN) else {
        return;
    };
    b.copy_from_slice(&h.bytes());
    let o = ip::Opts {
        flags: 0,
        mcast: Some(ip::Mopts {
            ifindex,
            ttl: 1,
            loop_: false,
        }),
        fib: 0,
        pcp: None,
        router_alert: on(&st.conf.igmp_sendra),
        options: None,
        flowid: 0,
    };
    let _ = ip::output(vnet, m, &o);
}
