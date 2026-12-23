// SPDX-License-Identifier: BSD-2-Clause
//! Ethernet rules (`ether pass`, `ether block`): what `pfctl` says of them,
//! and what they say of a frame. They keep no state; a frame passes unless
//! the last one that matches blocks it.
//!
//! Behavior reference: sys/netpfil/pf/pf.c (`pf_test_eth_rule`,
//! `pf_match_eth_addr`, `pf_bridge_to`), pf_nv.c
//! (`pf_nveth_rule_to_keth_rule`, `pf_keth_rule_to_nveth_rule`), pf_ioctl.c
//! (`DIOCADDETHRULE`, `pf_eth_calc_skip_steps`).

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use abi::errno::Errno;
use abi::net::{IFT_BRIDGE, IFT_ETHER, IFT_L2VLAN};
use mbuf::Packet;
use net::Vnet;
use net::pfil::{At, Dir, Verdict};
use net::view::{self, IfView, View};
use nv::{NvList, Value};

use crate::Pf;
use crate::eval::{Into, World, has, is_interface, need, place};
use crate::rule::{Address, Call, End, INET, INET6, LABELS, Tally, action, kind};
use crate::tables::Table;
use crate::tags::Tag;
use crate::wire::Name;

/// `PF_ANCHOR_STACK_MAX`.
const DEPTH: usize = 64;
/// `ETHER_HDR_LEN`.
const HEADER: usize = 14;
/// `ETHERTYPE_IP`, `ETHERTYPE_IPV6`.
const IP: u16 = 0x0800;
const IPV6: u16 = 0x86dd;
/// `IFT_XETHER`, `IFT_IEEE8023ADLAG`.
const IFT_XETHER: u8 = 0x1a;
const IFT_LAGG: u8 = 0xa1;

/// The stations at one end (`struct pf_keth_rule_addr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stations {
    addr: [u8; 6],
    mask: [u8; 6],
    not: bool,
}

impl Stations {
    const ANY: Self = Self {
        addr: [0; 6],
        mask: [0; 6],
        not: false,
    };

    fn read(l: &NvList) -> Result<Self, Errno> {
        Ok(Self {
            addr: bytes(l, "addr")?,
            not: yes(l, "neg")?,
            mask: match l.get_binary("mask") {
                Some(_) => bytes(l, "mask")?,
                None => [0; 6],
            },
        })
    }

    fn tell(&self) -> Value {
        let mut l = NvList::new();
        l.add("addr", Value::Binary(self.addr.to_vec()));
        l.add("mask", Value::Binary(self.mask.to_vec()));
        l.add("neg", Value::Bool(self.not));
        Value::List(l)
    }

    /// `pf_match_eth_addr`: whether `a` is one. No address at all is any.
    fn has(&self, a: &[u8]) -> bool {
        let mut all = a.iter().zip(&self.addr).zip(&self.mask);
        let same = self.addr == [0; 6] || all.all(|((a, b), m)| (a ^ b) & m == 0);
        same != self.not
    }
}

/// What a rule says (`struct pf_keth_rule`).
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    labels: Vec<Name<64>>,
    ridentifier: u32,
    pub(crate) interface: Name<16>,
    not_interface: bool,
    quick: bool,
    /// `PF_IN`, `PF_OUT` or 0.
    direction: u8,
    /// The EtherType, 0 for any.
    proto: u16,
    /// The source and the destination, and those of the IP packet in it.
    stations: [Stations; 2],
    pub(crate) hosts: [End; 2],
    pub(crate) tagged: Name<64>,
    not_tagged: bool,
    pub(crate) tag: Name<64>,
    queue: Name<64>,
    pipe: u16,
    pipe_flags: u32,
    /// Out of which interface a frame that passes goes at once.
    pub(crate) bridge_to: Name<16>,
    action: u8,
}

/// `pf_nvuint*`.
fn number<T: TryFrom<u64>>(l: &NvList, name: &str) -> Result<T, Errno> {
    let n = l.get_number(name).ok_or(Errno::EINVAL)?;
    T::try_from(n).map_err(|_| Errno::ERANGE)
}

/// `pf_nvuint*_opt`: 0 if it is not there.
fn number_or_0<T: TryFrom<u64> + Default>(l: &NvList, name: &str) -> Result<T, Errno> {
    match l.get_number(name) {
        Some(_) => number(l, name),
        None => Ok(T::default()),
    }
}

/// `pf_nvbool`.
fn yes(l: &NvList, name: &str) -> Result<bool, Errno> {
    l.get_bool(name).ok_or(Errno::EINVAL)
}

/// `pf_nvstring`.
fn text<const N: usize>(l: &NvList, name: &str) -> Result<Name<N>, Errno> {
    Name::new(l.get_string(name).ok_or(Errno::EINVAL)?.as_bytes())
}

/// `pf_nvbinary`: zeros after what there is.
fn bytes<const N: usize>(l: &NvList, name: &str) -> Result<[u8; N], Errno> {
    let b = l.get_binary(name).ok_or(Errno::EINVAL)?;
    let mut out = [0; N];
    out.get_mut(..b.len())
        .ok_or(Errno::EINVAL)?
        .copy_from_slice(b);
    Ok(out)
}

/// `pf_nvrule_addr_to_rule_addr`, of an address or a table.
fn end(l: &NvList) -> Result<End, Errno> {
    let a = l.get_list("addr").ok_or(Errno::EINVAL)?;
    let part = |name| bytes(a.get_list(name).ok_or(Errno::EINVAL)?, "addr");
    let kind = number(a, "type")?;
    if !matches!(kind, kind::MASK | kind::TABLE) {
        return Err(Errno::EINVAL);
    }
    let mut ports = [0u16; 2];
    let given = l.get_numbers("port").ok_or(Errno::EINVAL)?;
    if given.len() > ports.len() {
        return Err(Errno::E2BIG);
    }
    for (p, n) in ports.iter_mut().zip(given) {
        *p = u16::try_from(*n).map_err(|_| Errno::ERANGE)?;
    }
    Ok(End {
        address: Address {
            flags: number(a, "iflags")?,
            table: match kind {
                kind::TABLE => text(a, "tblname")?,
                _ => Name::default(),
            },
            addr: part("addr")?,
            mask: part("mask")?,
            kind,
            ..Address::default()
        },
        ports,
        not: number(l, "neg")?,
        op: number(l, "port_op")?,
    })
}

/// `pf_rule_addr_to_nvrule_addr`, whose table holds `held`, if it is one that
/// is there.
fn tell_end(e: &End, held: Option<usize>) -> Value {
    let w = &e.address;
    let mut a = NvList::new();
    a.add("type", Value::Number(w.kind.into()));
    a.add("iflags", Value::Number(w.flags.into()));
    if w.kind == kind::TABLE {
        a.add("tblname", string(w.table.bytes()));
        a.add("tblcnt", Value::Number(held.map_or(u64::MAX, |n| n as u64)));
    }
    for (name, b) in [("addr", &w.addr), ("mask", &w.mask)] {
        let mut l = NvList::new();
        l.add("addr", Value::Binary(b.to_vec()));
        a.add(name, Value::List(l));
    }
    let mut l = NvList::new();
    l.add("addr", Value::List(a));
    let ports = e.ports.iter().map(|p| u64::from(*p)).collect();
    l.add("port", Value::Numbers(ports));
    l.add("neg", Value::Number(e.not.into()));
    l.add("port_op", Value::Number(e.op.into()));
    Value::List(l)
}

fn string(b: &[u8]) -> Value {
    Value::String(String::from_utf8_lossy(b).into_owned())
}

impl Settings {
    /// `pf_nveth_rule_to_keth_rule`.
    ///
    /// # Errors
    ///
    /// `EINVAL` for what is missing or cannot be, `ERANGE` for a number and
    /// `E2BIG` for labels too large, `EBADMSG` for an action.
    pub(crate) fn read(l: &NvList) -> Result<Self, Errno> {
        let labels = l.get_strings("labels").unwrap_or(&[]);
        if labels.len() > LABELS {
            return Err(Errno::E2BIG);
        }
        let labels = labels.iter().map(|s| Name::new(s.as_bytes()));
        let labels = labels.collect::<Result<_, _>>().map_err(|_| Errno::E2BIG)?;
        let station = |name| l.get_list(name).map_or(Ok(Stations::ANY), Stations::read);
        let host = |name| l.get_list(name).map_or(Ok(End::default()), end);
        let asks = l.get_string("match_tagname").is_some();
        let s = Self {
            labels,
            ridentifier: number_or_0(l, "ridentifier")?,
            quick: yes(l, "quick")?,
            interface: text(l, "ifname")?,
            not_interface: yes(l, "ifnot")?,
            direction: number(l, "direction")?,
            proto: number(l, "proto")?,
            stations: [station("src")?, station("dst")?],
            hosts: [host("ipsrc")?, host("ipdst")?],
            tagged: match asks {
                true => text(l, "match_tagname")?,
                false => Name::default(),
            },
            not_tagged: asks && yes(l, "match_tag_not")?,
            queue: text(l, "qname")?,
            tag: text(l, "tagname")?,
            pipe: number_or_0(l, "dnpipe")?,
            pipe_flags: number_or_0(l, "dnflags")?,
            bridge_to: text(l, "bridge_to")?,
            action: number(l, "action")?,
        };
        if !matches!(s.action, action::PASS | action::DROP | action::MATCH) {
            return Err(Errno::EBADMSG);
        }
        Ok(s)
    }
}

/// A rule in a set.
#[derive(Debug)]
pub(crate) struct Rule {
    pub(crate) set: Settings,
    /// Its place in its set.
    pub(crate) number: u32,
    pub(crate) call: Option<Call>,
    /// The tables its IP addresses are.
    pub(crate) tables: [Option<Arc<Table>>; 2],
    /// The tag it gives, and the one it asks for.
    pub(crate) tag: Option<Arc<Tag>>,
    pub(crate) tagged: Option<Arc<Tag>>,
    pub(crate) did: Tally,
}

impl Rule {
    /// `pf_keth_rule_to_nveth_rule` and `pf_keth_anchor_nvcopyout`, for a rule
    /// of the anchor at `from` whose tables hold so many addresses.
    pub(crate) fn tell(&self, from: &[u8], held: [Option<usize>; 2]) -> NvList {
        let (s, mut l) = (&self.set, NvList::new());
        let number = |n: u32| Value::Number(n.into());
        let labels = (0..LABELS).map(|i| s.labels.get(i).map_or(&[][..], Name::bytes));
        let labels = labels.map(|b| String::from_utf8_lossy(b).into_owned());
        l.add("labels", Value::Strings(labels.collect()));
        l.add("ridentifier", number(s.ridentifier));
        l.add("nr", number(self.number));
        l.add("quick", Value::Bool(s.quick));
        l.add("ifname", string(s.interface.bytes()));
        l.add("ifnot", Value::Bool(s.not_interface));
        l.add("direction", number(s.direction.into()));
        l.add("proto", number(s.proto.into()));
        l.add("match_tagname", string(s.tagged.bytes()));
        let tag = self.tagged.as_ref().map_or(0, |t| t.0);
        l.add("match_tag", number(tag.into()));
        l.add("match_tag_not", Value::Bool(s.not_tagged));
        l.add("src", s.stations[0].tell());
        l.add("dst", s.stations[1].tell());
        l.add("ipsrc", tell_end(&s.hosts[0], held[0]));
        l.add("ipdst", tell_end(&s.hosts[1], held[1]));
        let (evaluations, packets, bytes, last) = self.did.frames();
        for (name, n) in [
            ("evaluations", evaluations),
            ("packets-in", packets[0]),
            ("packets-out", packets[1]),
            ("bytes-in", bytes[0]),
            ("bytes-out", bytes[1]),
            ("timestamp", last),
        ] {
            l.add(name, Value::Number(n));
        }
        l.add("qname", string(s.queue.bytes()));
        l.add("tagname", string(s.tag.bytes()));
        l.add("dnpipe", number(s.pipe.into()));
        l.add("dnflags", number(s.pipe_flags));
        let call = self.call.as_ref();
        let relative = call.map_or(0, |c| c.relative);
        l.add("anchor_relative", number(relative.into()));
        let each = call.is_some_and(|c| c.each);
        l.add("anchor_wildcard", number(each.into()));
        l.add("bridge_to", string(s.bridge_to.bytes()));
        l.add("action", number(s.action.into()));
        let name = call.map(|c| c.name(from));
        l.add("anchor_call", string(name.as_deref().unwrap_or(&[])));
        l
    }
}

/// What several rules in a row may have in common (`PFE_SKIP_*`).
#[derive(Clone, Copy, Debug)]
enum Same {
    Interface = 0,
    Direction,
    Proto,
    /// The source and, one further, the destination.
    Stations,
    Hosts = 5,
}

const SAMES: usize = Same::Hosts as usize + 2;

/// A rule in its place.
#[derive(Debug)]
pub(crate) struct Step {
    rule: Arc<Rule>,
    into: Into,
    /// Where to go on if this one fails by [`Same`]'s.
    skip: [usize; SAMES],
    /// Which of the program's tables its addresses are.
    tables: [usize; 2],
}

/// The rules of each anchor, the main one's first, with where they lead.
pub(crate) type Sets = Vec<Vec<(Arc<Rule>, Into)>>;

/// `pf_eth_calc_skip_steps`.
pub(crate) fn steps(rules: Vec<(Arc<Rule>, Into)>, tables: &[Arc<Table>]) -> Vec<Step> {
    let end = rules.len();
    let of = |t: &Option<Arc<Table>>| t.as_ref().and_then(|t| place(tables, t));
    let mut out: Vec<Step> = rules
        .into_iter()
        .map(|(rule, into)| Step {
            tables: [0, 1].map(|i| of(&rule.tables[i]).unwrap_or(usize::MAX)),
            rule,
            into,
            skip: [end; SAMES],
        })
        .collect();
    for i in (0..end.saturating_sub(1)).rev() {
        let (a, b) = (&out[i].rule.set, &out[i + 1].rule.set);
        let hosts = |i: usize| {
            let (a, b) = (&a.hosts[i], &b.hosts[i]);
            a.not == b.not && a.address == b.address
        };
        let same = [
            a.interface == b.interface && a.not_interface == b.not_interface,
            a.direction == b.direction,
            a.proto == b.proto,
            a.stations[0] == b.stations[0],
            a.stations[1] == b.stations[1],
            hosts(0),
            hosts(1),
        ];
        let next = out[i + 1].skip;
        for (s, same) in same.into_iter().enumerate() {
            out[i].skip[s] = if same { next[s] } else { i + 1 };
        }
    }
    out
}

/// A frame's headers.
struct Frame {
    out: bool,
    /// The source and the destination.
    stations: [[u8; 6]; 2],
    proto: u16,
    /// Of the IP packet in it, if there is one, whose family is this.
    hosts: Option<([[u8; 16]; 2], u8)>,
}

impl Frame {
    /// `None` for one too short for its headers.
    fn read(m: &Packet, out: bool) -> Option<Self> {
        let mut h = [0u8; HEADER];
        if m.data.copy_out(0, &mut h) != HEADER {
            return None;
        }
        let part = |i: usize| core::array::from_fn(|j| h[i + j]);
        let proto = u16::from_be_bytes([h[12], h[13]]);
        let address = |at: usize, n: usize| {
            let mut a = [0u8; 16];
            (m.data.copy_out(HEADER + at, &mut a[..n]) == n).then_some(a)
        };
        let hosts = match proto {
            IP => Some(([address(12, 4)?, address(16, 4)?], INET)),
            IPV6 => Some(([address(8, 16)?, address(24, 16)?], INET6)),
            _ => None,
        };
        Some(Self {
            out,
            stations: [part(6), part(0)],
            proto,
            hosts,
        })
    }
}

/// A frame on its way through the rules.
struct Walk<'w, 'f> {
    world: &'w World,
    f: &'f Frame,
    on: &'f IfView,
    /// The tag it has, or the last that a rule gave; none if that was not
    /// asked yet.
    tag: Option<u16>,
    given: u16,
    found: Option<&'w Arc<Rule>>,
}

impl<'w> Walk<'w, '_> {
    /// Goes through set number `set`; false if a quick rule ended it.
    fn set(&mut self, set: usize, depth: usize) -> bool {
        let steps = self.world.frames().get(set).map_or(&[][..], Vec::as_slice);
        let mut i = 0;
        while let Some(s) = steps.get(i) {
            s.rule.did.evaluated();
            if let Err(next) = self.matches(s, i) {
                i = next;
                continue;
            }
            i += 1;
            if let Some(t) = &s.rule.tag {
                self.tag = Some(t.0);
            }
            let sets = match &s.into {
                Into::Nowhere => {
                    self.found = Some(&s.rule);
                    if s.rule.set.quick {
                        return false;
                    }
                    continue;
                }
                // As there: too deep, it is passed by.
                _ if depth >= DEPTH => continue,
                Into::One(set) => core::slice::from_ref(set),
                Into::Each(sets) => sets,
            };
            // `quick` on the anchor itself does nothing, as there, where
            // nothing notes that a rule in it matched.
            if !sets.iter().all(|s| self.set(*s, depth + 1)) {
                return false;
            }
        }
        true
    }

    /// Whether the frame is one rule `s`, number `i`, is about; if not, which
    /// rule to look at next.
    fn matches(&mut self, s: &Step, i: usize) -> Result<(), usize> {
        let (r, f) = (&s.rule.set, self.f);
        let to = |same: Same, n: usize| s.skip[same as usize + n];
        let on = is_interface(r.interface.bytes(), self.on);
        need(on != r.not_interface, to(Same::Interface, 0))?;
        let way = r.direction == 0 || (r.direction == 2) == f.out;
        need(way, to(Same::Direction, 0))?;
        need(r.proto == 0 || r.proto == f.proto, to(Same::Proto, 0))?;
        for (n, (want, a)) in r.stations.iter().zip(&f.stations).enumerate() {
            need(want.has(a), to(Same::Stations, n))?;
        }
        if let Some((hosts, family)) = &f.hosts {
            for (n, (e, a)) in r.hosts.iter().zip(hosts).enumerate() {
                let w = &e.address;
                let there = if w.kind == kind::TABLE {
                    self.world.has(s.tables[n], a, *family) == (e.not == 0)
                } else {
                    // Any address is any, `!` or not.
                    let part = if *family == INET { 4 } else { 16 };
                    let any = w.mask[..part].iter().all(|b| *b == 0);
                    any || has(w, a, *family) == (e.not == 0)
                };
                need(there, to(Same::Hosts, n))?;
            }
        }
        if let Some(t) = &s.rule.tagged {
            let has = *self.tag.get_or_insert(self.given);
            need((t.0 == has) != r.not_tagged, i + 1)?;
        }
        Ok(())
    }
}

/// `pf_bridge_to`: out of the interface called `name`, if it is there and
/// carries frames.
fn bridge_to(vnet: &Arc<Vnet>, v: &View, name: &[u8], m: Packet) {
    let there = |i: &&IfView| i.names.name.as_bytes() == name;
    if let Some(i) = v.ifaces.iter().find(there)
        && matches!(
            i.ty,
            IFT_ETHER | IFT_XETHER | IFT_L2VLAN | IFT_BRIDGE | IFT_LAGG
        )
        && let Some(link) = &i.link.0
    {
        let _ = link.transmit(vnet, i.index, None, m);
    }
}

impl Pf {
    /// `pf_test_eth`: what comes of frame `m`.
    pub(crate) fn test_frame(&self, vnet: &Arc<Vnet>, at: At, mut m: Packet) -> Verdict {
        let section = view::enter();
        let v = vnet.net.view(&section);
        let Some(on) = v.by_index(at.ifindex) else {
            return Verdict::Dropped;
        };
        if self.skips(on) {
            return Verdict::Pass(m);
        }
        let Some(f) = Frame::read(&m, at.dir != Dir::In) else {
            return Verdict::Dropped;
        };
        let mut w = Walk {
            world: self.world.get(&section),
            f: &f,
            on,
            tag: None,
            given: m.hdr.tag,
            found: None,
        };
        w.set(0, 0);
        let Some(r) = w.found else {
            return Verdict::Pass(m);
        };
        r.did.matched(
            f.out,
            u32::try_from(m.len()).unwrap_or(u32::MAX),
            net::uptime(),
        );
        // Only `pass` lets it pass; and there is no dummynet for it to go
        // through.
        if r.set.action != action::PASS || r.set.pipe != 0 {
            return Verdict::Dropped;
        }
        if let Some(t) = w.tag.filter(|t| *t != 0) {
            m.hdr.tag = t;
        }
        if r.set.bridge_to.is_empty() {
            return Verdict::Pass(m);
        }
        bridge_to(vnet, v, r.set.bridge_to.bytes(), m);
        Verdict::Consumed
    }
}
