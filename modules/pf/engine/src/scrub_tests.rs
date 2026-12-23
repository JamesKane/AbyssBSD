// SPDX-License-Identifier: BSD-2-Clause
//! Packets in pieces, and what `scrub` makes of whole ones.

use alloc::vec::Vec;

use mbuf::csum;
use net::pfil::{At, Dir, Filter, Point, Verdict};

use crate::filter_tests::{block, ip4, ip6, net4, packet, pass, port, udp};
use crate::fragments::{Fragments, Of, Piece};
use crate::packet::Reason;
use crate::rule::{Settings, action, flag, op};
use crate::rulesets::{AnchorLimits, Which};
use crate::scrub::{NO_DF, RANDOM_ID, SET_TOS};
use crate::tests::Process;

const A: [u8; 4] = [10, 0, 0, 1];
const B: [u8; 4] = [10, 0, 1, 2];

fn sum(b: &[u8]) -> u16 {
    let mut s = 0u32;
    for w in b.chunks(2) {
        s += u32::from(u16::from_be_bytes([w[0], *w.get(1).unwrap_or(&0)]));
    }
    while s > 0xffff {
        s = (s & 0xffff) + (s >> 16);
    }
    u16::try_from(s).unwrap()
}

/// Gives IPv4 packet `b` its header checksum.
fn summed(mut b: Vec<u8>) -> Vec<u8> {
    b[10..12].fill(0);
    let s = !sum(&b[..usize::from(b[0] & 0xf) * 4]);
    b[10..12].copy_from_slice(&s.to_be_bytes());
    b
}

fn four(proto: u8, options: &[u8], body: &[u8]) -> Vec<u8> {
    summed(ip4(A, B, proto, options, body))
}

/// The bytes `at..at + len` of the data of `whole`, as a fragment.
fn cut4(whole: &[u8], at: usize, len: usize) -> Vec<u8> {
    let hlen = usize::from(whole[0] & 0xf) * 4;
    let mut b = [&whole[..hlen], &whole[hlen + at..hlen + at + len]].concat();
    let more = hlen + at + len < whole.len();
    let n = u16::try_from(b.len()).unwrap();
    b[2..4].copy_from_slice(&n.to_be_bytes());
    let field = u16::try_from(at / 8).unwrap() | if more { 0x2000 } else { 0 };
    b[6..8].copy_from_slice(&field.to_be_bytes());
    summed(b)
}

/// The same of an IPv6 packet, whose first `head` bytes each has.
fn cut6(whole: &[u8], (head, last): (usize, usize), at: usize, len: usize) -> Vec<u8> {
    let more = head + at + len < whole.len();
    let field = u16::try_from(at).unwrap() | u16::from(more);
    let mut b = whole[..head].to_vec();
    let next = core::mem::replace(&mut b[last], 44);
    b.extend([next, 0]);
    b.extend(field.to_be_bytes());
    b.extend([0, 0, 0, 9]);
    b.extend(&whole[head + at..head + at + len]);
    let n = u16::try_from(b.len() - 40).unwrap();
    b[4..6].copy_from_slice(&n.to_be_bytes());
    b
}

impl Process {
    /// Loads `scrub` rules, beside those of the filter.
    fn scrubs(&self, rules: &[Settings]) {
        let ticket = self.transaction(81, &[(0, "", 0)]).unwrap()[0];
        let pf = self.stacks.of(&self.vnet);
        let limits = AnchorLimits {
            rules: 512,
            ethernet: 512,
        };
        for s in rules {
            s.check().unwrap();
            let which = Which {
                anchor: b"",
                action: s.action,
                ticket,
            };
            let mut r = pf.rulesets.lock();
            r.add(which, 0, b"", s.clone(), (0, 0), limits).unwrap();
        }
        self.transaction(82, &[(0, "", ticket)]).unwrap();
    }

    fn reassembles(&self, how: u32) {
        let pf = self.stacks.of(&self.vnet);
        pf.reassemble
            .store(how, core::sync::atomic::Ordering::Relaxed);
    }

    /// What `b` is past the filter on its way in, nothing if it is held or
    /// dropped.
    fn cleaned(&self, b: &[u8]) -> Option<(Vec<u8>, Option<mbuf::Pieces>)> {
        let v6 = b[0] >> 4 == 6;
        let at = At {
            point: if v6 { Point::Ip6 } else { Point::Ip },
            dir: Dir::In,
            ifindex: self.lo0(),
        };
        let pf = self.stacks.of(&self.vnet);
        let Verdict::Pass(m) = pf.check(&self.vnet, &net::view::enter(), at, packet(b)) else {
            return None;
        };
        let mut out = alloc::vec![0; m.len()];
        m.data.copy_out(0, &mut out);
        if !v6 {
            let hlen = usize::from(out[0] & 0xf) * 4;
            assert_eq!(sum(&out[..hlen]), 0xffff, "{out:x?}");
        }
        Some((out, m.hdr.pieces))
    }

    fn pieces(&self) -> usize {
        self.stacks.of(&self.vnet).fragments.len()
    }
}

fn scrub() -> Settings {
    Settings {
        action: action::SCRUB,
        ..block()
    }
}

/// So many bytes, each another.
fn data(n: usize) -> Vec<u8> {
    (0..n).map(|i| u8::try_from(i * 7 % 251).unwrap()).collect()
}

#[test]
fn what_comes_in_pieces_is_seen_whole() {
    let p = Process::new();
    // Only a rule about the port lets it by.
    let dns = Settings {
        proto: 17,
        dst: port(op::EQ, 53, 0),
        ..pass()
    };
    p.load(&[("", &[(block(), ""), (dns, "")])]);
    let body = [udp(9, 53), data(3000)].concat();
    let len = u16::try_from(body.len()).unwrap().to_be_bytes();
    let body = [&body[..4], &len, &body[6..]].concat();
    let whole = four(17, &[], &body);
    let cuts = [(0, 1000), (1000, 1000), (2000, 1008)];
    // Not put together, no piece says that it is for that port.
    assert!(p.cleaned(&cut4(&whole, 0, 1000)).is_none());
    assert_eq!((p.pieces(), p.reason(Reason::Fragment)), (0, 1));
    p.reassembles(1);
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        for (i, c) in order.into_iter().enumerate() {
            let (at, len) = cuts[c];
            let out = p.cleaned(&cut4(&whole, at, len));
            assert_eq!(out.map(|o| o.0), (i == 2).then(|| whole.clone()));
        }
        assert_eq!(p.pieces(), 0);
    }
    // IPv6's always are, and it is remembered how it was cut.
    p.reassembles(0);
    let hop = [17, 0, 1, 4, 0, 0, 0, 0];
    let behind = ip6(0, 64, &[&hop[..], &body].concat());
    let mut allow = dns_options();
    allow.family = 0;
    p.load(&[("", &[(block(), ""), (allow, "")])]);
    for (whole, head, last) in [(behind, 48, 40), (ip6(17, 64, &body), 40, 6)] {
        let n = whole.len() - head;
        assert!(
            p.cleaned(&cut6(&whole, (head, last), 1200, n - 1200))
                .is_none()
        );
        let (out, pieces) = p.cleaned(&cut6(&whole, (head, last), 0, 1200)).unwrap();
        assert_eq!(out, whole);
        let pieces = pieces.unwrap();
        assert_eq!(usize::from(pieces.most.get()), (n - 1200).max(1200));
        assert_eq!((usize::from(pieces.unfragmentable), pieces.id), (head, 9));
        // Errors about it show the pieces that are too long, as its sender
        // knows them; or the whole, if not even their data could go.
        let told = |mtu| {
            let mut m = packet(&whole);
            m.hdr.pieces = Some(mbuf::Pieces {
                most: 1000.try_into().unwrap(),
                ..pieces
            });
            let mut all = Vec::new();
            crate::fragments::told_of(m, mtu, |m| {
                let mut b = alloc::vec![0; m.len()];
                m.data.copy_out(0, &mut b);
                all.push(b);
            });
            all
        };
        let piece = |i| cut6(&whole, (head, last), i * 1000, 1000);
        let long = (n / 1000).min(3);
        let want: Vec<_> = (0..long).map(piece).collect();
        assert_eq!(told(1000), want);
        assert_eq!(told(999), core::slice::from_ref(&whole));
        assert!(told(1100).is_empty());
        // Across, there is room for the longer headers.
        let six = crate::fragments::pieces_across(pieces).unwrap();
        assert_eq!(six.most.get(), pieces.most.get() - 28);
    }
}

fn dns_options() -> Settings {
    Settings {
        proto: 17,
        dst: port(op::EQ, 53, 0),
        allow_options: 1,
        ..pass()
    }
}

/// However a packet is cut, and in whatever order the pieces come, some of them
/// twice and some over others, it is what it was.
#[test]
fn any_pieces_make_the_packet_they_are_of() {
    let mut x = 5u32;
    let mut pick = |n: usize| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        usize::try_from(x >> 8).unwrap() % n
    };
    let p = Process::new();
    p.load(&[("", &[(pass(), "")])]);
    p.reassembles(1);
    for _ in 0..200 {
        let units = 2 + pick(90);
        let body = data(units * 8 + pick(8));
        let whole = four(200, &[], &body);
        let mut cuts = Vec::new();
        let mut at = 0;
        while at < units {
            let n = 1 + pick(units - at);
            let end = if at + n == units {
                body.len()
            } else {
                (at + n) * 8
            };
            cuts.push((at * 8, end - at * 8));
            at += n;
        }
        // One piece alone is no fragment.
        if cuts.len() == 1 {
            continue;
        }
        // Some that lie over them.
        for _ in 0..pick(3) {
            let a = pick(units);
            let n = 1 + pick(units - a);
            if a + n < units {
                cuts.push((a * 8, n * 8));
            }
        }
        for i in (1..cuts.len()).rev() {
            cuts.swap(i, pick(i + 1));
        }
        let mut done = None;
        for (at, len) in cuts {
            if let Some((out, _)) = p.cleaned(&cut4(&whole, at, len)) {
                assert_eq!(out, whole);
                done = Some(());
                break;
            }
        }
        assert!(done.is_some());
        p.stacks.of(&p.vnet).fragments.purge(u64::MAX);
    }
}

#[test]
fn pieces_that_cannot_be_are_dropped() {
    let p = Process::new();
    p.load(&[("", &[(pass(), "")])]);
    let whole = ip6(200, 64, &data(400));
    let cut = |at, len| cut6(&whole, (40, 6), at, len);
    // IPv6's that overlap take the others with them (RFC 5722).
    for (at, len) in [(96, 200), (0, 200), (0, 8)] {
        assert!(p.cleaned(&cut(0, 104)).is_none() && p.pieces() == 1);
        assert!(p.cleaned(&cut(at, len)).is_none());
        assert_eq!(p.pieces(), 0, "{at} {len}");
    }
    // As does one past the last.
    assert!(p.cleaned(&cut(200, 200)).is_none() && p.pieces() == 1);
    let longer = ip6(200, 64, &data(800));
    assert!(p.cleaned(&cut6(&longer, (40, 6), 400, 200)).is_none());
    assert_eq!((p.pieces(), p.reason(Reason::Fragment)), (0, 4));
    // An IPv4 one goes alone; an empty one is none.
    p.reassembles(1);
    let whole = four(200, &[], &data(400));
    assert!(p.cleaned(&cut4(&whole, 200, 200)).is_none());
    let longer = four(200, &[], &data(800));
    assert!(p.cleaned(&cut4(&longer, 400, 200)).is_none());
    assert!(p.cleaned(&cut4(&whole, 8, 0)).is_none());
    assert_eq!((p.pieces(), p.reason(Reason::Fragment)), (1, 6));
    let out = p.cleaned(&cut4(&whole, 0, 200)).unwrap();
    assert_eq!(out.0, whole);
}

#[test]
fn only_so_many_pieces_are_held() {
    let f = Fragments::default();
    let of = |id| Of {
        family: 2,
        proto: 1,
        zone: 0,
        id,
        src: [0; 16],
        dst: [0; 16],
    };
    let piece = || Piece {
        m: packet(&[0; 28]),
        data: 20,
        last: 0,
        len: 8,
        more: true,
    };
    // Of small ones, only 64 in each 4 KiB.
    for i in 0..64 {
        assert!(matches!(f.add(of(0), 16 * i, piece(), 100, 1), Ok(None)));
    }
    let many = f.add(of(0), 16 * 64, piece(), 100, 1);
    assert_eq!(many.unwrap_err(), Reason::Fragment);
    assert!(f.add(of(0), 4096, piece(), 100, 1).is_ok());
    // For room, those go first that nothing came for longest.
    for id in 1..=35 {
        f.add(of(id), 0, piece(), 100, 5).unwrap();
    }
    assert_eq!(f.len(), 100);
    f.add(of(1), 16, piece(), 100, 5).unwrap();
    assert_eq!(f.len(), 36);
    f.purge(4);
    assert_eq!(f.len(), 36);
    f.purge(5);
    assert_eq!(f.len(), 0);
}

#[test]
fn scrub_rules_say_what_is_cleaned() {
    let p = Process::new();
    p.load(&[("", &[(pass(), "")])]);
    let whole = four(17, &[], &[udp(1, 2), data(92)].concat());
    let len = u16::try_from(whole.len() - 20).unwrap().to_be_bytes();
    let whole = [&whole[..24], &len, &whole[26..]].concat();
    let both = |p: &Process| {
        let a = p.cleaned(&cut4(&whole, 0, 48)).is_some();
        (a, p.cleaned(&cut4(&whole, 48, 52)).map(|o| o.0.len()))
    };
    // One that no rule matches is left as it is, whatever it is.
    let other = Settings {
        src: net4([1, 1, 1, 1], 32),
        ..scrub()
    };
    p.reassembles(1);
    p.scrubs(core::slice::from_ref(&other));
    assert_eq!(both(&p), (true, Some(72)));
    let mut odd = four(6, &[], &[0; 20]);
    odd[20 + 13] = 0x03;
    assert!(p.passes(&odd, Dir::In));
    // The first that matches counts, and `no scrub` is no other.
    p.scrubs(&[other.clone(), scrub()]);
    assert_eq!(both(&p), (false, Some(whole.len())));
    assert!(!p.passes(&odd, Dir::In));
    let mut no = scrub();
    no.action = action::NO_SCRUB;
    p.scrubs(&[no, scrub()]);
    assert_eq!(both(&p), (true, Some(72)));
    let mut apart = scrub();
    apart.flags = flag::NOT_REASSEMBLED | flag::NO_DF | flag::RANDOM_ID;
    apart.min_ttl = 70;
    p.scrubs(&[apart]);
    assert_eq!(both(&p), (true, Some(72)));
    let mut kept = whole.clone();
    kept[6] = 0xc0;
    let (out, _) = p.cleaned(&summed(kept.clone())).unwrap();
    assert_eq!((out[6], out[8]), (0, 70));
    assert_ne!(out[4..6], whole[4..6]);
    // Without rules `set reassemble yes no-df` does as much of it.
    p.scrubs(&[]);
    p.reassembles(3);
    let (out, _) = p.cleaned(&summed(kept.clone())).unwrap();
    assert_eq!((out[6], out[8], &out[4..6]), (0, 64, &whole[4..6]));
}

#[test]
fn rules_change_headers() {
    let p = Process::new();
    let set = Settings {
        scrub_flags: NO_DF | RANDOM_ID | SET_TOS,
        set_tos: 0x2c,
        min_ttl: 65,
        max_mss: 1000,
        ..pass()
    };
    p.load(&[("", &[(set, "")])]);
    let syn = |mss: u16, before: &[u8]| {
        let mut t = alloc::vec![0; 20];
        t[..4].copy_from_slice(&[0, 9, 0, 80]);
        t[13] = 2;
        t.extend(before);
        t.extend([2, 4]);
        t.extend(mss.to_be_bytes());
        t.resize(t.len().next_multiple_of(4), 0);
        t[12] = u8::try_from(t.len() / 4 * 16).unwrap();
        t
    };
    // At an even place and at an odd one.
    for before in [&[][..], &[1]] {
        for (mss, after) in [(1460, 1000), (536, 536)] {
            let mut t = syn(mss, before);
            // To be right for these bytes alone, which the change keeps.
            let s = !sum(&t);
            t[16..18].copy_from_slice(&s.to_be_bytes());
            let mut b = ip4(A, B, 6, &[], &t);
            (b[1], b[6]) = (0x13, 0x40);
            let (out, _) = p.cleaned(&summed(b)).unwrap();
            assert_eq!((out[1], out[6], out[8]), (0x2f, 0, 65));
            let at = 40 + before.len() + 2;
            assert_eq!(out[at..at + 2], u16::to_be_bytes(after));
            assert_eq!(sum(&out[20..]), 0xffff);
        }
    }
    let mut b = ip6(6, 3, &syn(9000, &[]));
    (b[0], b[1]) = (0x61, 0x3a);
    let (out, _) = p.cleaned(&b).unwrap();
    assert_eq!((out[0], out[1], out[7]), (0x62, 0xfa, 65));
    // One whose checksum the interface makes keeps what it has.
    let mut m = packet(&summed(ip4(A, B, 6, &[], &syn(9000, &[]))));
    m.hdr.csum_flags = csum::IP_TCP;
    let at = At {
        point: Point::Ip,
        dir: Dir::Out,
        ifindex: p.lo0(),
    };
    let Verdict::Pass(m) = p
        .stacks
        .of(&p.vnet)
        .check(&p.vnet, &net::view::enter(), at, m)
    else {
        panic!();
    };
    let mut b = [0; 8];
    m.data.copy_out(36, &mut b);
    assert_eq!(b, [0, 0, 0, 0, 2, 4, 3, 0xe8]);
}
