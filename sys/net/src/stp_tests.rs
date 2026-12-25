// SPDX-License-Identifier: BSD-2-Clause
//! The spanning tree: bridges wired together, which must come to carry frames
//! everywhere and round in circles nowhere; and what one makes of messages
//! that are not in order.

use alloc::vec::Vec;

use abi::bridge::bstp;

use crate::stp::{LinkKind, Role, Seen, Speed, State, Stp};

const FAST: Speed = Speed {
    down: false,
    baudrate: 10_000_000_000,
};
const UP: Seen = Seen {
    media: Some((true, true)),
    speed: FAST,
};
const UNPLUGGED: Seen = Seen {
    media: Some((false, true)),
    speed: FAST,
};

/// A wire between two bridges' ports.
#[derive(Clone, Copy)]
struct Wire {
    ends: [(usize, u16); 2],
    cut: bool,
}

/// Bridges and what is between them. A port's number is its interface's
/// index, and each bridge has addresses by its place.
struct Lan {
    bridges: Vec<Stp>,
    wires: Vec<Wire>,
}

const fn mac(bridge: usize) -> Option<[u8; 6]> {
    Some([2, 0, 0, 0, 0, bridge.to_be_bytes()[7] + 1])
}

impl Lan {
    /// `n` bridges with `wires`, each of which gets ports of its own.
    fn new(n: usize, wires: &[(usize, usize)], protocol: u8) -> Self {
        let mut l = Self {
            bridges: (0..n).map(|_| Stp::new(0)).collect(),
            wires: Vec::new(),
        };
        for (i, b) in l.bridges.iter_mut().enumerate() {
            b.start(mac(i));
            b.set_protocol(protocol, mac(i));
        }
        let mut id = 0;
        for &(a, b) in wires {
            let mut end = |i: usize| {
                id += 1;
                l.bridges[i].create(id, false, FAST);
                l.bridges[i].enable(id, mac(i));
                (i, id)
            };
            let ends = [end(a), end(b)];
            l.wires.push(Wire { ends, cut: false });
        }
        l.settle();
        l
    }

    /// Looks at the links that are to be looked at, and carries messages until
    /// there are none.
    fn settle(&mut self) {
        for _ in 0..1000 {
            let mut quiet = true;
            for i in 0..self.bridges.len() {
                for id in self.bridges[i].looks() {
                    let cut = self
                        .wires
                        .iter()
                        .any(|w| w.cut && w.ends.contains(&(i, id)));
                    self.bridges[i].saw(id, if cut { UNPLUGGED } else { UP });
                }
                self.bridges[i].take_flushes();
                self.bridges[i].take_told();
                for (id, pdu) in self.bridges[i].take_frames() {
                    quiet = false;
                    let wire = self.wires.iter().find(|w| w.ends.contains(&(i, id)));
                    let Some(w) = wire.filter(|w| !w.cut) else {
                        continue;
                    };
                    let (to, port) = w.ends[usize::from(w.ends[0] == (i, id))];
                    let len = u16::try_from(pdu.len()).unwrap();
                    self.bridges[to].input(port, len, &pdu);
                    self.bridges[to].take_flushes();
                }
            }
            if quiet {
                return;
            }
        }
        panic!("they never come to an end");
    }

    fn run(&mut self, seconds: usize) {
        for _ in 0..seconds {
            for b in &mut self.bridges {
                b.tick();
            }
            self.settle();
        }
    }

    fn cut(&mut self, wire: usize, cut: bool) {
        self.wires[wire].cut = cut;
        for (i, id) in self.wires[wire].ends {
            self.bridges[i].link_changed(id);
        }
        self.settle();
    }

    fn carries(&self, w: &Wire) -> bool {
        let open =
            |(i, id): (usize, u16)| self.bridges[i].port(id).unwrap().state == State::Forwarding;
        !w.cut && w.ends.into_iter().all(open)
    }

    /// Whether the wires that carry frames make a tree of all bridges.
    fn is_tree(&self) -> bool {
        let used: Vec<&Wire> = self.wires.iter().filter(|w| self.carries(w)).collect();
        let mut seen = alloc::vec![0usize];
        while let Some(new) = used.iter().find_map(|w| {
            let [a, b] = w.ends.map(|(i, _)| i);
            match (seen.contains(&a), seen.contains(&b)) {
                (true, false) => Some(b),
                (false, true) => Some(a),
                _ => None,
            }
        }) {
            seen.push(new);
        }
        seen.len() == self.bridges.len() && used.len() == self.bridges.len() - 1
    }

    /// Whether frames go round nowhere, all bridges reached or not.
    fn has_no_loop(&self) -> bool {
        let mut group: Vec<usize> = (0..self.bridges.len()).collect();
        for w in self.wires.iter().filter(|w| self.carries(w)) {
            let [a, b] = w.ends.map(|(i, _)| group[i]);
            if a == b {
                return false;
            }
            for g in &mut group {
                if *g == a {
                    *g = b;
                }
            }
        }
        true
    }

    fn roles(&self, i: usize) -> Vec<Role> {
        let of = |w: &Wire| w.ends.into_iter().filter(|e| e.0 == i);
        let ports = self.wires.iter().flat_map(of);
        ports
            .map(|(_, id)| self.bridges[i].port(id).unwrap().role)
            .collect()
    }
}

#[test]
fn of_two_wires_one_is_used() {
    let mut l = Lan::new(2, &[(0, 1), (0, 1)], bstp::PROTO_RSTP);
    l.run(5);
    assert!(l.is_tree());
    // The bridge of the least address is the root; the other goes to it by
    // the port of the least number there.
    assert_eq!(l.roles(0), [Role::Designated, Role::Designated]);
    assert_eq!(l.roles(1), [Role::Root, Role::Alternate]);
    assert_eq!(l.bridges[0].root_port, None);
    assert_eq!(l.bridges[1].root_port, Some(2));
    assert_eq!(l.bridges[1].root.cost, 2000);
    assert_eq!(l.bridges[0].bridge.bridge, 0x8000_0200_0000_0001);
    assert_eq!(l.bridges[1].root.root, l.bridges[0].bridge.bridge);
}

#[test]
fn a_mesh_becomes_a_tree_and_no_loop_on_the_way() {
    let all = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3), (3, 0)];
    for protocol in [bstp::PROTO_RSTP, bstp::PROTO_STP] {
        let mut l = Lan::new(4, &all, protocol);
        for _ in 0..60 {
            l.run(1);
            assert!(l.has_no_loop());
        }
        assert!(l.is_tree());
    }
}

#[test]
fn another_way_is_taken_when_one_is_cut() {
    let mut l = Lan::new(3, &[(0, 1), (1, 2), (2, 0)], bstp::PROTO_RSTP);
    l.run(10);
    assert!(l.is_tree());
    assert!(!l.carries(&l.wires[1]));
    l.cut(2, true);
    for _ in 0..20 {
        l.run(1);
        assert!(l.has_no_loop());
    }
    assert!(l.is_tree());
    l.cut(2, false);
    for _ in 0..40 {
        l.run(1);
        assert!(l.has_no_loop());
    }
    assert!(l.is_tree());
    assert!(!l.carries(&l.wires[1]));
}

#[test]
fn a_bridge_that_falls_silent_is_given_up() {
    let mut l = Lan::new(2, &[(0, 1)], bstp::PROTO_RSTP);
    l.run(5);
    assert_eq!(l.roles(1), [Role::Root]);
    l.bridges[0].stop();
    // Three times the hello time after the last, which was within two seconds.
    l.run(3);
    assert_eq!(l.roles(1), [Role::Root]);
    l.run(4);
    assert_eq!(l.roles(1), [Role::Designated]);
    assert_eq!(l.bridges[1].root, l.bridges[1].bridge);
}

#[test]
fn a_priority_makes_the_root() {
    let mut l = Lan::new(3, &[(0, 1), (1, 2), (2, 0)], bstp::PROTO_RSTP);
    l.run(10);
    l.bridges[2].set_priority(4096, mac(2));
    l.settle();
    l.run(40);
    assert_eq!(l.roles(2), [Role::Designated, Role::Designated]);
    assert!(
        l.bridges
            .iter()
            .all(|b| b.root.root == l.bridges[2].bridge.bridge)
    );
    assert!(l.is_tree());
}

#[test]
fn a_wire_from_a_bridge_to_itself_is_not_used() {
    let mut l = Lan::new(1, &[(0, 0)], bstp::PROTO_RSTP);
    for _ in 0..60 {
        l.run(1);
        assert!(l.has_no_loop());
    }
    assert_eq!(l.roles(0), [Role::Designated, Role::Backup]);
}

#[test]
fn a_port_with_no_bridge_behind_it_is_an_edge() {
    let mut b = Stp::new(0);
    b.start(mac(0));
    b.create(7, false, FAST);
    b.enable(7, mac(0));
    assert_eq!(b.port(7).unwrap().state, State::Discarding);
    assert_eq!(b.looks(), [7]);
    b.saw(7, UP);
    let mut at = Vec::new();
    for _ in 0..6 {
        b.tick();
        b.take_flushes();
        let p = b.port(7).unwrap();
        at.push((p.operedge, p.state));
    }
    assert_eq!(at.last(), Some(&(true, State::Forwarding)));
    assert_eq!(b.port(7).unwrap().forwarded, 1);
    // With its link gone it is of no use.
    b.link_changed(7);
    b.saw(7, UNPLUGGED);
    let p = b.port(7).unwrap();
    assert_eq!((p.role, p.state), (Role::Disabled, State::Discarding));
}

#[test]
fn a_bridge_of_the_old_protocol_is_spoken_to_in_it() {
    let mut l = Lan::new(2, &[(0, 1), (0, 1)], bstp::PROTO_RSTP);
    l.bridges[1].set_protocol(bstp::PROTO_STP, mac(1));
    l.settle();
    for _ in 0..80 {
        l.run(1);
        assert!(l.has_no_loop());
    }
    assert!(l.is_tree());
    assert_eq!(l.bridges[0].port(1).unwrap().protocol, bstp::PROTO_STP);
    // The bridge's own stays.
    assert_eq!(l.bridges[0].protocol, bstp::PROTO_RSTP);
}

/// A rapid message from a better bridge: maximum age, hello time and delay in
/// seconds.
fn better(max_age: u8, hello: u8, delay: u8) -> Vec<u8> {
    let mut b = alloc::vec![0x42, 0x42, 3, 0, 0, 2, 2, 0x0c];
    for _ in 0..2 {
        b.extend_from_slice(&[0x10, 0, 2, 0, 0, 0, 0, 0x55]);
        if b.len() == 16 {
            b.extend_from_slice(&[0; 4]);
        }
    }
    b.extend_from_slice(&[0x80, 1, 0, 0, max_age, 0, hello, 0, delay, 0, 0]);
    b
}

fn listening() -> Stp {
    let mut b = Stp::new(0);
    b.start(mac(0));
    b.create(7, false, FAST);
    b.enable(7, mac(0));
    b.saw(7, UP);
    b
}

#[test]
fn messages_out_of_order_change_nothing() {
    let whole = better(20, 2, 15);
    assert_eq!(whole.len(), 39);
    let is_heard = |len: usize, pdu: &[u8]| {
        let mut b = listening();
        b.input(7, u16::try_from(len).unwrap(), pdu);
        b.root != b.bridge
    };
    assert!(is_heard(39, &whole));
    // With the padding of a short frame.
    let mut padded = whole.clone();
    padded.resize(46, 0);
    assert!(is_heard(39, &padded));
    for len in 0..39 {
        assert!(!is_heard(len, &whole));
        assert!(!is_heard(39, &whole[..len]));
    }
    for at in [0, 1, 2, 3, 4, 6] {
        let mut b = whole.clone();
        b[at] ^= 0x11;
        assert!(!is_heard(39, &b));
    }
    for (age, hello, delay) in [
        (5, 2, 15),
        (41, 2, 15),
        (20, 0, 15),
        (20, 3, 15),
        (20, 2, 3),
        (20, 2, 31),
    ] {
        assert!(!is_heard(39, &better(age, hello, delay)));
    }
    // As old as it may get.
    let mut old = whole.clone();
    old[30] = 20;
    assert!(!is_heard(39, &old));
    // A port that is not in the tree hears nothing.
    let mut b = listening();
    b.disable(7, None);
    b.input(7, 39, &whole);
    assert_eq!(b.root, b.bridge);
}

#[test]
fn anything_may_arrive() {
    let mut b = listening();
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    for round in 0..20_000 {
        let mut pdu = better(20, 2, 15);
        for _ in 0..4 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let at = 5 + usize::try_from(x % 34).unwrap();
            pdu[at] = x.to_be_bytes()[0];
        }
        b.input(7, 39, &pdu);
        if round % 7 == 0 {
            b.tick();
        }
        b.take_flushes();
        b.take_frames();
    }
}

#[test]
fn a_port_out_of_the_tree_keeps_what_it_was() {
    let mut l = Lan::new(2, &[(0, 1)], bstp::PROTO_RSTP);
    l.run(5);
    let b = &mut l.bridges[1];
    b.disable(2, None);
    let p = b.port(2).unwrap();
    assert_eq!((p.role, p.state), (Role::Root, State::Forwarding));
    assert_eq!(b.root_port, Some(2));
    assert_eq!(b.root.root, 0x8000 << 48);
    b.set_protocol(bstp::PROTO_STP, None);
    assert_eq!(b.port(2).unwrap().protocol, bstp::PROTO_RSTP);
    b.destroy(2);
    assert_eq!(b.root_port, None);
}

#[test]
fn a_port_is_what_it_is_set_to_be() {
    let mut b = listening();
    let p = b.port(7).unwrap();
    assert!(p.point_to_point);
    assert_eq!(p.cost, 2000);
    b.set_kind(
        7,
        LinkKind {
            edge: true,
            auto_edge: false,
            point_to_point: false,
            auto_point_to_point: false,
        },
    );
    let p = b.port(7).unwrap();
    assert!(p.operedge && !p.point_to_point);
    assert_ne!(p.flags & bstp::PORT_ADMEDGE, 0);
    b.set_cost(7, 100_000, FAST, mac(0));
    assert_eq!(b.port(7).unwrap().cost, 100_000);
    // Legacy messages have less room for it.
    b.set_protocol(bstp::PROTO_STP, mac(0));
    assert_eq!(b.port(7).unwrap().cost, 65535);
    let slow = Speed {
        down: false,
        baudrate: 10_000_000,
    };
    b.set_cost(7, 0, slow, mac(0));
    assert_eq!(b.port(7).unwrap().cost, 65535);
    let down = Speed { down: true, ..FAST };
    b.set_cost(7, 0, down, mac(0));
    let p = b.port(7).unwrap();
    assert_eq!(p.cost, bstp::DEFAULT_PATH_COST);
    assert_ne!(p.flags & bstp::PORT_PNDCOST, 0);
}
