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

use crate::{Pf, Stacks, User, WRITE};

/// The families are one list for all tests.
static ONE: Mutex<()> = Mutex::new(());

fn ctx(may_pf: bool) -> Ctx {
    Ctx {
        port: 9,
        may_pf,
        ..Ctx::default()
    }
}

/// A request to family `ty`: command `cmd` with number attributes.
fn message(ty: u16, cmd: u8, attrs: &[(u16, &[u8])]) -> Vec<u8> {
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
fn split(mut r: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    while r.len() >= 16 {
        let len = u32::from_ne_bytes(r[..4].try_into().unwrap()) as usize;
        out.push((u16::from_ne_bytes([r[4], r[5]]), r[16..len].to_vec()));
        r = &r[len.next_multiple_of(4).min(r.len())..];
    }
    out
}

/// The attributes in `b`.
fn attributes(mut b: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    while b.len() >= 4 {
        let len = usize::from(u16::from_ne_bytes([b[0], b[1]]));
        out.push((u16::from_ne_bytes([b[2], b[3]]), b[4..len].to_vec()));
        b = &b[len.next_multiple_of(4).min(b.len())..];
    }
    out
}

fn word(b: &[u8]) -> u32 {
    u32::from_ne_bytes(b.try_into().unwrap())
}

/// What the error message at the end of `r` says, 0 for an acknowledgement.
fn error(r: &[(u16, Vec<u8>)]) -> i32 {
    let (ty, b) = r.last().unwrap();
    assert_eq!(*ty, 2, "NLMSG_ERROR");
    i32::from_ne_bytes(b[..4].try_into().unwrap())
}

#[test]
fn pfctl_finds_the_family_and_talks_to_it() {
    let _one = ONE.lock().unwrap();
    let v = Vnet::new(0);
    let stacks = Arc::new(Stacks::new(|| 0x0102_0304));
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
    let stacks = Stacks::new(|| 1);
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
    let stacks = Stacks::new(|| 1);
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
    let pf = Pf::new(0);
    let s = pf.settings.lock();
    assert_eq!(s.timeouts[crate::Timeout::AdaptiveEnd as usize], 120_000);
    assert_eq!(s.timeouts[crate::Timeout::TsDiff as usize], 30);
    assert_eq!(s.timeouts[crate::Timeout::SctpClosed as usize], 90);
    assert_eq!(s.limits[crate::Limit::TableEntries as usize], 200_000);
}
