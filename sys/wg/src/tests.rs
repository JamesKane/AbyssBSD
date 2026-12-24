// SPDX-License-Identifier: BSD-2-Clause
//! Two sides of the protocol talking to each other.

extern crate std;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::Cell;
use std::collections::HashSet;

use abi::errno::Errno;

use crate::cookie::{Checker, Limiter, Macs, Maker, Source};
use crate::noise::{Keypair, Local, REJECT_AFTER_MESSAGES, Remote};
use crate::{Env, SECOND};

const MS: u64 = SECOND / 1000;

/// A clock, and bytes that never repeat.
struct World {
    now: Cell<u64>,
    seed: Cell<u64>,
}

impl World {
    fn new() -> Self {
        Self {
            now: Cell::new(1000 * SECOND),
            seed: Cell::new(1),
        }
    }

    fn run<R>(&self, f: impl FnOnce(&Env<'_>) -> R) -> R {
        let random = |b: &mut [u8]| {
            for b in b {
                // splitmix64.
                let s = self.seed.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
                self.seed.set(s);
                let z = (s ^ s >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
                *b = (z ^ z >> 31).to_le_bytes()[0];
            }
        };
        let now = self.now.get();
        f(&Env {
            now,
            real: (now / SECOND, u32::try_from(now % SECOND).unwrap()),
            random: &random,
        })
    }

    fn pass(&self, ns: u64) {
        self.now.set(self.now.get() + ns);
    }
}

type Peer = Arc<Remote<&'static str>>;

struct Two {
    w: World,
    a: Local<&'static str>,
    b: Local<&'static str>,
    /// B, as A knows it.
    to_b: Peer,
    to_a: Peer,
}

fn two() -> Two {
    let (a, b) = (Local::new(), Local::new());
    a.set_private(&[0x11; 32]);
    b.set_private(&[0x22; 32]);
    let to_b = a.add(b.keys().unwrap().0, "b").unwrap();
    let to_a = b.add(a.keys().unwrap().0, "a").unwrap();
    Two {
        w: World::new(),
        a,
        b,
        to_b,
        to_a,
    }
}

impl Two {
    /// A begins, B answers.
    fn shake(&self) -> Result<(), Errno> {
        let m = self.w.run(|e| self.to_b.create_initiation(&self.a, e))?;
        let r = self.w.run(|e| self.b.consume_initiation(&m, e))?;
        assert!(Arc::ptr_eq(&r, &self.to_a));
        let m = self.w.run(|e| r.create_response(&self.b, e))?;
        let r = self.w.run(|e| self.a.consume_response(&m, e))?;
        assert!(Arc::ptr_eq(&r, &self.to_b));
        Ok(())
    }
}

/// `text` from `from`'s peer to `l`: whether it is taken, and whether it is
/// the first under the pair.
fn say(w: &World, from: &Peer, l: &Local<&'static str>, text: &[u8]) -> Option<bool> {
    let k = w.run(|e| from.current(e))?;
    let n = k.next_nonce()?;
    let mut data = text.to_vec();
    let mut s = k.seal(n);
    s.encrypt(&mut data);
    let tag = s.finish();
    assert_ne!(data, text);

    let k = l.keypair(k.remote_index)?;
    let mut s = w.run(|e| k.open(n, e))?;
    s.decrypt(&mut data);
    assert_eq!(s.finish(), tag);
    assert_eq!(data, text);
    assert!(k.is_new(n));
    assert!(!k.is_new(n), "the same once more");
    Some(k.received_with(l))
}

#[test]
fn a_handshake_gives_both_the_same_keys() {
    let t = two();
    assert!(say(&t.w, &t.to_b, &t.b, b"too soon").is_none());
    t.shake().unwrap();
    // B may send only when it has seen that A has the keys.
    assert!(t.w.run(|e| t.to_a.current(e)).is_none());
    assert_eq!(say(&t.w, &t.to_b, &t.b, b"hello"), Some(true));
    assert_eq!(say(&t.w, &t.to_b, &t.b, b"again"), Some(false));
    assert_eq!(say(&t.w, &t.to_a, &t.a, b"hello yourself"), Some(false));
}

#[test]
fn the_other_key_must_be_the_same() {
    let t = two();
    t.to_b.set_psk(Some(&[5; 32]));
    assert_eq!(t.shake(), Err(Errno::EINVAL));
    t.w.pass(6 * SECOND);
    t.to_a.set_psk(Some(&[5; 32]));
    t.shake().unwrap();
    assert_eq!(say(&t.w, &t.to_b, &t.b, b"hello"), Some(true));
    assert_eq!(t.to_a.psk(), Some([5; 32]));
    // One of zeros is none.
    t.to_a.set_psk(Some(&[0; 32]));
    assert_eq!(t.to_a.psk(), None);
}

#[test]
fn what_is_not_a_peers_is_refused() {
    let t = two();
    let m = t.w.run(|e| t.to_b.create_initiation(&t.a, e)).unwrap();
    let refused = |m| t.w.run(|e| t.b.consume_initiation(m, e)).unwrap_err() == Errno::EINVAL;
    // A bit changed, wherever it is.
    let mut x = m.clone();
    x.ephemeral[4] ^= 1;
    assert!(refused(&x));
    let mut x = m.clone();
    x.fixed[40] ^= 1;
    assert!(refused(&x));
    let mut x = m.clone();
    x.timestamp[0] ^= 1;
    assert!(refused(&x));
    // From one that B does not know.
    let c = Local::new();
    c.set_private(&[0x33; 32]);
    let c_to_b = c.add(t.b.keys().unwrap().0, "b").unwrap();
    let x = t.w.run(|e| c_to_b.create_initiation(&c, e)).unwrap();
    assert!(refused(&x));
    // None of these is in the way of the real one, which is good once.
    let r = t.w.run(|e| t.b.consume_initiation(&m, e)).unwrap();
    t.w.pass(SECOND);
    assert!(refused(&m));
    // An answer changed, or to something else, and then the real one.
    let m = t.w.run(|e| r.create_response(&t.b, e)).unwrap();
    let refused = |m| t.w.run(|e| t.a.consume_response(m, e)).unwrap_err() == Errno::EINVAL;
    let mut x = m.clone();
    x.nothing[0] ^= 1;
    assert!(refused(&x));
    let mut x = m.clone();
    x.receiver ^= 1;
    assert!(refused(&x));
    t.w.run(|e| t.a.consume_response(&m, e)).unwrap();
    assert!(refused(&m));
    // Without a handshake there is nothing to answer.
    assert!(t.w.run(|e| t.to_a.create_response(&t.b, e)).is_err());
}

#[test]
fn a_peer_is_heard_so_often() {
    let t = two();
    let begin = || t.w.run(|e| t.to_b.create_initiation(&t.a, e));
    let first = begin().unwrap();
    assert!(!t.w.run(|e| t.to_b.may_initiate(e)));
    assert_eq!(begin().unwrap_err(), Errno::EINVAL);
    // Cleared, it may at once; but the other side does not take it so soon.
    t.to_b.clear_handshake(&t.a);
    t.w.pass(17 * MS);
    let second = begin().unwrap();
    t.w.run(|e| t.b.consume_initiation(&first, e)).unwrap();
    assert!(t.w.run(|e| t.b.consume_initiation(&second, e)).is_err());
    t.w.pass(5 * SECOND + 1);
    let third = begin().unwrap();
    t.w.run(|e| t.b.consume_initiation(&third, e)).unwrap();
}

#[test]
fn pairs_follow_each_other() {
    let t = two();
    t.shake().unwrap();
    say(&t.w, &t.to_b, &t.b, b"1").unwrap();
    let old = t.w.run(|e| t.to_b.current(e)).unwrap();
    let late = old.next_nonce().unwrap();
    // The one that began it asks for another after two minutes.
    t.w.pass(119 * SECOND);
    assert!(!t.w.run(|e| t.to_b.is_stale_to_send(e)));
    t.w.pass(2 * SECOND);
    assert!(t.w.run(|e| t.to_b.is_stale_to_send(e)));
    assert!(!t.w.run(|e| t.to_b.is_stale_to_receive(e)));
    assert!(!t.w.run(|e| t.to_a.is_stale_to_send(e)));
    t.shake().unwrap();
    assert_eq!(say(&t.w, &t.to_b, &t.b, b"2"), Some(true));
    // What was sent under the one before is still taken.
    let k = t.b.keypair(old.remote_index).unwrap();
    assert!(t.w.run(|e| k.open(late, e)).is_some() && k.is_new(late));
    assert!(!k.received_with(&t.b));
    // After another it is gone, and its index with it.
    t.w.pass(121 * SECOND);
    t.shake().unwrap();
    say(&t.w, &t.to_b, &t.b, b"3").unwrap();
    assert!(t.b.keypair(old.remote_index).is_none());
    assert!(t.b.by_index(old.remote_index).is_none());
    // One too old is of no use to either side.
    let k = t.w.run(|e| t.to_b.current(e)).unwrap();
    let far = t.b.keypair(k.remote_index).unwrap();
    t.w.pass(181 * SECOND);
    assert!(t.w.run(|e| far.open(9, e)).is_none());
    assert!(t.w.run(|e| t.to_b.current(e)).is_none());
    assert_eq!(k.next_nonce(), None);
}

#[test]
fn a_new_private_key_ends_what_the_old_one_had() {
    let t = two();
    t.shake().unwrap();
    say(&t.w, &t.to_b, &t.b, b"1").unwrap();
    t.a.set_private(&[0x44; 32]);
    assert!(t.w.run(|e| t.to_b.current(e)).is_none());
    // What B still sends is taken.
    say(&t.w, &t.to_a, &t.a, b"2").unwrap();
    // B does not know the new one, until it is told.
    assert_eq!(t.shake(), Err(Errno::EINVAL));
    t.b.remove(&t.to_a);
    let to_a = t.b.add(t.a.keys().unwrap().0, "a").unwrap();
    t.w.pass(6 * SECOND);
    let t = Two { to_a, ..t };
    t.shake().unwrap();
    say(&t.w, &t.to_b, &t.b, b"3").unwrap();
}

#[test]
fn a_peer_that_is_removed_leaves_nothing() {
    let t = two();
    t.shake().unwrap();
    say(&t.w, &t.to_b, &t.b, b"1").unwrap();
    let k = t.w.run(|e| t.to_b.current(e)).unwrap();
    assert_eq!(t.a.add(*t.to_b.public(), "b").unwrap_err(), Errno::EEXIST);
    t.w.pass(6 * SECOND);
    let m = t.w.run(|e| t.to_b.create_initiation(&t.a, e)).unwrap();
    assert!(t.a.by_index(m.sender).is_some());
    t.a.remove(&t.to_b);
    assert!(t.a.by_index(m.sender).is_none());
    assert!(t.w.run(|e| t.to_b.current(e)).is_none());
    drop(k);
    assert_eq!(Arc::strong_count(&t.to_b), 1);
    // One that is no peer begins nothing.
    t.w.pass(6 * SECOND);
    assert!(t.w.run(|e| t.to_b.create_initiation(&t.a, e)).is_err());
    assert_eq!(Arc::strong_count(&t.to_b), 1);
}

fn pair(t: &Two) -> Arc<Keypair<&'static str>> {
    t.shake().unwrap();
    t.w.run(|e| t.to_b.current(e)).unwrap()
}

/// Against a set of all nonces seen, for steps near and far.
#[test]
fn each_nonce_is_new_once() {
    let t = two();
    let k = pair(&t);
    let mut seen = HashSet::new();
    let (mut top, mut x) = (0u64, 7u64);
    for i in 0..200_000u64 {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let r = x >> 33;
        let n = match i % 1000 {
            0 => top + r % 20_000,
            1..500 => top + r % 3,
            _ => top.saturating_sub(r % 9000),
        };
        // The window ends 8128 under the highest one.
        let want = n + 8128 >= top && seen.insert(n);
        assert_eq!(k.is_new(n), want, "{n}, the highest {top}");
        top = top.max(n);
    }
}

#[test]
fn nonces_end() {
    let t = two();
    let k = pair(&t);
    assert!(k.is_new(REJECT_AFTER_MESSAGES - 1));
    assert!(!k.is_new(REJECT_AFTER_MESSAGES - 1));
    assert!(!k.is_new(REJECT_AFTER_MESSAGES));
    assert!(!k.is_new(u64::MAX));
    assert!(!k.is_new(0));
    assert!(k.is_new(REJECT_AFTER_MESSAGES - 2));
    assert!(t.w.run(|e| k.open(5, e)).is_none());
}

#[test]
fn cookies_are_for_one_address() {
    let w = World::new();
    let public = [9; 32];
    let (m, c, l) = (Maker::new(&public), Checker::new(), Limiter::new());
    let from = Source::V4([10, 0, 0, 1], [1, 2]);
    let other = Source::V4([10, 0, 0, 1], [1, 3]);
    let check = |macs: &Macs, from, limited: bool| {
        let limit = limited.then_some((&l, 0));
        w.run(|e| c.check(macs, b"message", from, limit, e))
    };
    let macs = w.run(|e| m.macs(b"message", e));
    assert_eq!(macs.mac2, [0; 16]);
    assert_eq!(check(&macs, &from, false), Err(Errno::EINVAL));
    c.set_public(Some(&public));
    assert_eq!(check(&macs, &from, false), Ok(()));
    let wrong = Macs {
        mac1: [1; 16],
        ..macs
    };
    assert_eq!(check(&wrong, &from, true), Err(Errno::EINVAL));
    // Under load a cookie is wanted, and given.
    assert_eq!(check(&macs, &from, true), Err(Errno::EAGAIN));
    let (nonce, sealed) = w.run(|e| c.give(&macs.mac1, &from, e)).unwrap();
    let mut bad = sealed;
    bad[1] ^= 1;
    assert_eq!(w.run(|e| m.consume(&nonce, &bad, e)), Err(Errno::EINVAL));
    w.run(|e| m.consume(&nonce, &sealed, e)).unwrap();
    // It is taken once for each message sent.
    assert_eq!(
        w.run(|e| m.consume(&nonce, &sealed, e)),
        Err(Errno::ETIMEDOUT)
    );
    let macs = w.run(|e| m.macs(b"message", e));
    assert_eq!(check(&macs, &from, true), Ok(()));
    assert_eq!(check(&macs, &other, true), Err(Errno::EAGAIN));
    // The sender does not use it to its end, and the receiver has others then.
    w.pass(116 * SECOND);
    assert_eq!(check(&macs, &from, true), Ok(()));
    assert_eq!(w.run(|e| m.macs(b"message", e)).mac2, [0; 16]);
    w.pass(5 * SECOND);
    assert_eq!(check(&macs, &from, true), Err(Errno::EAGAIN));
}

#[test]
fn an_address_is_heard_twenty_times_a_second() {
    let (w, l) = (World::new(), Limiter::new());
    let v6 = |b: u8, c: u8| {
        let mut a = [0; 16];
        (a[7], a[15]) = (b, c);
        Source::V6(a, [0, c])
    };
    let ask = |vnet, s: &Source| w.run(|e| l.is_allowed(vnet, s, e));
    let took: Vec<bool> = (0..7).map(|_| ask(0, &v6(1, 1))).collect();
    assert_eq!(took, [true, true, true, true, true, false, false]);
    // The same network, another network, and another VNET.
    assert!(!ask(0, &v6(1, 2)));
    assert!(ask(0, &v6(2, 1)));
    assert!(ask(1, &v6(1, 1)));
    w.pass(50 * MS);
    assert!(ask(0, &v6(1, 1)) && !ask(0, &v6(1, 1)));
    let in_a_second = (0..1000).filter(|_| {
        w.pass(MS);
        ask(0, &v6(1, 1))
    });
    assert_eq!(in_a_second.count(), 20);
    w.pass(SECOND + 1);
    assert!(!w.run(|e| l.sweep(e)));
}
