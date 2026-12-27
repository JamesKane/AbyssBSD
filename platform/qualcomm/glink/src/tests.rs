// SPDX-License-Identifier: BSD-2-Clause
//! The link against a simulated processor at the other end of the same two rings, which
//! announces what the Radxa Dragon Q8B's audio DSP does.

use std::string::{String, ToString};
use std::sync::{Arc, Mutex};
use std::vec;
use std::vec::Vec;

use regs::Mmio32;

use crate::link::{Event, Link, Local, Refused};
use crate::pipe::{Broken, Pipes};
use crate::ports::{Client, Ports};

/// Shared words. The other side finds the indexes in the other order.
#[derive(Clone, Debug)]
struct Ram(Arc<Mutex<Vec<u32>>>, usize);

impl Ram {
    fn new(bytes: usize) -> Self {
        Self(Arc::new(Mutex::new(vec![0; bytes / 4])), 0)
    }
}

impl Mmio32 for Ram {
    fn read32(&self, offset: usize) -> u32 {
        assert_eq!(offset % 4, 0);
        self.0.lock().unwrap()[(offset ^ self.1) / 4]
    }
    fn write32(&self, offset: usize, v: u32) {
        assert_eq!(offset % 4, 0);
        self.0.lock().unwrap()[(offset ^ self.1) / 4] = v;
    }
}

const RING: usize = 1024;

struct Bench {
    link: Link,
    pipes: Pipes<Ram>,
    indexes: Ram,
    peer: Pipes<Ram>,
}

/// Both ends of a pair of rings, taken up at `at`.
fn bench_at(at: u32) -> Bench {
    let (indexes, a, b) = (Ram::new(0x20), Ram::new(RING), Ram::new(RING));
    for i in [0, 4, 8, 0xc] {
        indexes.write32(i, at);
    }
    let theirs = Ram(Arc::clone(&indexes.0), 8);
    Bench {
        link: Link::new(),
        pipes: Pipes::new(indexes.clone(), (a.clone(), RING), (b.clone(), RING)).unwrap(),
        peer: Pipes::new(theirs, (b, RING), (a, RING)).unwrap(),
        indexes,
    }
}

fn head(command: u16, param: u16) -> u32 {
    u32::from(param) << 16 | u32::from(command)
}

fn text(s: &str) -> Vec<u32> {
    let mut b = Vec::from(s.as_bytes());
    b.resize((s.len() + 1).next_multiple_of(8), 0);
    b.chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

impl Bench {
    /// The other side writes a message.
    fn say(&mut self, words: &[u32]) {
        assert!(self.peer.push(words).unwrap(), "the ring has room");
    }

    fn announce(&mut self, id: u16, name: &str) {
        let len = u32::try_from(name.len() + 1).unwrap();
        let mut m = vec![head(2, id), len];
        m.extend(text(name));
        self.say(&m);
    }

    /// This side takes what waits, and answers.
    fn turn(&mut self) -> Result<Vec<Event>, Broken> {
        let mut events = Vec::new();
        assert!(!self.link.receive(&mut self.pipes, &mut events)?);
        self.link.flush(&mut self.pipes)?;
        Ok(events)
    }

    /// All the words this side sent.
    fn heard(&mut self) -> Vec<u32> {
        let n = self.peer.waiting().unwrap();
        let words = (0..n / 4).map(|w| self.peer.peek(w)).collect();
        self.peer.consume(n);
        words
    }

    /// The versions, and channel `name`, number 9 over there, open on both sides with two
    /// buffers of 64 bytes here.
    fn opened(&mut self, name: &str) -> Local {
        self.say(&[head(0, 1), 7]);
        self.announce(9, name);
        self.turn().unwrap();
        let c = self.link.open(name, 2, 64).unwrap();
        self.say(&[head(4, 1), 0]);
        assert_eq!(self.turn().unwrap(), [Event::Ready(c)]);
        self.heard();
        c
    }
}

const NAMES: [&str; 8] = [
    "glink_ssr",
    "IPCRTR",
    "adsp_apps",
    "fastrpcglink-apps-dsp",
    "LOOPBACK_CTL_LPASS",
    "PMIC_RTR_ADSP_APPS",
    "PMIC_LOGS_ADSP_APPS",
    "RADXA_SVC_ADSP_APPS",
];

/// Joining: each version is answered with what both can do, each channel is acknowledged, and
/// nothing is opened.
#[test]
fn the_dsps_channels_are_listed_and_none_opened() {
    let mut b = bench_at(0);
    assert!(b.link.flush(&mut b.pipes).unwrap(), "the doorbell rings");
    assert_eq!(b.heard(), [head(0, 1), 1]);
    assert!(!b.link.up());
    b.say(&[head(0, 1), 7]);
    b.say(&[head(1, 1), 1]);
    for (n, name) in NAMES.iter().enumerate() {
        b.announce(u16::try_from(n + 1).unwrap(), name);
    }
    let events = b.turn().unwrap();
    assert_eq!(events, NAMES.map(|n| Event::Announced(n.to_string())));
    assert!(b.link.up());
    assert_eq!(b.link.channels().collect::<Vec<_>>(), NAMES);
    let mut want = vec![head(1, 1), 1];
    want.extend((1..=8).flat_map(|n| [head(4, n), 0]));
    assert_eq!(b.heard(), want);
    assert!(!b.link.flush(&mut b.pipes).unwrap(), "nothing more to say");
    assert_eq!(b.link.strays(), 0);
}

#[test]
fn a_channel_is_opened_only_once_announced() {
    let mut b = bench_at(0);
    assert_eq!(b.link.open("adsp_apps", 2, 512), Err(Refused::NoChannel));
    b.say(&[head(0, 1), 7]);
    b.announce(9, "adsp_apps");
    b.turn().unwrap();
    b.heard();
    let c = b.link.open("adsp_apps", 2, 512).unwrap();
    assert_eq!(b.link.open("adsp_apps", 2, 512), Err(Refused::Open));
    assert_eq!(b.link.send(c, b"early"), Err(Refused::NoChannel));
    b.turn().unwrap();
    let mut want = vec![head(2, 1), 10];
    want.extend(text("adsp_apps"));
    assert_eq!(b.heard(), want);
    b.say(&[head(4, 1), 0]);
    assert_eq!(b.turn().unwrap(), [Event::Ready(c)]);
    assert_eq!(b.heard(), [head(5, 1), 1, 512, 1, head(5, 1), 1, 512, 2]);
}

#[test]
fn messages_go_both_ways_through_the_buffers() {
    let mut b = bench_at(0);
    let c = b.opened("adsp_apps");
    // No buffer over there yet: one is asked for, once, and the messages wait in order.
    b.link.send(c, b"hello").unwrap();
    b.link.send(c, b"x").unwrap();
    b.turn().unwrap();
    assert_eq!(b.heard(), [head(7, 1), 5]);
    b.say(&[head(8, 9), 1]);
    b.turn().unwrap();
    assert_eq!(b.heard(), []);
    b.say(&[head(5, 9), 2, 512, 40, 16, 41]);
    b.turn().unwrap();
    // The smaller of the two first.
    let hello = [u32::from_le_bytes(*b"hell"), u32::from(b'o')];
    let x = [u32::from(b'x'), 0];
    assert_eq!(
        b.heard(),
        [
            &[head(9, 1), 41, 5, 0][..],
            &hello,
            &[head(9, 1), 40, 1, 0],
            &x
        ]
        .concat()
    );
    // Both are taken until given back. One that is refused is asked for again later.
    b.link.send(c, b"x").unwrap();
    b.turn().unwrap();
    assert_eq!(b.heard(), [head(7, 1), 1]);
    b.say(&[head(8, 9), 0]);
    b.say(&[head(6, 9), 40]);
    b.turn().unwrap();
    assert_eq!(b.heard(), [head(7, 1), 1], "40 is gone");
    b.say(&[head(14, 9), 41]);
    b.turn().unwrap();
    assert_eq!(b.heard(), [&[head(9, 1), 41, 1, 0][..], &x].concat());

    // A message in two pieces, with another in the other buffer between them.
    b.turn().unwrap();
    b.heard();
    b.say(&[head(9, 9), 1, 5, 2, hello[0], hello[1]]);
    b.say(&[head(9, 9), 2, 0, 0]);
    b.say(&[head(12, 9), 1, 2, 0, 0xffff_2121, 0]);
    assert_eq!(
        b.turn().unwrap(),
        [
            Event::Message(c, Vec::new()),
            Event::Message(c, b"hello!!".to_vec())
        ]
    );
    assert_eq!(b.heard(), [head(14, 1), 2, head(14, 1), 1]);
    // A longer buffer on request, but not of any size.
    b.say(&[head(7, 9), 4096]);
    b.say(&[head(7, 9), 1 << 20]);
    b.turn().unwrap();
    assert_eq!(
        b.heard(),
        [head(5, 1), 1, 4096, 3, head(8, 1), 1, head(8, 1), 0]
    );
}

#[test]
fn a_channel_taken_back_may_be_offered_again() {
    let mut b = bench_at(0);
    let c = b.opened("adsp_apps");
    b.say(&[head(3, 9), 0]);
    assert_eq!(b.turn().unwrap(), [Event::Closed("adsp_apps".into())]);
    assert_eq!(b.heard(), [head(11, 9), 0]);
    assert_eq!(b.link.send(c, b"x"), Err(Refused::NoChannel));
    b.announce(10, "adsp_apps");
    b.turn().unwrap();
    assert_ne!(b.link.open("adsp_apps", 1, 64).unwrap(), c);
}

/// Every place in the ring a message can wrap at.
#[test]
fn messages_wrap() {
    for at in (0..u32::try_from(RING).unwrap()).step_by(8) {
        let mut b = bench_at(at);
        let c = b.opened("IPCRTR");
        let data: Vec<u8> = (0..61).collect();
        let mut m = vec![head(9, 9), 1, 61, 0];
        m.extend(data.chunks(4).map(|c| {
            let mut w = [0; 4];
            w[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(w)
        }));
        b.say(&m);
        assert_eq!(b.turn().unwrap(), [Event::Message(c, data.clone())]);
        b.heard();
        b.say(&[head(5, 9), 1, 64, 5]);
        b.turn().unwrap();
        b.link.send(c, &data).unwrap();
        b.turn().unwrap();
        m[0] = head(9, 1);
        m[1] = 5;
        assert_eq!(b.heard(), m);
    }
}

#[test]
fn a_full_ring_waits_and_loses_nothing() {
    let mut b = bench_at(512);
    let c = b.opened("adsp_apps");
    b.say(&[head(5, 9), 4, 400, 1, 400, 2, 400, 3, 400, 4]);
    b.turn().unwrap();
    for n in 0..4 {
        b.link.send(c, &[n; 400]).unwrap();
    }
    assert!(b.link.flush(&mut b.pipes).unwrap());
    assert!(b.link.blocked());
    assert!(!b.link.flush(&mut b.pipes).unwrap(), "no room, no ring");
    let first = b.heard();
    assert_eq!(first.len(), 2 * 104);
    assert!(b.link.flush(&mut b.pipes).unwrap());
    assert!(!b.link.blocked());
    let rest = b.heard();
    assert_eq!((rest.len(), rest[1], rest[4]), (2 * 104, 3, 0x0202_0202));
}

/// A message whose end is not there yet is left alone until it is.
#[test]
fn half_a_message_waits() {
    let mut b = bench_at(0);
    let c = b.opened("adsp_apps");
    b.say(&[head(9, 9), 1]);
    assert_eq!(b.turn().unwrap(), []);
    b.say(&[12, 0]);
    assert_eq!(b.turn().unwrap(), []);
    b.say(&[1, 2]);
    assert_eq!(b.turn().unwrap(), []);
    b.say(&[3, 0]);
    let want = [1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0].to_vec();
    assert_eq!(b.turn().unwrap(), [Event::Message(c, want)]);
}

/// Messages about things that are not there are dropped; ones that make no sense end the link.
#[test]
fn nonsense_is_survived() {
    let mut b = bench_at(0);
    b.opened("adsp_apps");
    for m in [
        [head(3, 77), 0].as_slice(),
        &[head(4, 77), 0],
        &[head(5, 77), 1, 64, 1],
        &[head(6, 77), 1],
        &[head(14, 9), 99],
        &[head(7, 77), 64],
        &[head(9, 77), 1, 0, 0],
        &[head(9, 9), 99, 0, 0],
        // Announced twice.
        &[head(2, 9), 2, 0x41, 0],
    ] {
        b.say(m);
    }
    assert_eq!(b.turn().unwrap(), []);
    assert_eq!(b.link.strays(), 9);
    for m in [
        [head(10, 0), 0].as_slice(),
        &[head(0, 2), 0],
        &[head(2, 1), 0],
        &[head(2, 1), u32::MAX],
        &[head(5, 9), u32::MAX],
        &[head(9, 9), 1, u32::MAX, 0],
        &[head(9, 9), 1, 1001, 0],
        &[head(9, 9), 1, 8, u32::MAX, 0, 0],
        &[
            head(9, 9),
            1,
            72,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    ] {
        let mut b = bench_at(0);
        b.opened("adsp_apps");
        b.say(m);
        assert!(b.turn().is_err(), "{m:x?}");
    }
    for bad in [4, 1024, u32::MAX] {
        for at in [0, 0xc] {
            let mut b = bench_at(0);
            b.indexes.write32(at, bad);
            assert!(b.turn().is_err(), "index {at:#x} = {bad:#x}");
        }
    }
}

/// A side that takes nothing makes the sender stop, and does not end the link.
#[test]
fn only_so_much_is_held() {
    let mut b = bench_at(0);
    let c = b.opened("adsp_apps");
    let sent = (0..10_000).take_while(|_| b.link.send(c, &[0; 512]).is_ok());
    assert!((16..256).contains(&sent.count()));
    assert_eq!(b.link.send(c, &[0; 512]), Err(Refused::Busy));
    assert_eq!(b.link.send(c, &[0; 8193]), Err(Refused::TooLong));
    let offers: Vec<u32> = (0..256).flat_map(|n| [512, n]).collect();
    for some in offers.chunks(64) {
        let mut m = vec![head(5, 9), 32];
        m.extend(some);
        b.say(&m);
        b.turn().unwrap();
        b.heard();
    }
    while b.link.blocked() {
        b.turn().unwrap();
        b.heard();
    }
    b.link.send(c, &[0; 512]).unwrap();
}

/// The other side can make this one keep only so much.
#[test]
fn a_flood_ends_the_link() {
    let mut b = bench_at(0);
    let mut end = Ok(Vec::new());
    for n in 1..100u16 {
        b.announce(n, &String::from_iter(["channel", &n.to_string()]));
        end = b.turn();
        b.heard();
        if end.is_err() {
            break;
        }
    }
    assert!(end.is_err());
}

#[derive(Default)]
struct Told(Mutex<Vec<String>>);

impl Client for Told {
    fn ready(&self) {
        self.0.lock().unwrap().push("ready".into());
    }
    fn message(&self, data: &[u8]) {
        let text = String::from_utf8(data.to_vec()).unwrap();
        self.0.lock().unwrap().push(text);
    }
    fn closed(&self) {
        self.0.lock().unwrap().push("closed".into());
    }
}

/// A driver may ask before or after the channel is offered, and hears of its own channel only.
#[test]
fn drivers_get_the_channels_they_want() {
    let mut b = bench_at(0);
    let mut ports = Ports::default();
    let (one, two) = (Arc::new(Told::default()), Arc::new(Told::default()));
    let turn = |b: &mut Bench, ports: &mut Ports| {
        let calls: Vec<_> = b
            .turn()
            .unwrap()
            .into_iter()
            .filter_map(|e| ports.event(e))
            .collect();
        ports.open(&mut b.link);
        b.turn().unwrap();
        for c in calls {
            c.make();
        }
        b.heard()
    };
    let first = ports.want("IPCRTR", (1, 64), one.clone()).unwrap();
    assert_eq!(
        ports.want("IPCRTR", (1, 64), two.clone()),
        Err(Refused::Open)
    );
    b.say(&[head(0, 1), 7]);
    turn(&mut b, &mut ports);
    assert_eq!(ports.local(first), None, "not offered yet");
    b.announce(9, "IPCRTR");
    b.announce(10, "adsp_apps");
    let sent = turn(&mut b, &mut ports);
    let mut open = vec![head(2, 1), 7];
    open.extend(text("IPCRTR"));
    assert!(sent.ends_with(&open), "the one that is wanted: {sent:x?}");
    let second = ports.want("adsp_apps", (1, 64), two.clone()).unwrap();
    turn(&mut b, &mut ports);
    b.say(&[head(4, 1), 0]);
    b.say(&[head(4, 2), 0]);
    turn(&mut b, &mut ports);
    b.say(&[head(9, 10), 1, 2, 0, u32::from_le_bytes(*b"hi\0\0"), 0]);
    b.say(&[head(3, 9), 0]);
    b.announce(11, "IPCRTR");
    let sent = turn(&mut b, &mut ports);
    assert_eq!(*one.0.lock().unwrap(), ["ready", "closed"]);
    assert_eq!(*two.0.lock().unwrap(), ["ready", "hi"]);
    open[0] = head(2, 3);
    assert!(sent.ends_with(&open), "opened again: {sent:x?}");

    ports.release(second);
    b.say(&[head(9, 10), 1, 2, 0, 0, 0]);
    turn(&mut b, &mut ports);
    assert_eq!(two.0.lock().unwrap().len(), 2);
    assert_eq!(Arc::strong_count(&two), 1);
}
