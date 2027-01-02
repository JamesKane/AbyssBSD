// SPDX-License-Identifier: BSD-2-Clause
//! Tests of the IPv4 option code against what `ip_options.c` does.

use super::*;

const ME: [u8; 4] = [10, 0, 0, 1];
const ME2: [u8; 4] = [10, 0, 1, 1];
const PEER: [u8; 4] = [10, 0, 0, 9];
const FAR: [u8; 4] = [192, 0, 2, 7];

struct Host;

impl Env for Host {
    fn local(&self, a: &[u8; 4]) -> bool {
        *a == ME || *a == ME2
    }
    fn on_link(&self, a: &[u8; 4]) -> Option<[u8; 4]> {
        match a {
            [10, 0, 0, _] => Some(ME),
            [10, 0, 1, _] => Some(ME2),
            _ => None,
        }
    }
    fn routed(&self, a: &[u8; 4]) -> Option<[u8; 4]> {
        match a {
            [10, 0, 0, _] => Some(ME),
            [10, 0, 1, _] | [192, 0, 2, _] => Some(ME2),
            _ => None,
        }
    }
    fn received_on(&self, _a: &[u8; 4]) -> Option<[u8; 4]> {
        Some(ME)
    }
    fn time(&self) -> u32 {
        0x0102_0304
    }
}

const HOST: Conf = Conf {
    process: 1,
    sourceroute: false,
    accept_sourceroute: false,
    forwarding: false,
};
const ROUTER: Conf = Conf {
    process: 1,
    sourceroute: true,
    accept_sourceroute: true,
    forwarding: true,
};

fn run(conf: &Conf, dst: [u8; 4], opts: &[u8]) -> (Done, [u8; 4], Vec<u8>) {
    let (mut d, mut o) = (dst, opts.to_vec());
    let done = input(conf, &Host, &mut d, &mut o);
    (done, d, o)
}

const PASS: Done = Done::Pass { forward: false };

#[test]
fn a_route_is_recorded_while_there_is_room() {
    // Room for two addresses; this host's goes in the first.
    let rr = [RR, 11, 4, 0, 0, 0, 0, 0, 0, 0, 0, EOL];
    let (done, _, o) = run(&HOST, ME, &rr);
    assert_eq!(done, PASS);
    assert_eq!(o, [RR, 11, 8, 10, 0, 0, 1, 0, 0, 0, 0, EOL]);
    // Passing through: the address it leaves by.
    let (done, _, o) = run(&ROUTER, FAR, &rr);
    assert_eq!(done, PASS);
    assert_eq!(o, [RR, 11, 8, 10, 0, 1, 1, 0, 0, 0, 0, EOL]);
    // Full: left alone.
    let full = [RR, 7, 8, 1, 2, 3, 4, EOL];
    assert_eq!(run(&HOST, ME, &full), (PASS, ME, full.to_vec()));
    // No way to the destination.
    let (done, ..) = run(&ROUTER, [172, 16, 0, 1], &rr);
    assert_eq!(done, Done::Bad { ty: 3, code: 1 });
}

#[test]
fn timestamps_are_added_in_each_form() {
    let only = [TS, 12, 5, TS_TSONLY, 0, 0, 0, 0, 0, 0, 0, 0];
    let (done, _, o) = run(&HOST, ME, &only);
    assert_eq!(done, PASS);
    assert_eq!(o, [TS, 12, 9, 0, 1, 2, 3, 4, 0, 0, 0, 0]);
    let with = [TS, 12, 5, TS_TSANDADDR, 0, 0, 0, 0, 0, 0, 0, 0];
    let (_, _, o) = run(&HOST, ME, &with);
    assert_eq!(o, [TS, 12, 13, 1, 10, 0, 0, 1, 1, 2, 3, 4]);
    // Asked of this host, and of another.
    let mine = [TS, 12, 5, TS_PRESPEC, 10, 0, 0, 1, 0, 0, 0, 0];
    let (_, _, o) = run(&HOST, ME, &mine);
    assert_eq!(o, [TS, 12, 13, 3, 10, 0, 0, 1, 1, 2, 3, 4]);
    let other = [TS, 12, 5, TS_PRESPEC, 10, 0, 0, 9, 0, 0, 0, 0];
    assert_eq!(run(&HOST, ME, &other), (PASS, ME, other.to_vec()));
    // Full: the overflow count goes up, until it would wrap.
    let full = [TS, 8, 9, 0xe0, 0, 0, 0, 1];
    let (done, _, o) = run(&HOST, ME, &full);
    assert_eq!((done, o[3]), (PASS, 0xf0));
    let (done, ..) = run(&HOST, ME, &o);
    assert_eq!(done, Done::Bad { ty: 12, code: 22 });
    // An address and no room for its time.
    let short = [TS, 10, 5, TS_TSANDADDR, 0, 0, 0, 0, 0, 0];
    assert_eq!(run(&HOST, ME, &short).0, Done::Bad { ty: 12, code: 22 });
    // No such flag.
    let flag = [TS, 12, 5, 2, 0, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(run(&HOST, ME, &flag).0, Done::Bad { ty: 12, code: 23 });
}

#[test]
fn a_source_route_is_followed_only_where_allowed() {
    // For this host, next stop 10.0.1.5, then 192.0.2.7.
    let lsrr = [NOP, LSRR, 11, 4, 10, 0, 1, 5, 192, 0, 2, 7];
    // A host drops it; a router that does not do source routes says so.
    assert_eq!(run(&HOST, ME, &lsrr).0, Done::Drop);
    let quiet = Conf {
        forwarding: true,
        ..HOST
    };
    assert_eq!(run(&quiet, ME, &lsrr).0, Done::Bad { ty: 3, code: 5 });
    // One that does: its own address in the record, on to the next stop.
    let (done, dst, o) = run(&ROUTER, ME, &lsrr);
    assert_eq!(done, Done::Pass { forward: true });
    assert_eq!(dst, [10, 0, 1, 5]);
    assert_eq!(o, [NOP, LSRR, 11, 8, 10, 0, 1, 1, 192, 0, 2, 7]);
    // A strict route's next stop must be a neighbour.
    let ssrr = [NOP, SSRR, 7, 4, 192, 0, 2, 7];
    assert_eq!(run(&ROUTER, ME, &ssrr).0, Done::Bad { ty: 3, code: 5 });
    // Not at a stop: a loose route goes on, a strict one has failed.
    let (done, dst, _) = run(&ROUTER, FAR, &lsrr);
    assert_eq!((done, dst), (PASS, FAR));
    assert_eq!(run(&HOST, FAR, &lsrr).0, Done::Bad { ty: 3, code: 5 });
    let strict = [NOP, SSRR, 11, 4, 10, 0, 1, 5, 192, 0, 2, 7];
    assert_eq!(run(&ROUTER, FAR, &strict).0, Done::Bad { ty: 3, code: 5 });
    // At its end: taken only if such routes are accepted.
    let end = [NOP, LSRR, 7, 8, 10, 0, 0, 9];
    assert_eq!(run(&HOST, ME, &end).0, Done::Bad { ty: 3, code: 5 });
    assert_eq!(run(&ROUTER, ME, &end).0, PASS);
}

#[test]
fn malformed_options_point_at_the_fault() {
    // A length past the end; a length of one; a pointer below four.
    assert_eq!(
        run(&HOST, ME, &[RR, 12, 4, 0]).0,
        Done::Bad { ty: 12, code: 21 }
    );
    assert_eq!(
        run(&HOST, ME, &[NOP, 99, 1, 0]).0,
        Done::Bad { ty: 12, code: 22 }
    );
    assert_eq!(
        run(&HOST, ME, &[RR, 7, 3, 0, 0, 0, 0, EOL]).0,
        Done::Bad { ty: 12, code: 22 }
    );
    // An option with no length byte.
    assert_eq!(
        run(&HOST, ME, &[NOP, NOP, NOP, RR]).0,
        Done::Bad { ty: 12, code: 24 }
    );
    // Unknown options and what follows the end are not looked at.
    let odd = [30, 4, 9, 9, EOL, RR, 99, 0];
    assert_eq!(run(&HOST, ME, &odd), (PASS, ME, odd.to_vec()));
    // Every byte string is an answer, never a panic.
    let mut seed = 0x2545_f491_u32;
    for _ in 0..20_000 {
        let mut o = [0u8; 40];
        for b in &mut o {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            #[allow(clippy::cast_possible_truncation, reason = "a random byte")]
            let r = seed as u8;
            // Mostly the options that are processed.
            *b = match r % 8 {
                0 => RR,
                1 => TS,
                2 => LSRR,
                3 => SSRR,
                _ => r >> 3,
            };
        }
        let len = 4 * (1 + (seed as usize >> 8) % 10);
        let _ = run(&ROUTER, ME, &o[..len]);
        let _ = run(&HOST, FAR, &o[..len]);
        let _ = srcroute(&o[..len], PEER);
        let _ = reflected(&o[..len], PEER, true);
        let _ = Options::from_user(&o[..len]);
    }
}

#[test]
fn settings_ignore_or_refuse_all_options() {
    let rr = [RR, 7, 4, 0, 0, 0, 0, EOL];
    let off = Conf { process: 0, ..HOST };
    assert_eq!(run(&off, ME, &rr), (PASS, ME, rr.to_vec()));
    let refuse = Conf { process: 2, ..HOST };
    assert_eq!(run(&refuse, ME, &rr).0, Done::Bad { ty: 3, code: 13 });
}

#[test]
fn a_socket_keeps_a_source_routes_first_hop_apart() {
    assert_eq!(Options::from_user(&[]), Ok(None));
    assert_eq!(Options::from_user(&[NOP; 3]), Err(Errno::EINVAL));
    assert_eq!(Options::from_user(&[NOP; 228]), Err(Errno::EMSGSIZE));
    assert_eq!(Options::from_user(&[NOP; 44]), Err(Errno::EINVAL));
    assert_eq!(Options::from_user(&[RR, 9, 4, 0]), Err(Errno::EINVAL));
    let rr = [RR, 7, 4, 0, 0, 0, 0, EOL];
    let o = Options::from_user(&rr).unwrap().unwrap();
    assert_eq!((o.dst, o.list()), ([0; 4], &rr[..]));
    assert_eq!(o.to_user()[..4], [0; 4]);
    // `A, B, C`: the packet goes to A with `B, C` in the option.
    let route = [
        NOP, LSRR, 15, 4, 10, 0, 0, 9, 10, 0, 1, 5, 192, 0, 2, 7, RR, 7, 4, 0, 0, 0, 0, EOL,
    ];
    let o = Options::from_user(&route).unwrap().unwrap();
    assert_eq!(o.dst, PEER);
    assert_eq!(
        o.list(),
        [
            NOP, LSRR, 11, 4, 10, 0, 1, 5, 192, 0, 2, 7, RR, 7, 4, 0, 0, 0, 0, EOL
        ]
    );
    // Forty-four bytes that a route's first hop brings down to forty.
    let mut long = [NOP; 44];
    long[..3].copy_from_slice(&[LSRR, 11, 4]);
    assert_eq!(Options::from_user(&long).unwrap().unwrap().list().len(), 40);
    // A route too short to have a first hop.
    assert_eq!(Options::from_user(&[LSRR, 3, 4, EOL]), Err(Errno::EINVAL));
}

#[test]
fn a_reply_goes_back_along_the_route_it_came_by() {
    // From PEER by way of 10.0.1.5 and 192.0.2.7, ended here.
    let came = [NOP, LSRR, 11, 12, 10, 0, 1, 5, 192, 0, 2, 7];
    let back = srcroute(&came, PEER).unwrap();
    assert_eq!(back.dst, [192, 0, 2, 7]);
    assert_eq!(back.list(), [NOP, LSRR, 11, 4, 10, 0, 1, 5, 10, 0, 0, 9]);
    // Not at its end, or no route at all.
    assert_eq!(srcroute(&[NOP, LSRR, 7, 4, 10, 0, 1, 5], PEER), None);
    assert_eq!(srcroute(&[RR, 7, 8, 1, 2, 3, 4, EOL], PEER), None);
    // A reply keeps the record and the timestamps; the rest goes.
    let opts = [RR, 7, 8, 10, 0, 0, 1, NOP, 30, 4, 9, 9];
    let r = reflected(&opts, PEER, false).unwrap();
    assert_eq!(
        (r.dst, r.list()),
        ([0; 4], &[RR, 7, 8, 10, 0, 0, 1, EOL][..])
    );
    assert_eq!(reflected(&[NOP, NOP, NOP, EOL], PEER, true), None);
    // The way back first, when such routes are taken.
    let both = [NOP, LSRR, 7, 8, 10, 0, 1, 5, RR, 7, 8, 10, 0, 0, 1, EOL];
    let r = reflected(&both, PEER, true).unwrap();
    assert_eq!(r.dst, [10, 0, 1, 5]);
    assert_eq!(
        r.list(),
        [NOP, LSRR, 7, 4, 10, 0, 0, 9, RR, 7, 8, 10, 0, 0, 1, EOL]
    );
    assert_eq!(reflected(&both, PEER, false).unwrap().dst, [0; 4]);
}
