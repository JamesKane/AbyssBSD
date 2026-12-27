// SPDX-License-Identifier: BSD-2-Clause
//! The card layer over a controller that is a few lines around the
//! simulated card.

use alloc::collections::VecDeque;
use alloc::vec;
use std::sync::Mutex;

use super::*;
use crate::proto::{Cid, Csd, SECTOR, bits, pretty_size, r1};
use crate::sim::{Answer, SdCard, State};

fn s() -> Sleepable {
    // SAFETY: host tests run on a thread that may block.
    unsafe { Sleepable::assume() }
}

struct Model {
    card: Option<SdCard>,
    ios: Ios,
    log: Vec<String>,
    /// Errors for coming data transfers, after `.0` more blocks.
    fail: VecDeque<(usize, MmcError)>,
}

struct Sim(Mutex<Model>);

impl Sim {
    fn new(card: Option<SdCard>) -> Self {
        Self(Mutex::new(Model {
            card,
            ios: Ios::OFF,
            log: Vec::new(),
            fail: VecDeque::new(),
        }))
    }

    fn discover(&self) -> Option<Card> {
        discover(self, &s(), &|a| {
            self.0.lock().unwrap().log.push(format!("{a}"));
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut SdCard) -> T) -> T {
        f(self.0.lock().unwrap().card.as_mut().unwrap())
    }

    fn log(&self) -> Vec<String> {
        self.0.lock().unwrap().log.clone()
    }
}

impl Host for Sim {
    fn caps(&self) -> HostCaps {
        HostCaps {
            voltages: proto::ocr::V320_330 | proto::ocr::V330_340,
            max_clock: 200_000_000,
            high_speed: true,
            four_bit: true,
            max_blocks: 65535,
        }
    }

    fn set_ios(&self, _: &Sleepable, ios: &Ios) {
        let mut m = self.0.lock().unwrap();
        m.ios = *ios;
        if ios.vdd.is_none()
            && let Some(c) = &mut m.card
        {
            c.power_cycle();
        }
    }

    fn request(&self, _: &Sleepable, req: &mut Request) -> Result<(), MmcError> {
        let mut m = self.0.lock().unwrap();
        assert!(m.ios.clock != 0 && m.ios.vdd.is_some(), "no clock or power");
        let m = &mut *m;
        let Some(c) = &mut m.card else {
            return Err(MmcError::Timeout);
        };
        if c.state as u32 <= State::Standby as u32 {
            assert!(m.ios.clock <= 400_000, "too fast to identify a card");
        }
        match c.command(req.opcode, req.arg) {
            Answer::Silent if req.response == Response::None => Ok(()),
            Answer::Silent => Err(MmcError::Timeout),
            Answer::Short(v) => {
                assert!(req.direction.is_none());
                req.answer[0] = v;
                Ok(())
            }
            Answer::Long(v) => {
                assert_eq!(req.response, Response::Long);
                req.answer = v;
                Ok(())
            }
            Answer::Send { r1, block, more } => {
                assert_eq!(req.direction, Some(Direction::Read));
                assert_eq!(more, req.stop);
                req.answer[0] = r1;
                let mut data = Vec::new();
                while data.len() < req.buf.len() {
                    if let Some(f) = m.fail.pop_front_if(|f| data.len() / block == f.0) {
                        return Err(f.1);
                    }
                    assert_eq!(c.four_bit, m.ios.four_bit);
                    data.extend(c.read_block(more).ok_or(MmcError::Timeout)?);
                }
                req.buf.copy_from(&data);
                if more {
                    let Answer::Short(v) = c.command(proto::cmd::STOP_TRANSMISSION, 0) else {
                        panic!("not stopped");
                    };
                    req.stopped = v;
                }
                Ok(())
            }
            Answer::Receive { r1, more } => {
                assert_eq!(req.direction, Some(Direction::Write));
                assert_eq!(more, req.stop);
                req.answer[0] = r1;
                for (i, b) in req.buf.to_vec().chunks(SECTOR).enumerate() {
                    if let Some(f) = m.fail.pop_front_if(|f| i == f.0) {
                        return Err(f.1);
                    }
                    c.write_block(b, more);
                }
                if more {
                    let Answer::Short(v) = c.command(proto::cmd::STOP_TRANSMISSION, 0) else {
                        panic!("not stopped");
                    };
                    req.stopped = v;
                }
                Ok(())
            }
        }
    }

    fn read_only(&self) -> bool {
        false
    }

    fn sleep_ms(&self, _: &Sleepable, _: u64) {}
}

fn pattern(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i / 7 + i * seed + seed) % 251).to_le_bytes()[0])
        .collect()
}

#[test]
fn registers_decode_as_freebsd_decodes_them() {
    assert_eq!(bits(&[0x8000_0001, 0x4000_0000], 62, 2), 2);
    assert_eq!(bits(&[0x8000_0001, 0x4000_0000], 30, 3), 0b101);
    let cid = Cid::parse(&SdCard::cid());
    assert_eq!(
        cid.describe(true),
        "SDHC SD16G 8.0 SN 0028FF59 MFG 08/2018 by 3 SD"
    );
    assert_eq!(cid.serial_string(), "0028FF59");
    // An OEM that is no text, and a name with a control character.
    let odd = Cid::parse(&[0x1b00_0141, 0x1b42_0000, 0x1012_3456, 0x7800_7a00]);
    assert_eq!(
        odd.describe(false),
        "SD A?B 1.0 SN 12345678 MFG 10/2007 by 27 0x0001"
    );
    // A 16 GB card's register, and a 2 GB one's with 1024-byte blocks.
    let c = Csd::parse(&[0x400e_0032, 0x5b59_0000, 0x73a7_7f80, 0x0a40_4001]).unwrap();
    assert!(c.high_capacity);
    assert_eq!((c.tran_speed, c.classes), (25_000_000, 0x5b5));
    assert_eq!(c.capacity, 15_523_119_104);
    assert_eq!(pretty_size(c.capacity), "16GB");
    let c = Csd::parse(&[0x002f_0032, 0x5b5a_83c2, 0x92ff_ff80, 0x1680_0045]).unwrap();
    assert!(!c.high_capacity);
    assert_eq!((c.read_block, c.write_block), (1024, 1024));
    assert_eq!(c.erase_sectors, 256);
    // Version 3 is not known.
    assert_eq!(Csd::parse(&[0x8000_0000, 0, 0, 0]), None);
    // The largest fields overflow nothing.
    assert!(Csd::parse(&[0x3fff_ffff, u32::MAX, u32::MAX, u32::MAX]).is_some());
    assert_eq!(pretty_size(1_015_808_000), "1GB");
    assert_eq!(pretty_size(968_884_224), "969MB");
}

#[test]
fn a_high_capacity_card_is_identified_and_driven_fast() {
    let h = Sim::new(Some(SdCard::high_capacity(1024)));
    let c = h.discover().unwrap();
    assert_eq!(c.rca, sim::RCA);
    assert!(c.high_capacity && !c.read_only);
    assert_eq!(c.sectors, 1024 * 2048);
    assert_eq!(c.erase_sectors, 8192);
    assert_eq!(c.bus(), "50.0MHz/4bit");
    assert!(h.with(|c| c.fast && c.four_bit && c.state == State::Transfer));
    assert!(h.log().is_empty(), "{:?}", h.log());
}

#[test]
fn an_old_card_keeps_the_slow_timing_and_is_addressed_in_bytes() {
    let mut card = SdCard::standard();
    card.high_speed = false;
    let h = Sim::new(Some(card));
    let c = h.discover().unwrap();
    assert!(!c.high_capacity);
    assert_eq!(c.sectors, 2 << 20);
    assert_eq!(c.bus(), "25.0MHz/4bit");
    let data = pattern(SECTOR * 3, 5);
    let (_, r) = c.transfer(&h, &s(), Direction::Write, 1000, data.clone().into());
    assert_eq!(r, Ok(()));
    assert_eq!(h.with(|c| c.blocks[&1002].clone()), data[1024..]);
    let (b, r) = c.transfer(&h, &s(), Direction::Read, 1000, vec![0; SECTOR * 3].into());
    assert_eq!((b.to_vec(), r), (data, Ok(())));
    assert_eq!(c.erase(&h, &s(), 1000, 1002), Ok(()));
    assert_eq!(h.with(|c| c.erased.clone()), [(1000, 1002)]);
}

#[test]
fn what_is_no_usable_card_is_left_without_power() {
    let h = Sim::new(None);
    assert_eq!(h.discover(), None);
    assert_eq!(h.log(), ["No compatible cards found on bus"]);
    assert_eq!(h.0.lock().unwrap().ios, Ios::OFF);

    let mut card = SdCard::high_capacity(64);
    card.locked = true;
    let h = Sim::new(Some(card));
    assert_eq!(h.discover(), None);
    assert_eq!(h.log(), ["Card is password protected, skipping"]);
    assert_eq!(h.0.lock().unwrap().ios, Ios::OFF);

    // It never finishes powering up.
    let mut card = SdCard::high_capacity(64);
    card.power_up = u32::MAX;
    let h = Sim::new(Some(card));
    assert_eq!(h.discover(), None);
}

#[test]
fn a_command_is_tried_four_times() {
    for (n, found) in [(3, true), (4, false)] {
        let mut card = SdCard::high_capacity(64);
        card.deaf.insert(proto::cmd::SEND_CSD, n);
        let h = Sim::new(Some(card));
        assert_eq!(h.discover().is_some(), found, "{n}");
        let expect: &[&str] = if found {
            &[]
        } else {
            &["CMD9 failed, RESULT: 1", "Error getting CSD 1"]
        };
        assert_eq!(h.log(), expect);
    }
}

#[test]
fn data_goes_both_ways_in_single_and_multiple_blocks() {
    let h = Sim::new(Some(SdCard::high_capacity(64)));
    let c = h.discover().unwrap();
    for (at, n) in [(0, 1), (5, 2), (c.sectors - 256, 256)] {
        let data = pattern(SECTOR * n, n);
        let (_, r) = c.transfer(&h, &s(), Direction::Write, at, data.clone().into());
        assert_eq!(r, Ok(()));
        let (b, r) = c.transfer(&h, &s(), Direction::Read, at, vec![0; data.len()].into());
        assert_eq!((b.to_vec() == data, r), (true, Ok(())));
    }
    // Past the end, and not of whole sectors.
    for (at, len) in [
        (c.sectors, 512),
        (c.sectors - 1, 1024),
        (u64::MAX, 512),
        (0, 100),
        (0, 0),
    ] {
        let (b, r) = c.transfer(&h, &s(), Direction::Read, at, vec![0; len].into());
        assert_eq!((b.len(), r), (len, Err(MmcError::Invalid)));
    }
}

#[test]
fn a_transfer_that_fails_is_stopped_and_done_again() {
    let h = Sim::new(Some(SdCard::high_capacity(64)));
    let c = h.discover().unwrap();
    let data = pattern(SECTOR * 8, 3);
    for direction in [Direction::Write, Direction::Read] {
        h.0.lock().unwrap().fail.extend([
            (3, MmcError::BadCrc),
            (0, MmcError::Timeout),
            (7, MmcError::BadCrc),
        ]);
        let (b, r) = c.transfer(&h, &s(), direction, 64, data.clone().into());
        assert_eq!((b.to_vec() == data, r), (true, Ok(())));
        assert!(h.0.lock().unwrap().fail.is_empty());
    }
    // Four in a row are given up; the card then works.
    h.0.lock().unwrap().fail.extend([(1, MmcError::BadCrc); 4]);
    let (b, r) = c.transfer(&h, &s(), Direction::Read, 64, vec![0; 4096].into());
    assert_eq!((b.len(), r), (4096, Err(MmcError::BadCrc)));
    let (b, r) = c.transfer(&h, &s(), Direction::Read, 64, vec![0; 4096].into());
    assert_eq!((b.to_vec() == data, r), (true, Ok(())));
    // A card that is gone is not asked again.
    h.0.lock().unwrap().fail.push_back((1, MmcError::Gone));
    h.with(|c| c.log.clear());
    let (_, r) = c.transfer(&h, &s(), Direction::Read, 64, vec![0; 4096].into());
    assert_eq!(r, Err(MmcError::Gone));
    assert_eq!(h.with(|c| c.log.clone()), [proto::cmd::READ_MULTIPLE_BLOCK]);
}

#[test]
fn a_card_that_says_a_write_failed_is_believed() {
    let h = Sim::new(Some(SdCard::high_capacity(64)));
    let c = h.discover().unwrap();
    // Once: the second try is good.
    h.with(|c| c.complaint = r1::ERROR);
    let (_, r) = c.transfer(&h, &s(), Direction::Write, 1, vec![7; 1024].into());
    assert_eq!(r, Ok(()));
    let writes = h.with(|c| c.log.iter().filter(|c| **c == 25).count());
    assert_eq!(writes, 2);
}

#[test]
fn deletes_become_erases_of_whole_erase_sectors() {
    let mut e = Eraser::new(8);
    let mut done = Vec::new();
    let mut run = |e: &mut Eraser, from, to| {
        let _ = e.delete(from, to, |a, b| {
            done.push((a, b));
            Ok::<(), ()>(())
        });
    };
    // Too small alone; joined with what follows it.
    run(&mut e, 4, 8);
    run(&mut e, 8, 12);
    run(&mut e, 12, 24);
    // Backward.
    run(&mut e, 60, 64);
    run(&mut e, 56, 60);
    // What was left over is written meanwhile: it is not erased.
    run(&mut e, 80, 84);
    e.touched(83, 84);
    run(&mut e, 84, 96);
    assert_eq!(done, [(8, 24), (56, 64), (88, 96)]);
}

#[test]
fn an_erase_stays_on_the_card() {
    let h = Sim::new(Some(SdCard::high_capacity(64)));
    let c = h.discover().unwrap();
    assert_eq!(c.erase(&h, &s(), 8192, 16384), Ok(()));
    assert_eq!(h.with(|c| c.erased.clone()), [(8192, 16384)]);
    for (a, b) in [(0, 0), (5, 4), (0, c.sectors + 1)] {
        assert!(c.erase(&h, &s(), a, b).is_err());
    }
}

#[test]
fn error_lines_are_limited_to_five_a_second() {
    let mut e = Errors::default();
    assert_eq!((0..20).filter(|_| e.may_log(5)).count(), 5);
    assert!(e.may_log(1_000_000_005));
}
