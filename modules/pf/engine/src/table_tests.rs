// SPDX-License-Identifier: BSD-2-Clause
//! Tables: what packets make of them, and what `pfctl -t` asks.

use alloc::vec::Vec;

use abi::errno::Errno;
use net::pfil::Dir;

use crate::control::WRITE;
use crate::filter_tests::{A, B, block, ip4, pass, udp};
use crate::rule::{End, INET, Settings, kind};
use crate::tables::{Id, fate, how, tflag};
use crate::tests::Process;
use crate::wire::Value;

/// `struct pfioc_table`, its numbers from the element's size to the ticket.
struct Asked {
    r: Result<(), Errno>,
    n: [u32; 8],
    memory: Vec<u8>,
}

const ADDTABLES: u32 = 61;
const DELTABLES: u32 = 62;
const GETTABLES: u32 = 63;
const GETTSTATS: u32 = 64;
const CLRTSTATS: u32 = 65;
const CLRADDRS: u32 = 66;
const ADD: u32 = 67;
const DEL: u32 = 68;
const SET: u32 = 69;
const GET: u32 = 70;
const GETASTATS: u32 = 71;
const CLRASTATS: u32 = 72;
const TEST: u32 = 73;
const SETTFLAGS: u32 = 74;
const DEFINE: u32 = 77;

/// The places of those numbers.
const SIZE: usize = 1;
const SIZE2: usize = 2;
const ADDED: usize = 3;
const DELETED: usize = 4;
const CHANGED: usize = 5;

fn table(anchor: &str, name: &str, flags: u32) -> Vec<u8> {
    let mut b = anchor.as_bytes().to_vec();
    b.resize(1024, 0);
    b.extend_from_slice(name.as_bytes());
    b.resize(1056, 0);
    b.extend_from_slice(&flags.to_ne_bytes());
    b.resize(1064, 0);
    b
}

/// `!a.b.c.d/bits` as a `struct pfr_addr`.
fn net(s: &str) -> [u8; 20] {
    let (not, s) = s.strip_prefix('!').map_or((0, s), |s| (1, s));
    let (a, bits) = s.split_once('/').unwrap_or((s, "32"));
    let mut b = [0; 20];
    for (b, n) in b.iter_mut().zip(a.split('.')) {
        *b = n.parse().unwrap();
    }
    (b[16], b[17], b[18]) = (INET, bits.parse().unwrap(), not);
    b
}

fn nets(all: &[&str]) -> Vec<u8> {
    all.iter().flat_map(|s| net(s)).collect()
}

/// Those in `b`, with their marks.
fn shown(b: &[u8]) -> Vec<(std::string::String, u8)> {
    let each = b.as_chunks::<20>().0.iter();
    each.map(|a| {
        let not = if a[18] == 1 { "!" } else { "" };
        let s = std::format!("{not}{}.{}.{}.{}/{}", a[0], a[1], a[2], a[3], a[17]);
        (s, a[19])
    })
    .collect()
}

impl Process {
    /// Request `n` about table `t` with an array of elements of `each`
    /// bytes, `n8` being size2, nadd, ndel, nchange, flags and the ticket.
    fn table(&self, n: u32, t: &[u8], (each, array): (usize, &[u8]), n8: [u32; 6]) -> Asked {
        self.table_as((1 | WRITE, false), n, t, (each, array), n8)
    }

    fn table_as(
        &self,
        as_: (u32, bool),
        n: u32,
        t: &[u8],
        (each, array): (usize, &[u8]),
        n8: [u32; 6],
    ) -> Asked {
        let count = array.len().checked_div(each).unwrap_or(0);
        let mut memory = array.to_vec();
        // The room said to be there.
        memory.resize(array.len().max(each * n8[0] as usize), 0);
        self.set_memory(memory);
        let mut arg = t.to_vec();
        arg.extend_from_slice(&0x1000u64.to_ne_bytes());
        for v in [each, count] {
            arg.extend_from_slice(&u32::try_from(v).unwrap().to_ne_bytes());
        }
        arg.extend(n8.iter().flat_map(|v| v.to_ne_bytes()));
        assert_eq!(arg.len(), 1104);
        let req = 0xc000_4400 | 1104 << 16 | n;
        let r = self.stacks.ioctl(&self.vnet, req, &mut arg, as_, self);
        Asked {
            r,
            n: core::array::from_fn(|i| {
                u32::from_ne_bytes(arg[1072 + 4 * i..][..4].try_into().unwrap())
            }),
            memory: self.get_memory(),
        }
    }

    fn make(&self, anchor: &str, name: &str, flags: u32) {
        let t = table(anchor, name, flags);
        let a = self.table(ADDTABLES, &table("", "", 0), (1064, &t), [0; 6]);
        assert_eq!((a.r, a.n[ADDED]), (Ok(()), 1));
    }

    /// Makes a table that holds `all`.
    pub(crate) fn fill(&self, name: &str, all: &[&str]) {
        self.make("", name, tflag::PERSIST);
        assert_eq!(self.addresses(ADD, name, all).r, Ok(()));
    }

    fn addresses(&self, n: u32, name: &str, all: &[&str]) -> Asked {
        let flags = [0, 0, 0, 0, how::FEEDBACK, 0];
        self.table(n, &table("", name, 0), (20, &nets(all)), flags)
    }

    fn held(&self, anchor: &str, name: &str) -> Result<Vec<std::string::String>, Errno> {
        let a = self.table(GET, &table(anchor, name, 0), (20, &[0; 200]), [0; 6]);
        a.r?;
        let n = a.n[SIZE] as usize;
        let all = shown(&a.memory[..20 * n]);
        Ok(all.into_iter().map(|(s, _)| s).collect())
    }

    /// Its flags, how much it holds, and its 14 counts.
    fn told(&self, anchor: &str, name: &str) -> Option<(u32, usize, [u64; 14])> {
        let pf = self.stacks.of(&self.vnet);
        let all = pf.rulesets.lock().told_tables(b"", how::EVERYWHERE);
        let id = Id::new(anchor.as_bytes(), name.as_bytes(), false).unwrap();
        let t = all.unwrap().into_iter().find(|t| t.id == id)?;
        Some((t.flags, t.len, t.counts))
    }

    fn from(&self, a: [u8; 4]) -> bool {
        self.passes(&ip4(a, B, 17, &[], &udp(9, 9)), Dir::In)
    }
}

/// `<name>`, or `! <name>`.
pub(crate) fn of(name: &str, not: u8) -> End {
    let mut e = End::default();
    e.address.kind = kind::TABLE;
    let text = [name.as_bytes(), b"\0"].concat();
    e.address.table = Value::read(&text).unwrap();
    e.not = not;
    e
}

fn blocks(name: &str, not: u8) -> Settings {
    Settings {
        src: of(name, not),
        ..block()
    }
}

#[test]
fn a_packet_goes_by_the_narrowest_network() {
    let p = Process::new();
    p.load(&[("", &[(blocks("bad", 0), "")])]);
    // Named by a rule and not made: it holds nothing.
    assert!(p.from(A));
    assert_eq!(p.held("", "bad"), Err(Errno::ESRCH));
    p.make("", "bad", tflag::PERSIST);
    let a = p.addresses(ADD, "bad", &["10.0.0.0/8", "!10.0.0.0/24", "10.0.0.1"]);
    assert_eq!((a.r, a.n[ADDED]), (Ok(()), 3));
    // In force at once: the host, its network's exception, the rest.
    assert!(!p.from(A) && p.from([10, 0, 0, 2]) && !p.from([10, 0, 1, 2]));
    assert!(p.from([11, 0, 0, 1]));
    let (_, n, c) = p.told("", "bad").unwrap();
    // The first, before there was one, counts as not found.
    assert_eq!((n, c[12], c[13]), (3, 2, 3));
    // Blocked, coming in; the others went by no rule.
    assert_eq!(c[..6], [2, 0, 0, 0, 0, 0]);
    assert_eq!(c[6..12], [56, 0, 0, 0, 0, 0]);
    // Not in it, and by the other end.
    p.load(&[("", &[(blocks("bad", 1), "")])]);
    assert!(p.from(A) && !p.from([10, 0, 0, 2]) && !p.from([11, 0, 0, 1]));
    let to = Settings {
        dst: of("bad", 0),
        ..block()
    };
    p.load(&[("", &[(to, "")])]);
    assert!(!p.from([11, 0, 0, 1]));
    p.addresses(DEL, "bad", &["10.0.0.0/8"]);
    assert!(p.from([11, 0, 0, 1]));
}

#[test]
fn an_anchors_table_stands_before_the_main_one() {
    let p = Process::new();
    p.make("", "t", tflag::PERSIST);
    p.addresses(ADD, "t", &["10.0.0.1"]);
    p.load(&[("", &[(pass(), "a")]), ("a", &[(blocks("t", 0), "")])]);
    assert!(!p.from(A), "the main one's");
    // Looked up by the name in the anchor, counted by the one that stood.
    let c = |a| p.told(a, "t").unwrap().2;
    assert_eq!((c("a")[12], c("a")[0]), (1, 0));
    assert_eq!((c("")[12], c("")[0]), (0, 1));
    p.make("a", "t", tflag::PERSIST);
    assert!(p.from(A), "its own, which holds nothing");
    let gone = p.table(
        DELTABLES,
        &table("", "", 0),
        (1064, &table("a", "t", 0)),
        [0; 6],
    );
    assert_eq!((gone.r, gone.n[DELETED]), (Ok(()), 1));
    assert!(!p.from(A), "the main one's again");
    // The anchor is there for its rules, then for nothing.
    p.load(&[("", &[]), ("a", &[])]);
    assert_eq!(p.told("a", "t"), None);
    assert_eq!(p.anchors("").unwrap(), [b""; 0]);
    // A table alone holds one.
    p.make("b/c", "t", tflag::PERSIST);
    assert_eq!(p.anchors("").unwrap(), [b"b"]);
}

#[test]
fn a_table_goes_with_what_kept_it() {
    let p = Process::new();
    p.load(&[("", &[(blocks("t", 0), "")])]);
    p.make("", "t", 0);
    p.addresses(ADD, "t", &["10.0.0.1"]);
    assert_eq!(
        p.told("", "t").unwrap().0,
        tflag::ACTIVE | tflag::REFERENCED
    );
    // Loaded again, it is not without a rule for a moment.
    p.load(&[("", &[(blocks("t", 0), "")])]);
    assert_eq!(p.held("", "t").unwrap(), ["10.0.0.1/32"]);
    p.load(&[("", &[])]);
    assert_eq!(p.told("", "t"), None);
    // `persist` keeps it, until it is taken away.
    p.make("", "t", tflag::PERSIST);
    let set = |set, clear| {
        let t = table("", "t", 0);
        let n = [set, clear, 0, 0, 0, 0];
        p.table(SETTFLAGS, &table("", "", 0), (1064, &t), n)
    };
    let a = set(tflag::CONST, 0);
    assert_eq!((a.r, a.n[CHANGED], a.n[DELETED]), (Ok(()), 1, 0));
    assert_eq!(p.addresses(ADD, "t", &["10.0.0.1"]).r, Err(Errno::EPERM));
    let clear = p.table(CLRADDRS, &table("", "t", 0), (0, &[]), [0; 6]);
    assert_eq!(clear.r, Err(Errno::EPERM));
    assert_eq!(set(tflag::ACTIVE, 0).r, Err(Errno::EINVAL));
    let a = set(0, tflag::PERSIST);
    assert_eq!((a.r, a.n[CHANGED], a.n[DELETED]), (Ok(()), 0, 1));
    assert_eq!(p.told("", "t"), None);
}

#[test]
fn a_transaction_brings_tables_and_rules_together() {
    let p = Process::new();
    p.load(&[("", &[(blocks("t", 0), "")])]);
    p.make("", "t", tflag::PERSIST | tflag::COUNTERS);
    p.addresses(ADD, "t", &["10.0.0.1", "10.0.0.2"]);
    assert!(!p.from(A) && !p.from([10, 0, 0, 2]));
    let define = |ticket, flags, all: &[&str], how| {
        let n = [0, 0, 0, 0, how, ticket];
        p.table(DEFINE, &table("", "t", flags), (20, &nets(all)), n)
    };
    assert_eq!(define(1, 0, &[], how::ADDRESSES).r, Err(Errno::EBUSY));
    let t = p.transaction(81, &[(6, "", 0)]).unwrap()[0];
    let new = ["10.0.0.3", "10.0.0.1", "10.0.0.3"];
    assert_eq!(define(t, 1, &new, 0).r, Err(Errno::EINVAL));
    let a = define(t, 1 | tflag::COUNTERS, &new, how::ADDRESSES);
    assert_eq!((a.r, a.n[ADDED], a.n[SIZE2]), (Ok(()), 1, 2));
    // Nothing yet; and rolled back, never.
    assert!(!p.from([10, 0, 0, 2]) && p.from([10, 0, 0, 3]));
    p.transaction(83, &[(6, "", t)]).unwrap();
    assert_eq!(p.held("", "t").unwrap().len(), 2);
    let t = p.transaction(81, &[(6, "", 0)]).unwrap()[0];
    define(t, 1 | tflag::COUNTERS, &new, how::ADDRESSES)
        .r
        .unwrap();
    // Changed meanwhile: what the transaction says goes.
    p.addresses(ADD, "t", &["10.0.0.9"]);
    p.transaction(82, &[(6, "", t)]).unwrap();
    assert_eq!(p.held("", "t").unwrap(), ["10.0.0.1/32", "10.0.0.3/32"]);
    assert!(!p.from(A) && p.from([10, 0, 0, 2]) && !p.from([10, 0, 0, 3]));
    // The one that stayed went on counting.
    let counts = |all: Asked| -> Vec<u64> {
        let each = all
            .memory
            .as_chunks::<96>()
            .0
            .iter()
            .take(all.n[SIZE] as usize);
        each.map(|a| u64::from_ne_bytes(a[24..32].try_into().unwrap()))
            .collect()
    };
    let ask = || p.table(GETASTATS, &table("", "t", 0), (96, &[0; 960]), [0; 6]);
    assert_eq!(counts(ask()), [2, 1]);
    // One of them cleared, given twice.
    let a = p.addresses(CLRASTATS, "t", &["10.0.0.1", "10.0.0.1", "10.0.0.7"]);
    assert_eq!((a.r, a.n[ADDED]), (Ok(()), 1));
    assert_eq!(counts(ask()), [0, 1]);
    // Only named: what it holds stays, and is no longer counted.
    let t = p.transaction(81, &[(6, "", 0)]).unwrap()[0];
    define(t, 1, &[], 0).r.unwrap();
    p.transaction(82, &[(6, "", t)]).unwrap();
    let a = ask();
    assert_eq!((a.n[SIZE], a.memory[19]), (2, fate::NOT_COUNTED));
}

#[test]
fn each_address_is_marked_with_what_became_of_it() {
    let p = Process::new();
    p.make("", "t", tflag::PERSIST);
    let marks = |a: &Asked| shown(&a.memory).iter().map(|a| a.1).collect::<Vec<_>>();
    let a = p.addresses(ADD, "t", &["10.0.0.0/24", "10.1.0.1", "10.1.0.1"]);
    assert_eq!(marks(&a), [fate::ADDED, fate::ADDED, fate::DUPLICATE]);
    let a = p.addresses(ADD, "t", &["!10.0.0.0/24", "10.1.0.1"]);
    assert_eq!((a.n[ADDED], marks(&a)), (0, [fate::CONFLICT, 0].to_vec()));
    // Whether hosts are in it, and by which network.
    let ask = |all: &[&str], how| {
        let n = [0, 0, 0, 0, how, 0];
        p.table(TEST, &table("", "t", 0), (20, &nets(all)), n)
    };
    let a = ask(&["10.0.0.7", "10.0.1.7"], 0);
    assert_eq!((a.n[ADDED], marks(&a)), (1, [fate::MATCH, 0].to_vec()));
    let a = ask(&["10.0.0.7", "10.0.1.7"], how::REPLACE);
    assert_eq!(shown(&a.memory)[0], ("10.0.0.0/24".into(), fate::MATCH));
    assert_eq!(a.memory[20..], [0; 20]);
    assert_eq!(ask(&["10.0.0.0/24"], 0).r, Err(Errno::EINVAL));
    // In place of all: with too little room for what goes, nothing is done.
    let set = |room, how| {
        let n = [room, 0, 0, 0, how | how::FEEDBACK, 0];
        let mut all = nets(&["!10.1.0.1", "10.2.0.0/16"]);
        all.resize(80, 0);
        p.set_memory(all.clone());
        let mut a = p.table(SET, &table("", "t", 0), (20, &all[..40]), n);
        a.memory.resize(80, 0);
        a
    };
    let a = set(2, 0);
    assert_eq!((a.r, a.n[SIZE2]), (Ok(()), 3));
    assert_eq!(p.held("", "t").unwrap(), ["10.0.0.0/24", "10.1.0.1/32"]);
    let a = set(0, how::DUMMY);
    assert_eq!((a.r, a.n[ADDED], a.n[DELETED]), (Ok(()), 1, 1));
    assert_eq!(p.held("", "t").unwrap().len(), 2);
    let a = set(0, 0);
    assert_eq!((a.n[SIZE2], a.n[ADDED]), (3, 1));
    assert_eq!((a.n[DELETED], a.n[CHANGED]), (1, 1));
    assert_eq!(marks(&a)[..2], [fate::CHANGED, fate::ADDED]);
    assert_eq!(p.held("", "t").unwrap(), ["!10.1.0.1/32", "10.2.0.0/16"]);
    // With enough, what went comes after what was given.
    p.addresses(ADD, "t", &["10.3.0.0/16"]);
    let a = set(4, 0);
    assert_eq!((a.r, a.n[SIZE2]), (Ok(()), 3));
    assert_eq!(shown(&a.memory)[2], ("10.3.0.0/16".into(), fate::DELETED));
    let a = p.addresses(DEL, "t", &["10.1.0.1", "10.2.0.0/16", "10.2.0.0/16"]);
    assert_eq!(marks(&a), [fate::CONFLICT, fate::DELETED, fate::DUPLICATE]);
    // Bits past the network's, a length and a family there are not.
    let odd = |i: usize, v: u8| {
        let mut b = net("10.0.0.0/24");
        b[i] = v;
        p.table(ADD, &table("", "t", 0), (20, &b), [0; 6]).r
    };
    for (i, v) in [(3, 1), (17, 33), (16, 3), (18, 2), (19, 1)] {
        assert_eq!(odd(i, v), Err(Errno::EINVAL), "{i}");
    }
}

#[test]
fn requests_are_checked() {
    let p = Process::new();
    p.make("", "t", tflag::PERSIST);
    let t = table("", "t", 0);
    let one = nets(&["10.0.0.1"]);
    // Above securelevel 2 what a table holds may change, not which there are.
    let trial = [0, 0, 0, 0, how::DUMMY, 0];
    let secure = |n, a, w| p.table_as((1 | WRITE, true), n, &t, a, w).r;
    assert_eq!(secure(ADD, (20, &one), [0; 6]), Ok(()));
    assert_eq!(secure(DELTABLES, (1064, &t), [0; 6]), Err(Errno::EPERM));
    assert_eq!(secure(DELTABLES, (1064, &t), trial), Ok(()));
    assert_eq!(secure(DEFINE, (20, &one), trial), Err(Errno::EPERM));
    // Not open for writing: looking, and trials.
    let reading = |n, a, w| p.table_as((1, false), n, &t, a, w).r;
    assert_eq!(reading(GET, (20, &one), [0; 6]), Ok(()));
    assert_eq!(reading(DEL, (20, &one), [0; 6]), Err(Errno::EACCES));
    assert_eq!(reading(DEL, (20, &one), trial), Ok(()));
    assert_eq!(p.held("", "t").unwrap(), ["10.0.0.1/32"]);
    // The filter's own, no name, no end, something after it.
    let make = |t: &[u8]| p.table(ADDTABLES, &table("", "", 0), (1064, t), [0; 6]).r;
    assert_eq!(make(&table("_pf", "x", 0)), Err(Errno::EINVAL));
    assert_eq!(make(&table("/_pf/", "x", 0)), Err(Errno::EINVAL));
    assert_eq!(make(&table("", "", 0)), Err(Errno::EINVAL));
    let long = "x".repeat(32);
    assert_eq!(make(&table("", &long, 0)), Err(Errno::EINVAL));
    assert_eq!(make(&table("", "x\0y", 0)), Err(Errno::EINVAL));
    assert_eq!(make(&table("", "x", tflag::ACTIVE)), Err(Errno::EINVAL));
    // Another size of element, a request's flag it does not know.
    assert_eq!(
        p.table(ADD, &t, (19, &[0; 19]), [0; 6]).r,
        Err(Errno::ENODEV)
    );
    let odd = [0, 0, 0, 0, how::REPLACE, 0];
    assert_eq!(p.table(ADD, &t, (20, &one), odd).r, Err(Errno::EINVAL));
    // No more than the limit, 2.
    let mut limit = [3u32.to_ne_bytes(), 2u32.to_ne_bytes()].concat();
    p.ioctl(0xc008_4428, &mut limit).unwrap();
    let two = ["10.0.0.2", "10.0.0.3"];
    assert_eq!(p.addresses(ADD, "t", &two).r, Err(Errno::ENOMEM));
    // A trial says so too.
    let nets2 = nets(&two);
    assert_eq!(p.table(ADD, &t, (20, &nets2), trial).r, Err(Errno::ENOMEM));
    assert_eq!(p.addresses(ADD, "t", &two[..1]).r, Ok(()));
    // Past it, lowered to 1, a table that holds nothing may still be named.
    limit[4..].copy_from_slice(&1u32.to_ne_bytes());
    p.ioctl(0xc008_4428, &mut limit).unwrap();
    let ticket = p.transaction(81, &[(6, "", 0)]).unwrap()[0];
    let define = |all: &[u8]| {
        let n = [0, 0, 0, 0, how::ADDRESSES, ticket];
        p.table(DEFINE, &table("", "u", 1), (20, all), n).r
    };
    assert_eq!(define(&one), Err(Errno::ENOMEM));
    assert_eq!(define(&[]), Ok(()));
    p.transaction(83, &[(6, "", ticket)]).unwrap();
    // Of a table that is only named, no flags.
    let odd = table("", "t", tflag::PERSIST);
    assert_eq!(
        p.table(TEST, &odd, (20, &one), [0; 6]).r,
        Err(Errno::EINVAL)
    );
    // There may be room for more tables than a request may name.
    let many = std::vec![0; 1064 * 65_536];
    let a = p.table(GETTABLES, &table("", "", 0), (1064, &many), [0; 6]);
    assert_eq!((a.r, a.n[SIZE]), (Ok(()), 1));
    let a = p.table(ADDTABLES, &table("", "", 0), (1064, &many), [0; 6]);
    assert_eq!(a.r, Err(Errno::ENOMEM));
    // Listed: too little room says how much there must be.
    let a = p.table(GETTABLES, &table("", "", 0), (1064, &[]), [0; 6]);
    assert_eq!((a.r, a.n[SIZE]), (Ok(()), 1));
    let a = p.table(GETTSTATS, &table("", "", 0), (1200, &[0; 1200]), [0; 6]);
    assert_eq!((a.r, a.n[SIZE]), (Ok(()), 1));
    assert_eq!(&a.memory[1024..1026], b"t\0");
    assert_eq!(a.memory[1184..1188], 2u32.to_ne_bytes());
    let a = p.table(CLRTSTATS, &table("", "", 0), (1064, &t), [0; 6]);
    assert_eq!((a.r, a.n[ADDED]), (Ok(()), 1));
}

#[test]
fn what_two_change_at_once_is_all_there() {
    let p = Process::new();
    p.make("", "t", tflag::PERSIST);
    let pf = p.stacks.of(&p.vnet);
    let id = Id::new(b"", b"t", true).unwrap();
    std::thread::scope(|s| {
        for who in 0..4u8 {
            let (pf, id) = (&pf, &id);
            s.spawn(move || {
                for i in 0..200 {
                    let a = net(&std::format!("10.{who}.0.{i}"));
                    let mut a = [crate::tables::Address::read(&a).unwrap()];
                    assert_eq!(pf.add_addresses(id, &mut a, 0), Ok(1));
                }
            });
        }
    });
    assert_eq!(p.told("", "t").unwrap().1, 800);
}

#[test]
fn a_state_counts_for_who_began_it_and_keeps_the_table() {
    let p = Process::new();
    let pf = p.stacks.of(&p.vnet);
    pf.start(&p.vnet).unwrap();
    p.make("", "who", tflag::COUNTERS | tflag::PERSIST);
    p.addresses(ADD, "who", &["10.0.0.1"]);
    let keep = Settings {
        src: of("who", 0),
        keep_state: 1,
        ..pass()
    };
    p.load(&[("", &[(block(), ""), (keep, "")])]);
    let there = ip4(A, B, 17, &[], &udp(5, 53));
    let back = ip4(B, A, 17, &[], &udp(53, 5));
    assert!(p.passes(&there, Dir::In) && p.passes(&back, Dir::Out));
    // In and out, both passed, both for the one who asked.
    assert_eq!(p.told("", "who").unwrap().2[..6], [0, 1, 0, 0, 1, 0]);
    // The rule goes; its state stays, and with it the table.
    p.load(&[("", &[(block(), "")])]);
    let referenced = || p.told("", "who").unwrap().0 & tflag::REFERENCED != 0;
    p.stacks.purge();
    assert!(referenced() && p.passes(&back, Dir::Out));
    assert_eq!(p.told("", "who").unwrap().2[4], 2);
    pf.states.get().unwrap().kill((false, false), |_, _| true);
    p.stacks.purge();
    assert!(!referenced());
}

#[test]
fn tables_are_added_all_or_none() {
    let p = Process::new();
    let add = |all: &[(&str, &str, u32)], how| {
        let all: Vec<u8> = all.iter().flat_map(|t| table(t.0, t.1, t.2)).collect();
        let n = [0, 0, 0, 0, how, 0];
        let a = p.table(ADDTABLES, &table("", "", 0), (1064, &all), n);
        a.r.map(|()| a.n[ADDED])
    };
    let left = || {
        let a = p.table(
            GETTABLES,
            &table("", "", 0),
            (1064, &[]),
            [0, 0, 0, 0, how::EVERYWHERE, 0],
        );
        a.n[SIZE]
    };
    // Flags that nobody may set, after one that is good.
    let bad = [("", "x", 1), ("", "y", tflag::ACTIVE)];
    assert_eq!((add(&bad, 0), left()), (Err(Errno::EINVAL), 0));
    // An anchor too many: those made for the others go too.
    let mut limit = [4u32.to_ne_bytes(), 1u32.to_ne_bytes()].concat();
    p.ioctl(0xc008_4428, &mut limit).unwrap();
    let many = [("", "x", 1), ("a", "x", 1), ("a", "y", 1), ("b", "x", 1)];
    assert_eq!((add(&many, 0), left()), (Err(Errno::ENOMEM), 0));
    // One named twice counts once, on trial too.
    let twice = [("", "x", 1), ("", "x", 3)];
    assert_eq!((add(&twice, how::DUMMY), left()), (Ok(1), 0));
    assert_eq!((add(&twice, 0), left()), (Ok(1), 1));
    // More than are done at once.
    let names: Vec<_> = (0..600).map(|i| std::format!("t{i}")).collect();
    let all: Vec<_> = names.iter().map(|n| ("", n.as_str(), 1)).collect();
    assert_eq!((add(&all, 0), left()), (Ok(600), 601));
    let a = p.table(60, &table("", "", 0), (0, &[]), [0; 6]);
    assert_eq!((a.r, a.n[DELETED], left()), (Ok(()), 601, 0));
}

#[test]
fn who_changes_a_table_without_end_holds_nobody_up() {
    let p = Process::new();
    p.fill("t", &["10.0.0.1"]);
    let pf = p.stacks.of(&p.vnet);
    let id = Id::new(b"", b"t", true).unwrap();
    let all: Vec<_> = (0..4000)
        .map(|i| std::format!("11.0.{}.{}", i / 250, i % 250))
        .collect();
    let all: Vec<_> = all.iter().map(std::string::String::as_str).collect();
    let done = core::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut i = 0u32;
            while !done.load(core::sync::atomic::Ordering::Relaxed) {
                let mut a = net("10.0.0.0");
                a[..4].copy_from_slice(&(0x0c00_0000 + i).to_be_bytes());
                let mut a = [crate::tables::Address::read(&a).unwrap()];
                pf.add_addresses(&id, &mut a, 0).unwrap();
                i += 1;
            }
        });
        for _ in 0..10 {
            let t = p.transaction(81, &[(6, "", 0)]).unwrap()[0];
            let n = [0, 0, 0, 0, how::ADDRESSES, t];
            p.table(DEFINE, &table("", "t", 1), (20, &nets(&all)), n)
                .r
                .unwrap();
            p.transaction(82, &[(6, "", t)]).unwrap();
        }
        done.store(true, core::sync::atomic::Ordering::Relaxed);
    });
    let id = [11, 0, 15, 249];
    p.load(&[("", &[(blocks("t", 0), "")])]);
    assert!(!p.from(id) && p.from([10, 0, 0, 1]));
}

#[test]
fn netlink_changes_tables_too() {
    use crate::tests::{ONE, attributes, ctx, error, host, message, split, word};
    let _one = ONE.lock().unwrap();
    let v = net::Vnet::new(0);
    let stacks = alloc::sync::Arc::new(crate::Stacks::new(host()));
    let reg = net::genl::register(stacks.clone()).unwrap();
    let ask = |m: Vec<u8>| split(&net::netlink::handle_generic(&ctx(true), &v, &m));
    let r = ask(message(16, 3, &[(2, b"pfctl\0")]));
    let a = attributes(&r[0].1[4..]);
    let family = &a.iter().find(|x| x.0 == 1).unwrap().1;
    let family = u16::from_ne_bytes(family[..].try_into().unwrap());
    // One attribute of the answer, or the error.
    let of = |cmd, all: &[(u16, &[u8])]| {
        let r = ask(message(family, cmd, all));
        match error(&r) {
            0 => Ok(attributes(&r[0].1[4..]).remove(0)),
            e => Err(e),
        }
    };
    let four = |n: u32| n.to_ne_bytes().to_vec();
    let eight = |n: u64| n.to_ne_bytes().to_vec();
    let name = (2, &b"t\0"[..]);
    let flags = four(tflag::PERSIST);
    assert_eq!(of(27, &[name, (3, &flags)]), Ok((6, four(1))));
    assert_eq!(of(27, &[name, (3, &flags)]), Ok((6, four(0))));
    // What has flags of its own is not one to be found.
    let refused = Err(Errno::EINVAL.get());
    assert_eq!(of(28, &[name, (3, &flags)]), refused);
    // Nested: the table, and each address by its family, length and bytes.
    let attr = |ty: u16, b: &[u8]| {
        let mut a = u16::try_from(4 + b.len()).unwrap().to_ne_bytes().to_vec();
        a.extend(ty.to_ne_bytes());
        a.extend(b);
        a.resize(a.len().next_multiple_of(4), 0);
        a
    };
    let t = attr(2, b"t\0");
    let one = |i: u8| {
        let mut to = [0; 16];
        to[..4].copy_from_slice(&[10, 0, i, 1]);
        [
            attr(1, &[INET]),
            attr(2, &[32]),
            attr(3, &[0]),
            attr(4, &to),
        ]
        .concat()
    };
    let all: Vec<_> = (0..=255).map(one).collect();
    let request = |n: usize| {
        let mut r: Vec<(u16, &[u8])> = std::vec![(1, &t[..])];
        r.extend((0..n).map(|i| (2, &all[i % 256][..])));
        r
    };
    assert_eq!(of(32, &request(256)), Ok((4, four(256))));
    assert_eq!(of(32, &request(257)), Err(Errno::E2BIG.get()));
    assert_eq!(of(33, &request(2)), Ok((5, four(2))));
    // `PF_TS_*`: the table, its counts, the last how many it holds.
    let r = ask(message(family, 29, &[]));
    let a = attributes(&r[0].1[4..]);
    let types: Vec<_> = a.iter().map(|x| x.0).collect();
    assert_eq!(types, [1, 2, 3, 8, 4, 5, 6, 7]);
    let told = attributes(&a[0].1);
    assert_eq!(told[1], (2, b"t\0".to_vec()));
    assert_eq!(word(&told[2].1), tflag::PERSIST | tflag::ACTIVE);
    assert_eq!((a[1].1.len(), a[3].1.len()), (6 * 12, 2 * 12));
    assert_eq!(a[7].1, eight(254));
    assert_eq!(of(30, &[name]), Ok((9, eight(1))));
    assert_eq!(of(31, &[name]), Ok((5, eight(254))));
    assert_eq!(of(28, &[name]), Ok((5, four(1))));
    assert_eq!(of(26, &[]), Ok((5, four(0))));
    reg.withdraw(&mut std::thread::yield_now);
}
