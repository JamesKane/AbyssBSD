// SPDX-License-Identifier: BSD-2-Clause
//! LACP: two sides that talk to each other, and what they make of one that
//! does not, or no longer.

use alloc::vec::Vec;

use abi::lagg::flag;

use crate::lacp::{FRAME_LEN, Lacp, Line, NewPort, Seen};

const SECOND: u64 = 1_000_000_000;
const UP: Line = Line {
    is_usable: true,
    media: 10_000_000_000,
    baudrate: 10_000_000_000,
};
const DOWN: Line = Line {
    is_usable: false,
    ..UP
};
const ALL: u32 = flag::ACTIVE | flag::COLLECTING | flag::DISTRIBUTING;

/// Two systems whose ports of one number are wired together.
struct Pair {
    ends: [Lacp; 2],
    now: u64,
    /// Ports whose wire is cut.
    cut: Vec<u32>,
    sent: usize,
}

const MACS: [[u8; 6]; 2] = [[2, 0, 0, 0, 0, 1], [2, 0, 0, 0, 0, 2]];

fn port(id: u32) -> NewPort {
    NewPort {
        id,
        index: 10 + u16::try_from(id).unwrap(),
        unit: i32::try_from(id).unwrap(),
        lladdr: [2, 0, 0, 0, 1, u8::try_from(id).unwrap()],
    }
}

impl Pair {
    fn new(ports: u32, strict: bool) -> Self {
        let mut ends = [Lacp::new(strict), Lacp::new(strict)];
        for (e, mac) in ends.iter_mut().zip(MACS) {
            for id in 0..ports {
                e.add(port(id), mac);
                e.line(id, UP, 5, SECOND);
            }
        }
        Self {
            ends,
            now: SECOND,
            cut: Vec::new(),
            sent: 0,
        }
    }

    /// Carries what they say until they say no more.
    fn carry(&mut self) {
        for _ in 0..100 {
            let mut quiet = true;
            for from in 0..2 {
                for f in self.ends[from].take().send {
                    quiet = false;
                    self.sent += 1;
                    if !self.cut.contains(&f.port) {
                        assert!(self.ends[1 - from].input(f.port, &f.data, self.now));
                    }
                }
            }
            if quiet {
                return;
            }
        }
        panic!("they never stop");
    }

    fn seconds(&mut self, n: u32) {
        for _ in 0..n {
            self.now += SECOND;
            for i in 0..2 {
                self.ends[i].tick(self.now);
            }
            self.carry();
        }
    }

    fn flags(&self, end: usize) -> Vec<u32> {
        let ports = (0..).map_while(|id| self.ends[end].about_port(id));
        ports.map(|p| p.0).collect()
    }
}

#[test]
fn two_sides_come_to_agree() {
    for strict in [true, false] {
        let mut p = Pair::new(3, strict);
        assert_eq!(p.ends[0].seen(), Seen::default());
        p.seconds(12);
        for e in 0..2 {
            assert_eq!(p.flags(e), [ALL; 3]);
            let seen = p.ends[e].seen();
            assert_eq!(seen.sends, [0, 1, 2]);
            assert_eq!(seen.receives.len(), 3);
            // The markers are back.
            assert_eq!(seen.quiet_until, 0);
            assert_eq!(p.ends[e].link(), (3, 30_000_000_000));
            let about = p.ends[e].about();
            assert_eq!((about.actor_mac, about.partner_mac), (MACS[e], MACS[1 - e]));
            assert_eq!((about.actor_key, about.actor_prio), (6 | 5 << 5, 0x8000));
        }
        // Then they say little.
        let was = p.sent;
        p.seconds(60);
        assert!(p.sent - was <= 3 * 2 * 3, "{}", p.sent - was);
        assert_eq!(p.flags(0), [ALL; 3]);
    }
}

/// As in FreeBSD: a port first goes with a partner it does not know, joins
/// again once it is heard, and waits two ticks for others.
#[test]
fn both_agree_after_eight_ticks() {
    let mut p = Pair::new(3, true);
    let mut at = 0;
    while p.flags(0) != [ALL; 3] || p.flags(1) != [ALL; 3] {
        p.seconds(1);
        at += 1;
        assert!(at < 20);
    }
    assert_eq!(at, 8);
}

#[test]
fn a_link_that_goes_is_left_out() {
    let mut p = Pair::new(2, true);
    p.seconds(12);
    p.ends[0].line(0, DOWN, 5, p.now);
    assert!(p.ends[0].take().link);
    let seen = p.ends[0].seen();
    assert_eq!(
        (seen.sends, seen.receives),
        (alloc::vec![1], alloc::vec![1])
    );
    assert!(seen.quiet_until > p.now);
    assert_eq!(p.flags(0), [0, ALL]);
    // It is back.
    p.ends[0].line(0, UP, 5, p.now);
    p.seconds(100);
    assert_eq!(p.flags(0), [ALL; 2]);
    // One of another speed does not go with it.
    let slow = Line {
        media: 1_000_000_000,
        baudrate: 1_000_000_000,
        is_usable: true,
    };
    p.ends[0].line(0, slow, 5, p.now);
    p.ends[1].line(0, slow, 5, p.now);
    p.seconds(100);
    for e in 0..2 {
        assert_eq!(p.ends[e].seen().sends, [1]);
        assert_eq!(p.flags(e)[0] & flag::ACTIVE, 0);
    }
}

#[test]
fn a_partner_that_falls_silent_is_given_up() {
    let mut p = Pair::new(2, true);
    for e in &mut p.ends {
        e.set_fast(true);
    }
    p.seconds(10);
    assert_eq!(p.flags(0), [ALL; 2]);
    p.cut.push(1);
    p.seconds(2);
    assert_eq!(p.ends[0].seen().sends, [0, 1]);
    p.seconds(1);
    assert_eq!(p.ends[0].seen().sends, [0]);
    assert_eq!(p.ends[1].seen().sends, [0]);
    p.cut.clear();
    // It says little while nobody answers.
    p.seconds(45);
    assert_eq!(p.ends[0].seen().sends, [0, 1]);
}

#[test]
fn one_that_was_never_heard_is_not_used() {
    for strict in [true, false] {
        let mut p = Pair::new(1, strict);
        p.cut.push(0);
        p.seconds(20);
        assert_eq!(p.flags(0), [0]);
        assert_eq!(p.ends[0].link(), (0, 0));
        assert_eq!(p.ends[0].about().actor_prio, 0);
    }
}

#[test]
fn nothing_is_sent_until_the_markers_are_back() {
    let mut p = Pair::new(2, true);
    // Up to where the first aggregator is in use.
    while p.ends[0].seen().sends.is_empty() {
        p.now += SECOND;
        p.ends[0].tick(p.now);
        p.ends[1].tick(p.now);
        if p.ends[0].seen().sends.is_empty() {
            p.carry();
        }
    }
    assert_eq!(p.ends[0].seen().quiet_until, p.now + 3 * SECOND);
    p.carry();
    assert_eq!(p.ends[0].seen().quiet_until, 0);
}

#[test]
fn a_port_that_leaves_holds_up_no_other() {
    let mut p = Pair::new(2, true);
    // Both wait for others to join.
    p.seconds(1);
    let at = p.now;
    p.ends[0].remove(1, at);
    p.seconds(100);
    assert_eq!(p.ends[0].seen().sends, [0]);
    p.ends[0].clear(p.now);
    assert_eq!(p.ends[0].link(), (0, 0));
    assert_eq!(p.ends[0].seen().sends, []);
}

#[test]
fn what_is_not_the_protocols_is_left_alone() {
    let mut p = Pair::new(1, true);
    // The first is at the second tick.
    for _ in 0..2 {
        p.now += SECOND;
        p.ends[0].tick(p.now);
    }
    let good = p.ends[0].take().send.remove(0).data;
    let e = &mut p.ends[1];
    let mut try_one = |b: &[u8]| {
        let was = e.about_port(0);
        let r = e.input(0, b, SECOND);
        (r, e.about_port(0) != was || !e.take().send.is_empty())
    };
    // Every length, and every byte of the frame changed.
    for n in 0..FRAME_LEN {
        assert_eq!(try_one(&good[..n]), (true, false), "{n}");
    }
    for (at, bit) in [(0, 1), (17, 1), (37, 4), (57, 0x80), (73, 1)] {
        let mut b = good;
        b[at] ^= bit;
        assert_eq!(try_one(&b), (true, false), "{at}");
    }
    let mut other = good;
    other[14] = 10;
    assert_eq!(try_one(&other), (false, false));
    // Its own, back again.
    let mut own = good;
    own[20..26].copy_from_slice(&MACS[1]);
    assert_eq!(try_one(&own), (true, false));
    assert_eq!(try_one(&good), (true, true));
    for at in 14..FRAME_LEN {
        for v in 0..=255 {
            let mut b = good;
            b[at] = v;
            try_one(&b);
        }
    }
}
