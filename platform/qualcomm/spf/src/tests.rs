// SPDX-License-Identifier: BSD-2-Clause
//! The protocols against a simulated DSP that offers what the Radxa Dragon Q8B's does. Where a
//! layout is what counts, the bytes are written out here and not made by the code under test.

use std::vec;
use std::vec::Vec;

use crate::domain::{AUDIO, State, Watch};
use crate::gpr::{self, Calls, Error};
use crate::graph::{Graph, Module};
use crate::memory::{self, DspAddress};
use crate::qrtr::{self, Address};
use crate::resource::{Block, Clock, Resource};
use crate::{bytes, qmi};

const DSP: u32 = 5;
const CONTROL: u32 = 0xffff_fffe;
const REGISTRY: u32 = 9;

fn of_dsp(port: u32) -> Address {
    Address { node: DSP, port }
}

fn ours(port: u32) -> Address {
    Address { node: 1, port }
}

/// What the DSP says of itself: a service on one of its ports.
fn offer(kind: u32, id: u32, instance: u32, port: u32) -> Vec<u8> {
    let words = [id, instance, DSP, port];
    qrtr::control(kind, of_dsp(CONTROL), ours(CONTROL), &words)
}

/// A message from the registry to the port that asked.
fn registry(m: &[u8]) -> Vec<u8> {
    qrtr::packet(qrtr::DATA, of_dsp(REGISTRY), ours(0x4000), m)
}

fn answer(transaction: u16, result: [u16; 2], state: Option<u32>) -> Vec<u8> {
    let result: Vec<u8> = result.iter().flat_map(|h| h.to_le_bytes()).collect();
    let state = state.map(u32::to_le_bytes);
    let mut values: Vec<(u8, &[u8])> = vec![(2, &result)];
    values.extend(state.as_ref().map(|s| (0x10, &s[..])));
    registry(&qmi::message(2, transaction, 0x20, &values))
}

fn news(name: &str, state: u32, number: u16) -> Vec<u8> {
    let (state, number) = (state.to_le_bytes(), number.to_le_bytes());
    let values: [(u8, &[u8]); 3] = [(1, &state), (2, name.as_bytes()), (3, &number)];
    registry(&qmi::message(4, 77, 0x22, &values))
}

const UP: u32 = 0x1fff_ffff;
const DOWN: u32 = 0x0fff_ffff;

/// A watch that asked the registry.
fn asked() -> Watch {
    let mut w = Watch::new();
    let _ = w.begin();
    assert_eq!(w.packet(&offer(4, 43, 0x101, 3)).len(), 0);
    assert_eq!(w.packet(&offer(4, 66, 0x4a01, REGISTRY)).len(), 1);
    assert_eq!(w.state(), State::Asked);
    w
}

#[test]
fn the_registry_is_asked_once_it_is_offered() {
    let mut w = Watch::new();
    let mut hello = bytes(&[1, 2, 1, CONTROL, 0, 20, 0xffff_ffff, CONTROL, 2]);
    hello.resize(52, 0);
    assert_eq!(w.begin(), hello);
    let back = qrtr::control(qrtr::HELLO, of_dsp(CONTROL), ours(CONTROL), &[]);
    assert_eq!(w.packet(&back).len(), 0, "greetings do not go in circles");
    assert_eq!(w.packet(&offer(4, 66, 0x4a02, 8)).len(), 0, "version 2");
    assert_eq!(w.state(), State::NoRegistry);
    let mut want = bytes(&[1, 1, 1, 0x4000, 0, 31, DSP, REGISTRY]);
    want.extend([0, 1, 0, 0x20, 0, 24, 0]);
    want.extend([1, 1, 0, 1]);
    want.extend([2, 17, 0]);
    want.extend(b"msm/adsp/audio_pd");
    want.resize(64, 0);
    assert_eq!(w.packet(&offer(4, 66, 0x4a01, REGISTRY)), [want]);
    assert_eq!(w.services().len(), 2);
    assert_eq!(w.strays(), 0);
}

#[test]
fn the_domain_comes_and_goes() {
    let mut w = asked();
    assert_eq!(w.packet(&answer(1, [0, 0], Some(DOWN))).len(), 0);
    assert_eq!(w.state(), State::Down);
    let mut ack = bytes(&[1, 1, 1, 0x4000, 0, 32, DSP, REGISTRY]);
    ack.extend([0, 2, 0, 0x23, 0, 25, 0]);
    ack.extend([1, 17, 0]);
    ack.extend(b"msm/adsp/audio_pd");
    ack.extend([2, 2, 0, 0x34, 0x12]);
    assert_eq!(w.packet(&news(AUDIO, UP, 0x1234)), [ack]);
    assert_eq!(w.state(), State::Up);
    assert_eq!(w.packet(&news("msm/adsp/sensor_pd", DOWN, 2)).len(), 0);
    assert_eq!(w.state(), State::Up, "that was another domain");
    // About to go down is as good as down.
    assert_eq!(w.packet(&news(AUDIO, 0x2fff_ffff, 3)).len(), 1);
    assert_eq!(w.state(), State::Down);

    let mut w = asked();
    let _ = w.packet(&answer(1, [0, 0], Some(UP)));
    assert_eq!(w.state(), State::Up);
    let _ = w.packet(&offer(5, 66, 0x4a01, REGISTRY));
    assert_eq!((w.state(), w.services().len()), (State::NoRegistry, 1));
    assert_eq!(w.packet(&offer(4, 66, 0x4a01, REGISTRY)).len(), 1);
    let bye = qrtr::control(qrtr::BYE, of_dsp(CONTROL), ours(CONTROL), &[]);
    let _ = w.packet(&bye);
    assert_eq!((w.state(), w.services().len()), (State::NoRegistry, 0));
}

/// News that overtakes the answer is the newer of the two.
#[test]
fn news_may_come_before_the_answer() {
    let mut w = asked();
    assert_eq!(w.packet(&news(AUDIO, UP, 1)).len(), 1);
    let _ = w.packet(&answer(1, [0, 0], Some(DOWN)));
    assert_eq!(w.state(), State::Up);
}

#[test]
fn only_the_registry_is_believed() {
    let mut w = asked();
    let _ = w.packet(&answer(9, [0, 0], Some(UP)));
    assert_eq!(w.state(), State::Asked, "the answer to something else");
    let up = answer(1, [0, 0], Some(UP));
    for (at, byte) in [(8, 6), (12, 8), (28, 1)] {
        let mut other = up.clone();
        other[at] = byte;
        let _ = w.packet(&other);
        assert_eq!(w.state(), State::Asked, "byte {at}");
    }
    let _ = w.packet(&answer(1, [1, 0x5e], None));
    assert_eq!(w.state(), State::Refused(0x5e));
}

/// A sender that asks for it is told to go on, whatever its packet held.
#[test]
fn a_packet_is_confirmed_when_asked() {
    let mut w = asked();
    let mut p = news(AUDIO, UP, 1);
    p[16] = 1;
    let out = w.packet(&p);
    let mut go_on = bytes(&[1, 7, 1, 0x4000, 0, 20, DSP, REGISTRY, 7, 1, 0x4000]);
    go_on.resize(52, 0);
    assert_eq!((out.len(), &out[1]), (2, &go_on));

    // The second version of the header, with four bytes more than this side knows.
    let mut p = vec![3, 1, 1, 4];
    p.extend(bytes(&[3]));
    p.extend([5, 0, 0xfe, 0xff, 1, 0, 0, 0x40]);
    p.extend([0xaa; 4]);
    p.extend([1, 2, 3, 0]);
    let read = qrtr::parse(&p).unwrap();
    assert_eq!((read.from, read.to), (of_dsp(CONTROL), ours(0x4000)));
    assert_eq!((read.confirm, read.data), (true, &[1, 2, 3][..]));
}

/// Cut off anywhere, or with any byte made large, a packet is read without harm.
#[test]
fn damaged_packets_are_survived() {
    let command = gpr::packet(1, 2, 3, 4, &[5; 8]);
    let whole = [news(AUDIO, UP, 1), offer(4, 66, 1, 2), command];
    for p in &whole {
        for n in 0..p.len() {
            let _ = asked().packet(&p[..n]);
            let _ = gpr::parse(&p[..n]);
            for v in [0, 3, 0x7f, 0xff] {
                let mut bad = p.clone();
                bad[n] = v;
                let _ = asked().packet(&bad);
                let _ = gpr::parse(&bad);
            }
        }
    }
    let mut w = asked();
    for n in 0..1000 {
        let _ = w.packet(&offer(4, 100 + n, 1, n));
    }
    assert_eq!(w.services().len(), 64);
}

/// What the service would send back.
fn reply(from: u32, token: u32, opcode: u32, payload: &[u32]) -> Vec<u8> {
    let size = 24 + 4 * u32::try_from(payload.len()).unwrap();
    let head = [size << 8 | 0x60, 0x0203, from, 1, token, opcode];
    bytes(&[&head[..], payload].concat())
}

#[test]
fn commands_get_their_own_answers() {
    // Is it ready?
    let state = (0x0100_1021, 0x0200_1007);
    let p = gpr::packet(1, gpr::MANAGER, 7, state.0, &[]);
    assert_eq!(p, bytes(&[0x1860, 0x0302, 1, 1, 7, state.0]));

    let mut c = Calls::default();
    let take = |c: &mut Calls, p: Vec<u8>| c.packet(&gpr::parse(&p).unwrap());
    let one = c.begin(1, state.0, state.1).unwrap();
    let two = c.begin(2, 0x0100_100f, 0x0200_1002).unwrap();
    assert_ne!(one, two);
    assert!(!take(&mut c, reply(1, 99, state.1, &[1])));
    assert!(
        !take(&mut c, reply(1, two, 0x0200_1002, &[1])),
        "not from 2"
    );
    assert!(take(&mut c, reply(1, one, 0x0200_1006, &[state.0])));
    assert!(!c.answered(one), "accepted, no more");
    assert!(take(&mut c, reply(1, one, state.1, &[1])));
    assert!(c.answered(one) && !c.answered(two));
    assert_eq!(c.end(one), Ok(bytes(&[1])));
    assert!(take(&mut c, reply(2, two, 0x0200_1005, &[0x0100_100f, 3])));
    assert_eq!(c.end(two), Err(Error::Refused(3)));

    let late = c.begin(1, state.0, state.1).unwrap();
    assert_eq!(c.end(late), Err(Error::Timeout));
    assert!(!take(&mut c, reply(1, late, state.1, &[1])));
    let cut = c.begin(1, state.0, state.1).unwrap();
    c.fail();
    assert!(c.answered(cut));
    assert_eq!(c.end(cut), Err(Error::Down));
    while c.begin(1, 1, 1).is_ok() {}
    assert_eq!(c.begin(1, 1, 1), Err(Error::Busy));
}

#[test]
fn requests_for_clocks_and_power() {
    let codec = Resource::Block(Block::Codec);
    let want = bytes(&[0, 0, 0, 20, 2, 0x0800_1032, 4, 0, 2]);
    assert_eq!((codec.request(), codec.release()), (want.clone(), want));
    let clock = Resource::Clock(Clock::PlaybackRecord, 19_200_000);
    assert_eq!(
        clock.request(),
        bytes(&[
            0,
            0,
            0,
            36,
            2,
            0x0800_102c,
            20,
            0,
            1,
            0x312,
            19_200_000,
            1,
            0
        ])
    );
    assert_eq!(
        clock.release(),
        bytes(&[0, 0, 0, 24, 2, 0x0800_102c, 8, 0, 1, 0x312])
    );
    assert_eq!(clock.answer(&bytes(&[0x0800_102c, 0])), Ok(()));
    let refused = clock.answer(&bytes(&[0x0800_102c, 2, 1, 0x312, 2]));
    assert_eq!(refused, Err(Error::Refused(2)));
    assert_eq!(
        codec.answer(&bytes(&[0x0800_102c, 0])),
        Err(Error::Malformed)
    );
    assert_eq!(codec.answer(&[]), Err(Error::Malformed));
}

/// Memory is given to the DSP by an address that names the stream, and only once.
#[test]
fn shared_memory_is_named_with_its_stream() {
    let at = DspAddress::new(0x1000, 0xc01).unwrap();
    // Pool 3, one region, no flags; the address; its size.
    let want = [0x0001_0003, 0, 0x1000, 1, 0x2000];
    assert_eq!(memory::map(at, 0x2000), bytes(&want));
    assert_eq!(DspAddress::new(1 << 32, 0xc01), None, "beyond its reach");
}

#[test]
fn the_check_needs_both_directions() {
    let at = DspAddress::new(0x1000, 0xc01).unwrap();
    let request = memory::request();
    assert_eq!(request, bytes(&[1, 0x0800_1005, 8, u32::MAX, 0, 0]));
    assert_eq!(
        memory::data(at, 0x77, request.len()),
        bytes(&[0x1000, 1, 0x77, 24])
    );
    let refused = Err(Error::Refused(2));
    assert!(memory::verdict(&refused, 2));
    assert!(!memory::verdict(&refused, u32::MAX), "never written");
    assert!(!memory::verdict(&Ok(vec![]), u32::MAX), "zeroes were read");
    assert!(!memory::verdict(&Err(Error::Timeout), 2));
}

/// Some commands have the plain result for an answer.
#[test]
fn a_plain_result_is_an_answer() {
    let mut c = Calls::default();
    for (status, want) in [(0, Ok(vec![])), (2, Err(Error::Refused(2)))] {
        let t = c.begin(1, memory::UNMAP, gpr::RESULT).unwrap();
        let p = reply(1, t, gpr::RESULT, &[memory::UNMAP, status]);
        assert!(c.packet(&gpr::parse(&p).unwrap()));
        assert_eq!(c.end(t), want);
    }
}

/// Two modules after one of another graph, word by word.
#[test]
fn a_graph_is_described() {
    const MODULES: [Module; 2] = [
        Module {
            kind: 0x0700_1015,
            number: 0x6111,
            inputs: 1,
            outputs: 1,
        },
        Module {
            kind: 0x0700_1023,
            number: 0x6112,
            inputs: 1,
            outputs: 0,
        },
    ];
    let g = Graph {
        number: 0x4011,
        direction: 1,
        container: 3,
        stack: 8192,
        modules: &MODULES,
    };
    let graphs = [
        1,
        0x4011,
        3,
        0x0800_100e,
        4,
        2,
        0x0800_100f,
        4,
        1,
        0x0800_1010,
        4,
        1,
    ];
    let containers = [
        1,
        0x4011,
        4,
        0x0800_1011,
        8,
        1,
        3,
        0x0800_1012,
        4,
        1,
        0x0800_1013,
        4,
        8192,
        0x0800_1014,
        4,
        2,
    ];
    let modules = [
        1,
        0x4011,
        0x4011,
        2,
        0x0700_1015,
        0x6111,
        0x0700_1023,
        0x6112,
    ];
    let ports = 0x0800_1015;
    let properties = [2, 0x6111, 1, ports, 8, 1, 1, 0x6112, 1, ports, 8, 1, 0, 0];
    let connections = [2, 0x6006, 1, 0x6111, 2, 0x6111, 1, 0x6112, 2, 0];
    let mut want = vec![0, 0, 0, 5 * 16 + 4 * (12 + 16 + 8 + 14 + 10)];
    want.extend([1, 0x0800_1001, 48, 0]);
    want.extend(graphs);
    want.extend([1, 0x0800_1000, 64, 0]);
    want.extend(containers);
    want.extend([1, 0x0800_1002, 32, 0]);
    want.extend(modules);
    want.extend([1, 0x0800_1003, 56, 0]);
    want.extend(properties);
    want.extend([1, 0x0800_1004, 40, 0]);
    want.extend(connections);
    assert_eq!(g.open(Some(0x6006)), bytes(&want));
    let itself = bytes(&[0, 0, 0, 24, 1, 0x0800_1005, 8, 0, 1, 0x4011]);
    assert_eq!(g.itself(), itself);
}

#[test]
fn a_block_of_sound_is_named() {
    let at = DspAddress::new(0x1000, 0xc01).unwrap();
    let want = [0x1000, 1, 0x77, 960, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(memory::play(at, 0x77, 960), bytes(&want));
    let played = |opcode, words: &[u32]| memory::played(opcode, &bytes(words));
    let done = 0x0500_1004;
    assert_eq!(
        played(done, &[0x1000, 1, 0x77, 0, 0, 0, 0, 0]),
        Some(Ok(()))
    );
    let refused = Some(Err(Error::Refused(1)));
    assert_eq!(played(done, &[0x1000, 1, 0x77, 1, 0, 0, 0, 0]), refused);
    assert_eq!(played(done, &[]), Some(Err(Error::Malformed)));
    assert_eq!(played(gpr::RESULT, &[memory::PLAY, 1]), refused);
    assert_eq!(played(gpr::RESULT, &[memory::PLAY, 0]), None);
    assert_eq!(played(0x0200_1006, &[memory::PLAY]), None);
}

/// A service that is still starting says that it is not ready, or refuses the question; both are
/// asked again. The rest is final.
#[test]
fn a_starting_service_is_asked_again() {
    let mut c = Calls::default();
    let mut ask = |opcode, payload: &[u32]| {
        let t = c.begin(1, gpr::GET_STATE, gpr::STATE).unwrap();
        assert!(c.packet(&gpr::parse(&reply(1, t, opcode, payload)).unwrap()));
        gpr::is_ready(&c.end(t))
    };
    assert_eq!(ask(gpr::RESULT, &[gpr::GET_STATE, 1]), Ok(false));
    assert_eq!(ask(gpr::STATE, &[0]), Ok(false));
    assert_eq!(ask(gpr::STATE, &[1]), Ok(true));
    assert_eq!(ask(gpr::STATE, &[]), Err(Error::Malformed));
    assert_eq!(gpr::is_ready(&Err(Error::Down)), Err(Error::Down));
    assert_eq!(gpr::is_ready(&Err(Error::Timeout)), Err(Error::Timeout));
}
