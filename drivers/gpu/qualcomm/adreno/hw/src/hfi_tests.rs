// SPDX-License-Identifier: BSD-2-Clause
//! The queues against a buffer the test plays the unit's part in.

#![allow(clippy::cast_possible_truncation)] // Test data is small.

use std::cell::RefCell;
use std::vec;
use std::vec::Vec;

use crate::hfi::{self, Error, Header, Level, Reply, Sequence, Shared, init, receive, reply, send};

struct Buffer(RefCell<Vec<u32>>);

impl Buffer {
    fn new() -> Self {
        Self(RefCell::new(vec![0; hfi::BYTES / 4]))
    }
    fn get(&self, w: usize) -> u32 {
        self.0.borrow()[w]
    }
    fn set(&self, w: usize, v: u32) {
        self.0.borrow_mut()[w] = v;
    }
}

impl Shared for Buffer {
    fn read(&self, word: usize) -> u32 {
        self.0.borrow()[word]
    }
    fn write(&self, word: usize, value: u32) {
        self.0.borrow_mut()[word] = value;
    }
    fn barrier(&self) {}
}

// Where the specification puts things, in words.
const CMD_HDR: usize = 0x18 / 4;
const RSP_HDR: usize = 0x48 / 4;
const CMD_RING: usize = 0x1000 / 4;
const RSP_RING: usize = 0x2000 / 4;
const READ: usize = 10;
const WRITE: usize = 11;

#[test]
fn the_table_is_laid_out_as_the_unit_expects() {
    let b = Buffer::new();
    init(&b, 0x6000_5000);
    let table: Vec<u32> = (0..6).map(|i| b.get(i)).collect();
    assert_eq!(table, [0, 120, 6, 12, 2, 2]);
    // No third queue.
    assert_eq!(b.get(0x78 / 4), 0);
    for (i, h) in [CMD_HDR, RSP_HDR].into_iter().enumerate() {
        let words: Vec<u32> = (0..12).map(|w| b.get(h + w)).collect();
        let addr = 0x6000_5000 + 0x1000 * (i as u32 + 1);
        assert_eq!(
            words,
            [1, addr, 0x0a00 | i as u32, 1024, 0, 0, 1, 1, 1, 0, 0, 0]
        );
    }
}

#[test]
fn a_command_is_padded_to_four_words() {
    let b = Buffer::new();
    init(&b, 0);
    send(&b, &[0x11, 0x22]).unwrap();
    let ring: Vec<u32> = (0..5).map(|i| b.get(CMD_RING + i)).collect();
    assert_eq!(ring, [0x11, 0x22, 0xFAFA_FAFA, 0xFAFA_FAFA, 0]);
    assert_eq!(b.get(CMD_HDR + WRITE), 4);
    send(&b, &[1, 2, 3, 4]).unwrap();
    assert_eq!(b.get(CMD_HDR + WRITE), 8);
    assert_eq!(b.get(CMD_RING + 7), 4);
}

#[test]
fn a_command_wraps_and_a_full_ring_refuses() {
    let b = Buffer::new();
    init(&b, 0);
    // The unit has read up to word 1020, the host written as far.
    b.set(CMD_HDR + READ, 1020);
    b.set(CMD_HDR + WRITE, 1020);
    send(&b, &[1, 2, 3, 4, 5, 6]).unwrap();
    assert_eq!(b.get(CMD_RING + 1023), 4);
    assert_eq!(b.get(CMD_RING), 5);
    assert_eq!(b.get(CMD_RING + 3), 0xFAFA_FAFA);
    assert_eq!(b.get(CMD_HDR + WRITE), 4);
    // 1015 words are free now; 252 at a time fit four times, not five.
    let big = [7u32; 252];
    for _ in 0..4 {
        send(&b, &big).unwrap();
    }
    assert_eq!(send(&b, &big), Err(Error::Full));
    assert_eq!(b.get(CMD_HDR + 5), 1);
    assert_eq!(send(&b, &[1; 8]), Err(Error::Full));
    assert_eq!(send(&b, &[1; 4]), Ok(()));
    assert_eq!(send(&b, &[1; 4]), Err(Error::Full));
    assert_eq!(send(&b, &[]), Err(Error::Length));
    assert_eq!(send(&b, &[0; 256]), Err(Error::Length));
}

#[test]
fn indexes_outside_the_ring_are_refused() {
    let b = Buffer::new();
    init(&b, 0);
    b.set(CMD_HDR + READ, 1024);
    assert_eq!(send(&b, &[1]), Err(Error::Corrupt));
    b.set(RSP_HDR + WRITE, 0xFFFF_FFFF);
    let mut out = Vec::new();
    assert_eq!(receive(&b, &mut out), Err(Error::Corrupt));
}

/// The unit's part: a message into the response ring.
fn answer(b: &Buffer, words: &[u32]) {
    let mut w = b.get(RSP_HDR + WRITE) as usize;
    for &v in words {
        b.set(RSP_RING + w, v);
        w = (w + 1) % 1024;
    }
    b.set(RSP_HDR + WRITE, (w.next_multiple_of(4) % 1024) as u32);
}

#[test]
fn answers_are_read_one_at_a_time() {
    let b = Buffer::new();
    init(&b, 0);
    let mut out = Vec::new();
    assert_eq!(receive(&b, &mut out), Ok(false));
    let cmd = Header::new(hfi::MSG_START, 1, 0x123);
    answer(&b, &[126 | 3 << 8 | 1 << 16, cmd.0, 0]);
    answer(&b, &[100 | 4 << 8, 9, 8, 7]);
    assert_eq!(receive(&b, &mut out), Ok(true));
    assert_eq!(
        reply(&out),
        Some(Reply::Ack {
            seq: 0x123,
            error: 0
        })
    );
    assert_eq!(b.get(RSP_HDR + READ), 4);
    assert_eq!(receive(&b, &mut out), Ok(true));
    assert_eq!(
        reply(&out),
        Some(Reply::Fault {
            code: 9,
            payload: [8, 7]
        })
    );
    assert_eq!(receive(&b, &mut out), Ok(false));
    assert!(out.is_empty());
}

#[test]
fn an_answer_wraps() {
    let b = Buffer::new();
    init(&b, 0);
    b.set(RSP_HDR + READ, 1020);
    b.set(RSP_HDR + WRITE, 1020);
    answer(&b, &[126 | 6 << 8, 1 << 20, 5, 0, 0, 0]);
    let mut out = Vec::new();
    assert_eq!(receive(&b, &mut out), Ok(true));
    assert_eq!(out.len(), 6);
    assert_eq!(reply(&out), Some(Reply::Ack { seq: 1, error: 5 }));
    assert_eq!(b.get(RSP_HDR + READ), 4);
}

#[test]
fn a_message_without_a_length_empties_the_ring() {
    let b = Buffer::new();
    init(&b, 0);
    b.set(RSP_RING, 126);
    b.set(RSP_HDR + WRITE, 8);
    let mut out = Vec::new();
    assert_eq!(receive(&b, &mut out), Err(Error::Corrupt));
    assert_eq!(b.get(RSP_HDR + READ), 8);
    assert_eq!(receive(&b, &mut out), Ok(false));
    // An answer too long for the host's buffer empties the ring as well.
    b.set(RSP_RING + 8, 126 | 20 << 8);
    b.set(RSP_HDR + WRITE, 32);
    assert_eq!(receive(&b, &mut out), Err(Error::Corrupt));
    assert_eq!(b.get(RSP_HDR + READ), 32);
    // Answers are told by the command they repeat, not by their number.
    assert_eq!(
        reply(&[7 | 3 << 8, 5 << 20, 0]),
        Some(Reply::Ack { seq: 5, error: 0 })
    );
    // A short acknowledgement is no acknowledgement.
    assert_eq!(reply(&[126 | 1 << 8]), None);
    assert_eq!(reply(&[]), None);
}

#[test]
fn the_messages_have_the_specifications_sizes() {
    let gx = [
        Level { vote: 0, khz: 0 },
        Level {
            vote: 0x0040_0101,
            khz: 270_000,
        },
    ];
    let cx = [Level::default(); 3];
    let m = hfi::perf_table(5, &gx, &cx);
    assert_eq!(m.len(), 59);
    let h = Header(m[0]);
    assert_eq!((h.id(), h.words(), h.kind(), h.seq()), (4, 59, 0, 5));
    assert_eq!(&m[1..3], &[2, 3]);
    assert_eq!(&m[6..9], &[0x0040_0101, 0xFFFF_FFFF, 270_000]);
    // The unit's own levels begin at byte 0xcc.
    assert_eq!(m.len() - 8, 0xCC / 4);
    assert_eq!(
        hfi::feature(0, hfi::FEATURE_IFPC, 0x1680)[1..],
        [9, 1, 0x1680]
    );
    assert_eq!(hfi::core_fw_start(0).len(), 2);
    assert_eq!(hfi::start(0).len(), 1);
    assert_eq!(hfi::perf_vote(0, 3)[1..], [1, 3, 0]);
    assert_eq!(hfi::prepare_slumber(0).len(), 3);
    // Levels there are not are zero throughout.
    assert_eq!(&m[9..12], &[0, 0, 0]);
}

#[test]
fn the_bus_table_is_the_one_sent_on_the_board() {
    let r = hfi::BusResources {
        memory: [0x0005_0004, 0x0005_0000, 0x0005_00AC],
        config: 0x0005_003C,
    };
    let m = hfi::bw_table(2, &r);
    assert_eq!(m.len(), 160);
    assert_eq!(Header(m[0]).words(), 160);
    let at = |byte: usize| m[byte / 4];
    assert_eq!(
        [at(0x04), at(0x08), at(0x0C), at(0x10), at(0x14)],
        [1, 1, 3, 1, 1]
    );
    assert_eq!(at(0x18), 0x0005_003C);
    assert_eq!((at(0x30), at(0x48)), (0x4000_0000, 0x6000_0001));
    assert_eq!([at(0x60), at(0x64), at(0x68)], r.memory);
    assert_eq!([at(0x80), at(0x84), at(0x88)], [0x4000_0000; 3]);
    // Everything else is zero.
    assert_eq!(m.iter().filter(|&&w| w != 0).count(), 1 + 5 + 1 + 2 + 3 + 3);
}

#[test]
fn sequence_numbers_stay_below_all_ones() {
    let mut s = Sequence::default();
    let mut last = 0;
    for _ in 0..0x2000 {
        last = s.take();
        assert!(last < 0xFFF);
    }
    assert_eq!(last, 0x2000 % 0xFFF);
    assert_eq!(Sequence::default().take(), 1);
}
