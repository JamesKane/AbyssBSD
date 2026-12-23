// SPDX-License-Identifier: BSD-2-Clause

use alloc::sync::Arc;
use alloc::vec::Vec;
use std::sync::Mutex;

use abi::errno::Errno;
use net::Vnet;
use net::genl;
use net::netlink::{Ctx, handle_generic};
use net::pfil::Point;
use nv::{NvList, Value};

use crate::{Host, Pf, Stacks, User, WRITE};

/// The families are one list for all tests.
pub(crate) static ONE: Mutex<()> = Mutex::new(());

pub(crate) fn ctx(may_pf: bool) -> Ctx {
    Ctx {
        port: 9,
        may_pf,
        ..Ctx::default()
    }
}

/// For making an interface.
pub(crate) fn cloner() -> net::clone::Ctx {
    net::clone::Ctx {
        now: 0,
        hostuuid: "6b0c3f6e-1111-2222-3333-444455556666".into(),
        jail: "0".into(),
        random: [9; 12],
    }
}

/// A request to family `ty`: command `cmd` with number attributes.
pub(crate) fn message(ty: u16, cmd: u8, attrs: &[(u16, &[u8])]) -> Vec<u8> {
    let mut m = alloc::vec![0u8; 4];
    m.extend_from_slice(&ty.to_ne_bytes());
    // `NLM_F_REQUEST | NLM_F_ACK`.
    m.extend_from_slice(&5u16.to_ne_bytes());
    m.extend_from_slice(&7u32.to_ne_bytes());
    m.extend_from_slice(&0u32.to_ne_bytes());
    m.extend_from_slice(&[cmd, 0, 0, 0]);
    for (ty, data) in attrs {
        let len = u16::try_from(4 + data.len()).unwrap();
        m.extend_from_slice(&len.to_ne_bytes());
        m.extend_from_slice(&ty.to_ne_bytes());
        m.extend_from_slice(data);
        m.resize(m.len().next_multiple_of(4), 0);
    }
    let len = u32::try_from(m.len()).unwrap();
    m[..4].copy_from_slice(&len.to_ne_bytes());
    m
}

/// The messages of an answer: type and body.
pub(crate) fn split(mut r: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    while r.len() >= 16 {
        let len = u32::from_ne_bytes(r[..4].try_into().unwrap()) as usize;
        out.push((u16::from_ne_bytes([r[4], r[5]]), r[16..len].to_vec()));
        r = &r[len.next_multiple_of(4).min(r.len())..];
    }
    out
}

/// The attributes in `b`.
pub(crate) fn attributes(mut b: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    while b.len() >= 4 {
        let len = usize::from(u16::from_ne_bytes([b[0], b[1]]));
        out.push((u16::from_ne_bytes([b[2], b[3]]), b[4..len].to_vec()));
        b = &b[len.next_multiple_of(4).min(b.len())..];
    }
    out
}

pub(crate) fn word(b: &[u8]) -> u32 {
    u32::from_ne_bytes(b.try_into().unwrap())
}

/// What the error message at the end of `r` says, 0 for an acknowledgement.
pub(crate) fn error(r: &[(u16, Vec<u8>)]) -> i32 {
    let (ty, b) = r.last().unwrap();
    assert_eq!(*ty, 2, "NLMSG_ERROR");
    i32::from_ne_bytes(b[..4].try_into().unwrap())
}

/// A kernel whose threads wait by trying again.
pub(crate) fn host() -> Host {
    Host {
        random: || 1,
        kick: || {},
        wait: |done| {
            while !done() {
                std::thread::yield_now();
            }
        },
        wake: || {},
        clock: || 0,
    }
}

#[test]
fn pfctl_finds_the_family_and_talks_to_it() {
    let _one = ONE.lock().unwrap();
    let v = Vnet::new(0);
    let stacks = Arc::new(Stacks::new(Host {
        random: || 0x0102_0304,
        ..host()
    }));
    let reg = genl::register(stacks.clone()).unwrap();
    assert_eq!(genl::register(stacks.clone()).unwrap_err(), Errno::EEXIST);
    let ask = |c: &Ctx, m: Vec<u8>| split(&handle_generic(c, &v, &m));
    // `snl_get_genl_family`.
    let r = ask(&ctx(false), message(16, 3, &[(2, b"pfctl\0")]));
    let a = attributes(&r[0].1[4..]);
    let id = u16::from_ne_bytes(
        a.iter().find(|x| x.0 == 1).unwrap().1[..]
            .try_into()
            .unwrap(),
    );
    assert!(id > 16);
    // Not without the privilege, and no command it lacks.
    assert_eq!(error(&ask(&ctx(false), message(id, 3, &[]))), 1);
    let c = ctx(true);
    assert_eq!(error(&ask(&c, message(id, 200, &[]))), 45);
    // What `/dev/pf` refuses when secure, netlink does too: to stop it or
    // change its rules, but not to look.
    let secure = |securelevel| Ctx {
        securelevel,
        ..ctx(true)
    };
    for cmd in [3, 4, 5, 8, 9, 10, 12, 14, 15, 17, 26] {
        let r = ask(&secure(3), message(id, cmd, &[]));
        assert_eq!(error(&r), Errno::EPERM.get(), "command {cmd}");
    }
    assert_eq!(error(&ask(&secure(3), message(id, 11, &[]))), 0);
    assert_eq!(error(&ask(&secure(2), message(id, 12, &[]))), 0);
    // Start, once; the hooks are there while it runs.
    assert_eq!(error(&ask(&c, message(id, 3, &[]))), 0);
    assert!(v.pfil.hooked(Point::Ip) && v.pfil.hooked(Point::Ip6));
    assert_eq!(error(&ask(&c, message(id, 3, &[]))), Errno::EEXIST.get());
    // The log interface, then the status: one reply and its end.
    assert_eq!(error(&ask(&c, message(id, 10, &[(1, b"em0\0")]))), 0);
    let r = ask(&c, message(id, 11, &[]));
    assert_eq!((r.len(), r[0].0, r[0].1[0], error(&r)), (2, id, 11, 0));
    let a = attributes(&r[0].1[4..]);
    let get = |ty| &a.iter().find(|x| x.0 == ty).unwrap().1;
    assert_eq!(get(1)[..], b"em0\0"[..]);
    assert_eq!(get(2)[..], [1]);
    assert_eq!(word(get(5)), 0x0102_0304u32.swap_bytes());
    assert_eq!(a.iter().filter(|x| x.0 == 10).count(), 17);
    assert_eq!(attributes(get(15)).len(), 8);
    assert_eq!(attributes(get(10))[1], (2, b"match\0".to_vec()));
    // Timeouts and limits: read, set, out of range.
    let n = |v: u32| v.to_ne_bytes();
    let r = ask(&c, message(id, 16, &[(1, &n(2))]));
    assert_eq!(attributes(&r[0].1[4..]), [(2, n(86400).to_vec())]);
    assert_eq!(
        error(&ask(&c, message(id, 15, &[(1, &n(15)), (2, &n(0))]))),
        0
    );
    let r = ask(&c, message(id, 16, &[(1, &n(15))]));
    assert_eq!(attributes(&r[0].1[4..]), [(2, n(1).to_vec())]);
    for cmd in [16, 18] {
        let r = ask(&c, message(id, cmd, &[(1, &n(25))]));
        assert_eq!(error(&r), Errno::EINVAL.get());
    }
    assert_eq!(
        error(&ask(&c, message(id, 17, &[(1, &n(0)), (2, &n(5))]))),
        0
    );
    let r = ask(&c, message(id, 18, &[(1, &n(0))]));
    assert_eq!(attributes(&r[0].1[4..]), [(2, n(5).to_vec())]);
    // Stop, once.
    assert_eq!(error(&ask(&c, message(id, 4, &[]))), 0);
    assert_eq!(error(&ask(&c, message(id, 4, &[]))), Errno::ENOENT.get());
    assert!(!v.pfil.hooked(Point::Ip) && !v.pfil.hooked(Point::Ip6));
    // Unloaded: running or not, nothing of it is left.
    assert_eq!(error(&ask(&c, message(id, 3, &[]))), 0);
    reg.withdraw(&mut std::thread::yield_now);
    assert_eq!(error(&ask(&c, message(id, 11, &[]))), 45);
    stacks.shut(&mut std::thread::yield_now);
    assert!(!v.pfil.hooked(Point::Ip));
}

#[test]
fn each_stack_has_its_own_and_takes_it_along() {
    let stacks = Stacks::new(host());
    let (a, b) = (Vnet::new(0), Vnet::new(0));
    stacks.of(&a).start(&a).unwrap();
    assert!(a.pfil.hooked(Point::Ip) && !b.pfil.hooked(Point::Ip));
    assert_eq!(stacks.of(&b).stop(&b).unwrap_err(), Errno::ENOENT);
    let of_a = Arc::downgrade(&stacks.of(&a));
    // A jail ends with its filter running.
    drop(a);
    net::view::drain();
    let _ = stacks.of(&b);
    assert!(of_a.upgrade().is_none());
    stacks.shut(&mut std::thread::yield_now);
}

/// One buffer of a process, at address 0x1000.
struct Memory(Mutex<Vec<u8>>);

impl User for Memory {
    fn copy_in(&self, from: u64, to: &mut [u8]) -> Result<(), Errno> {
        if from != 0x1000 {
            return Err(Errno::EFAULT);
        }
        to.copy_from_slice(&self.0.lock().unwrap()[..to.len()]);
        Ok(())
    }
    fn copy_out(&self, from: &[u8], to: u64) -> Result<(), Errno> {
        if to != 0x1000 {
            return Err(Errno::EFAULT);
        }
        *self.0.lock().unwrap() = from.to_vec();
        Ok(())
    }
}

#[test]
fn the_device_answers_what_pfctl_still_asks_it() {
    let v = Vnet::new(0);
    let stacks = Stacks::new(host());
    let user = Memory(Mutex::new(Vec::new()));
    let ask = |req: u32, arg: &mut [u8], how| stacks.ioctl(&v, req, arg, how, &user);
    let read = (1, false);
    let write = (1 | WRITE, false);
    let iowr = |n: u32, size: u32| 0xc000_4400 | size << 16 | n;
    // No ALTQ, on a file open for reading or for writing.
    for how in [read, write] {
        let r = ask(iowr(47, 512), &mut [0; 512], how);
        assert_eq!(r, Err(Errno::ENODEV));
    }
    // The limit of states.
    let mut a = [0u8; 8];
    ask(iowr(39, 8), &mut a, read).unwrap();
    assert_eq!(word(&a[4..]), 100_000);
    // A change needs a file open for writing, and a low securelevel.
    let mut set = [0u8; 8];
    set[4..].copy_from_slice(&7u32.to_ne_bytes());
    assert_eq!(ask(iowr(40, 8), &mut set, read), Err(Errno::EACCES));
    assert_eq!(ask(iowr(40, 8), &mut set, (3, true)), Err(Errno::EPERM));
    ask(iowr(40, 8), &mut set, write).unwrap();
    assert_eq!(word(&set[4..]), 100_000, "the one before");
    // SYN cookies: too little room, how much there must be, and the list.
    let place = |data: u64, len: u64, room: u64| {
        [data, len, room]
            .iter()
            .flat_map(|w| w.to_ne_bytes())
            .collect::<Vec<u8>>()
    };
    let mut nv = place(0x1000, 0, 4);
    assert_eq!(ask(iowr(94, 24), &mut nv, read), Err(Errno::ENOSPC));
    let mut nv = place(0x1000, 0, 0);
    ask(iowr(94, 24), &mut nv, read).unwrap();
    let len = u64::from_ne_bytes(nv[8..16].try_into().unwrap());
    let mut nv = place(0x1000, 0, len);
    ask(iowr(94, 24), &mut nv, read).unwrap();
    let l = NvList::unpack(&user.0.lock().unwrap()).unwrap();
    assert_eq!(l.get_bool("adaptive"), Some(true));
    assert_eq!(l.get_number("highwater"), Some(0));
    // Set: the mode, and marks the wrong way round.
    let mut l = NvList::new();
    l.add("enabled", Value::Bool(true));
    l.add("adaptive", Value::Bool(false));
    l.add("highwater", Value::Number(25_000));
    let give = |l: &NvList| {
        let b = l.pack();
        let len = b.len() as u64;
        *user.0.lock().unwrap() = b;
        place(0x1000, len, len)
    };
    ask(iowr(95, 24), &mut give(&l), write).unwrap();
    assert_eq!(stacks.of(&v).syncookies().get_bool("adaptive"), Some(false));
    l.add("lowwater", Value::Number(30_000));
    assert_eq!(ask(iowr(95, 24), &mut give(&l), write), Err(Errno::EINVAL));
    let mut l = NvList::new();
    l.add("enabled", Value::Bool(false));
    l.add("adaptive", Value::Bool(false));
    l.add("highwater", Value::Number(25_000));
    ask(iowr(95, 24), &mut give(&l), write).unwrap();
    assert_eq!(stacks.of(&v).syncookies().get_bool("enabled"), Some(false));
    let reassemble = |on: u32| ask(iowr(102, 4), &mut on.to_ne_bytes(), write);
    reassemble(1).unwrap();
    reassemble(0).unwrap();
    // Too long a list, a bad address, and one that is no list.
    let mut nv = place(0x1000, 1 << 40, 0);
    assert_eq!(ask(iowr(95, 24), &mut nv, write), Err(Errno::ENOMEM));
    let mut nv = place(0x2000, 8, 0);
    assert_eq!(ask(iowr(95, 24), &mut nv, write), Err(Errno::EFAULT));
    *user.0.lock().unwrap() = alloc::vec![0xff; 32];
    let mut nv = place(0x1000, 32, 0);
    assert_eq!(ask(iowr(95, 24), &mut nv, write), Err(Errno::EBADMSG));
}

#[test]
fn defaults_are_freebsds() {
    let pf = Pf::new(host());
    let s = pf.settings.lock();
    assert_eq!(s.timeouts[crate::Timeout::AdaptiveEnd as usize], 120_000);
    assert_eq!(s.timeouts[crate::Timeout::TsDiff as usize], 30);
    assert_eq!(s.timeouts[crate::Timeout::SctpClosed as usize], 90);
    assert_eq!(s.limits[crate::Limit::TableEntries as usize], 200_000);
}

/// A process's memory from 0x1000, and `/dev/pf` open for writing.
pub(crate) struct Process {
    pub(crate) vnet: Arc<Vnet>,
    pub(crate) stacks: Stacks,
    memory: Mutex<Vec<u8>>,
}

impl User for Process {
    fn copy_in(&self, from: u64, to: &mut [u8]) -> Result<(), Errno> {
        let at = usize::try_from(from.checked_sub(0x1000).ok_or(Errno::EFAULT)?).unwrap();
        let m = self.memory.lock().unwrap();
        to.copy_from_slice(m.get(at..at + to.len()).ok_or(Errno::EFAULT)?);
        Ok(())
    }
    fn copy_out(&self, from: &[u8], to: u64) -> Result<(), Errno> {
        let at = usize::try_from(to.checked_sub(0x1000).ok_or(Errno::EFAULT)?).unwrap();
        let mut m = self.memory.lock().unwrap();
        let to = m.get_mut(at..at + from.len()).ok_or(Errno::EFAULT)?;
        to.copy_from_slice(from);
        Ok(())
    }
}

impl Process {
    pub(crate) fn new() -> Self {
        let p = Self {
            vnet: Vnet::new(0),
            stacks: Stacks::new(host()),
            memory: Mutex::new(Vec::new()),
        };
        // As `pfctl` has it with any rules it loads.
        p.stacks.of(&p.vnet).cookies_when.lock().0 = crate::Syncookies::Never;
        p
    }

    pub(crate) fn set_memory(&self, b: Vec<u8>) {
        *self.memory.lock().unwrap() = b;
    }

    pub(crate) fn get_memory(&self) -> Vec<u8> {
        self.memory.lock().unwrap().clone()
    }

    pub(crate) fn ioctl(&self, req: u32, arg: &mut [u8]) -> Result<(), Errno> {
        self.stacks
            .ioctl(&self.vnet, req, arg, (1 | WRITE, false), self)
    }

    /// Request `n` (81 begin, 82 commit, 83 roll back) with parts, anchors
    /// and tickets: the tickets after it.
    pub(crate) fn transaction(&self, n: u32, all: &[(i32, &str, u32)]) -> Result<Vec<u32>, Errno> {
        let mut m = Vec::new();
        for (part, anchor, ticket) in all {
            m.extend_from_slice(&part.to_ne_bytes());
            m.extend_from_slice(anchor.as_bytes());
            m.resize(m.len().next_multiple_of(1032) - 4, 0);
            m.extend_from_slice(&ticket.to_ne_bytes());
        }
        *self.memory.lock().unwrap() = m;
        let mut arg = Vec::new();
        arg.extend_from_slice(&i32::try_from(all.len()).unwrap().to_ne_bytes());
        arg.extend_from_slice(&1032i32.to_ne_bytes());
        arg.extend_from_slice(&0x1000u64.to_ne_bytes());
        self.ioctl(0xc010_4400 | n, &mut arg)?;
        let m = self.memory.lock().unwrap();
        Ok(m.chunks(1032).map(|e| word(&e[1028..])).collect())
    }

    /// Request `n`, which takes a list and may give one back.
    pub(crate) fn list(&self, n: u32, l: &NvList) -> Result<NvList, Errno> {
        const ROOM: usize = 4096;
        let mut m = l.pack();
        let len = m.len() as u64;
        m.resize(ROOM, 0);
        *self.memory.lock().unwrap() = m;
        let mut arg = [0x1000, len, ROOM as u64].map(u64::to_ne_bytes).concat();
        self.ioctl(0xc018_4400 | n, &mut arg)?;
        let len = u64::from_ne_bytes(arg[8..16].try_into().unwrap());
        let m = self.memory.lock().unwrap();
        Ok(NvList::unpack(&m[..usize::try_from(len).unwrap()]).unwrap())
    }

    pub(crate) fn anchors(&self, path: &str) -> Result<Vec<Vec<u8>>, Errno> {
        let pf = self.stacks.of(&self.vnet);
        let mut r = pf.rulesets.lock();
        (0..r.count(path.as_bytes())?)
            .map(|i| r.name(path.as_bytes(), i))
            .collect()
    }
}

#[test]
fn a_transaction_is_whole_or_nothing() {
    let p = Process::new();
    let t = p
        .transaction(81, &[(1, "", 0), (6, "", 0), (7, "", 0)])
        .unwrap();
    assert_eq!(t, [1, 1, 1]);
    // One stale ticket: none of it.
    let commit = |f, t, e| p.transaction(82, &[(1, "", f), (6, "", t), (7, "", e)]);
    assert_eq!(commit(1, 9, 1), Err(Errno::EBUSY));
    assert_eq!(commit(1, 1, 9), Err(Errno::EINVAL));
    let info = || {
        let pf = p.stacks.of(&p.vnet);
        let mut r = pf.rulesets.lock();
        r.info(b"", 0).unwrap()
    };
    assert_eq!(info(), (0, 0));
    commit(1, 1, 1).unwrap();
    assert_eq!(info(), (0, 1));
    // Not twice; and a later beginning replaces the one before.
    assert_eq!(commit(1, 1, 1), Err(Errno::EBUSY));
    assert_eq!(p.transaction(81, &[(1, "", 0)]).unwrap(), [2]);
    assert_eq!(p.transaction(81, &[(1, "", 0)]).unwrap(), [3]);
    assert_eq!(p.transaction(82, &[(1, "", 2)]), Err(Errno::EBUSY));
    // Rolling back the wrong one does nothing, the right one closes it.
    p.transaction(83, &[(1, "", 2)]).unwrap();
    p.transaction(83, &[(1, "", 3)]).unwrap();
    assert_eq!(p.transaction(82, &[(1, "", 3)]), Err(Errno::EBUSY));
    // No such parts; no such size of element; too many; none at all.
    for part in [5, 8, -1] {
        assert_eq!(p.transaction(81, &[(part, "", 0)]), Err(Errno::EINVAL));
    }
    let mut arg = [0u8; 16];
    assert_eq!(p.ioctl(0xc010_4451, &mut arg), Err(Errno::ENODEV));
    arg[4..8].copy_from_slice(&1032i32.to_ne_bytes());
    p.ioctl(0xc010_4451, &mut arg).unwrap();
    for n in [-1i32, 65536] {
        arg[..4].copy_from_slice(&n.to_ne_bytes());
        assert_eq!(p.ioctl(0xc010_4451, &mut arg), Err(Errno::EINVAL));
    }
}

#[test]
fn anchors_come_with_their_parents_and_go_when_empty() {
    let p = Process::new();
    let begin = |a| p.transaction(81, &[(1, a, 0)]);
    let t = begin("b/c/d").unwrap();
    begin("/a").unwrap();
    begin("b/x").unwrap();
    assert_eq!(p.anchors("").unwrap(), [b"a", b"b"]);
    assert_eq!(p.anchors("b").unwrap(), [b"c", b"x"]);
    assert_eq!(p.anchors("/b/c").unwrap(), [b"d"]);
    assert_eq!(p.anchors("c"), Err(Errno::ENOENT));
    // Committed with nothing in it: it goes, and `b/c`, but `b` has `x`.
    p.transaction(82, &[(1, "b/c/d", t[0])]).unwrap();
    assert_eq!(p.anchors("b").unwrap(), [b"x"]);
    // Names that cannot be leave nothing behind.
    let long = std::string::String::from("n/") + &"y".repeat(64);
    for a in ["q//r", long.as_str()] {
        assert_eq!(begin(a), Err(Errno::EINVAL), "{a}");
    }
    assert_eq!(p.anchors("").unwrap(), [b"a", b"b"]);
    // `ab` is not in `a`.
    begin("ab/z").unwrap();
    assert_eq!(p.anchors("a").unwrap(), [b""; 0]);
    // No more than the limit, `b/x` being two.
    let mut limit = [4u32.to_ne_bytes(), 5u32.to_ne_bytes()].concat();
    p.ioctl(0xc008_4428, &mut limit).unwrap();
    assert_eq!(begin("one/two"), Err(Errno::EINVAL));
    assert_eq!(p.anchors("").unwrap().len(), 3);
    // Ethernet's are others.
    assert_eq!(p.transaction(83, &[(7, "ab", 0)]), Err(Errno::EINVAL));
}

#[test]
fn fingerprints_are_kept_and_told() {
    let p = Process::new();
    let print = |window: u16, class: &str| {
        let mut b = [0u8; 136];
        b[..8].fill(0xaa);
        b[8..12].copy_from_slice(&7u32.to_ne_bytes());
        b[16..16 + class.len()].copy_from_slice(class.as_bytes());
        b[112] = 3;
        b[120..122].copy_from_slice(&window.to_ne_bytes());
        b[130] = 64;
        b
    };
    let add = |mut b: [u8; 136]| p.ioctl(0xc088_444f, &mut b);
    add(print(1, "One")).unwrap();
    add(print(2, "Two")).unwrap();
    add(print(1, "Uno")).unwrap();
    assert_eq!(add(print(1, "One")), Err(Errno::EEXIST));
    let get = |n: i32| {
        let mut b = [0xffu8; 136];
        b[132..].copy_from_slice(&n.to_ne_bytes());
        p.ioctl(0xc088_4450, &mut b).map(|()| b)
    };
    // Those of one look together, the last first.
    for (n, (window, class)) in [(1, b"Uno"), (1, b"One"), (2, b"Two")].iter().enumerate() {
        let b = get(i32::try_from(n).unwrap()).unwrap();
        assert_eq!(&b[16..19], *class);
        assert_eq!((b[120], b[130]), (*window, 64));
        assert_eq!(b[..8], [0; 8], "no pointer comes back");
    }
    for n in [3, -1] {
        assert_eq!(get(n).unwrap_err(), Errno::EBUSY);
    }
    p.ioctl(0x2000_444e, &mut []).unwrap();
    assert_eq!(get(0).unwrap_err(), Errno::EBUSY);
}

#[test]
fn interfaces_are_listed_and_marked() {
    let p = Process::new();
    let list = |filter: &str, room: usize| {
        *p.memory.lock().unwrap() = alloc::vec![0; 216 * room];
        let mut arg = [0u8; 40];
        arg[..filter.len()].copy_from_slice(filter.as_bytes());
        arg[16..24].copy_from_slice(&0x1000u64.to_ne_bytes());
        arg[24..28].copy_from_slice(&216u32.to_ne_bytes());
        arg[28..32].copy_from_slice(&u32::try_from(room).unwrap().to_ne_bytes());
        p.ioctl(0xc028_4457, &mut arg).unwrap();
        let m = p.memory.lock().unwrap();
        let names: Vec<_> = m
            .chunks(216)
            .map(|k| {
                let name = std::str::from_utf8(&k[..16]).unwrap();
                let name = std::string::String::from(name.trim_end_matches('\0'));
                (name, word(&k[172..176]), k[184] != 0)
            })
            .collect();
        (names, word(&arg[28..32]))
    };
    let k = |n: &str, f, g| (std::string::String::from(n), f, g);
    let (names, n) = list("", 3);
    assert_eq!(
        names,
        [k("all", 0, true), k("lo", 0, true), k("lo0", 0, false)]
    );
    assert_eq!(n, 3);
    // Too little room: one more than there is.
    assert_eq!(list("", 1), (alloc::vec![k("all", 0, true)], 2));
    let mark = |req: u32, name: &str| {
        let mut arg = [0u8; 40];
        arg[..name.len()].copy_from_slice(name.as_bytes());
        arg[36..].copy_from_slice(&0x100u32.to_ne_bytes());
        p.ioctl(req, &mut arg).unwrap();
    };
    // A group marks its interfaces; a name nothing has yet is kept.
    mark(0xc028_4459, "lo");
    mark(0xc028_4459, "em0");
    let (names, _) = list("", 4);
    let all = [
        k("all", 0, true),
        k("em0", 0x100, false),
        k("lo", 0x100, true),
        k("lo0", 0x100, false),
    ];
    assert_eq!(names, all);
    assert_eq!(list("lo", 2).1, 2);
    // Cleared for all: `em0` is nothing now.
    mark(0xc028_445a, "");
    assert_eq!(list("", 3).1, 3);
    // A wrong size of record.
    assert_eq!(p.ioctl(0xc028_4457, &mut [0; 40]), Err(Errno::ENODEV));
}

#[test]
fn ethernet_anchors_are_told() {
    let p = Process::new();
    let t = p.transaction(81, &[(7, "e/f", 0), (7, "g", 0)]).unwrap();
    assert_eq!(t, [1, 1]);
    let ask = |n, l: &NvList| p.list(n, l);
    let list = |key: &str, path: &str, nr: Option<u64>| {
        let mut l = NvList::new();
        l.add(key, Value::String(path.into()));
        if let Some(n) = nr {
            l.add("nr", Value::Number(n));
        }
        l
    };
    assert_eq!(
        ask(100, &list("path", "", None)).unwrap().get_number("nr"),
        Some(2)
    );
    let l = ask(101, &list("path", "/e", Some(0))).unwrap();
    assert_eq!(
        (l.get_string("name"), l.get_string("path")),
        (Some("f"), Some("e"))
    );
    assert_eq!(ask(101, &list("path", "", Some(2))), Err(Errno::EBUSY));
    assert_eq!(ask(100, &list("path", "h", None)), Err(Errno::ENOENT));
    assert_eq!(
        ask(99, &list("anchor", "", None)).unwrap().get_number("nr"),
        Some(0)
    );
    assert_eq!(ask(99, &list("path", "", None)), Err(Errno::EBADMSG));
}
