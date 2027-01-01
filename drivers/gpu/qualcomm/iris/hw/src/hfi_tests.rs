// SPDX-License-Identifier: BSD-2-Clause
//! The queues in a buffer of the real size, against the specification's layout.

use std::cell::RefCell;
use std::string::String;
use std::vec;
use std::vec::Vec;

use crate::hfi::{self, Error, LONGEST, Message, Queue, Received, Shared};

struct Buffer(RefCell<Vec<u32>>);

impl Buffer {
    fn new() -> Self {
        let b = Self(RefCell::new(vec![0; hfi::BYTES / 4]));
        hfi::init(&b, 0x2580_0000);
        b
    }

    /// The word at byte `at`.
    fn at(&self, at: usize) -> u32 {
        self.0.borrow()[at / 4]
    }

    fn set(&self, at: usize, v: u32) {
        self.0.borrow_mut()[at / 4] = v;
    }

    /// Puts `message` in ring `q` as the firmware would.
    fn firmware_sends(&self, q: usize, message: &[u32]) {
        let header = 0x120 + q * 0x38;
        let mut write = self.at(header + 0x34) as usize;
        for &w in message {
            self.set(0x1c8 + q * 0x10_0000 + 4 * write, w);
            write = (write + 1) % 0x4_0000;
        }
        self.set(header + 0x34, u32::try_from(write).unwrap());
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

/// A message of `words` words whose payload counts up from `seed`.
fn message(words: u32, seed: u32) -> Vec<u32> {
    let mut m: Vec<u32> = (0..words).map(|i| seed + i).collect();
    m[0] = 4 * words;
    m
}

#[test]
fn the_table_is_the_specifications() {
    let b = Buffer::new();
    let table: Vec<u32> = (0..6).map(|i| b.at(4 * i)).collect();
    assert_eq!(table, [0, 456, 288, 56, 3, 3]);
    let expect = [
        (0x120, 0x2580_01c8, 0x0101_0000, 1),
        (0x158, 0x2590_01c8, 0x0101_0001, 1),
        (0x190, 0x25a0_01c8, 0x0101_0002, 0),
    ];
    for (h, addr, kind, wants_interrupt) in expect {
        assert_eq!(b.at(h), 1, "active");
        assert_eq!((b.at(h + 4), b.at(h + 8)), (addr, kind));
        assert_eq!(b.at(h + 0xc), 0x4_0000, "a megabyte, in words");
        assert_eq!((b.at(h + 0x18), b.at(h + 0x1c)), (1, 1));
        assert_eq!(b.at(h + 0x20), wants_interrupt);
        assert_eq!((b.at(h + 0x30), b.at(h + 0x34)), (0, 0));
    }
    // The last ring ends inside the buffer.
    const { assert!(0x1c8 + 3 * 0x10_0000 <= hfi::BYTES) };
}

#[test]
fn a_command_goes_into_its_ring_and_wraps() {
    let b = Buffer::new();
    assert_eq!(hfi::send(&b, &message(10, 100)), Ok(true));
    assert_eq!(b.at(0x120 + 0x34), 10);
    assert_eq!((b.at(0x1c8), b.at(0x1c8 + 4)), (40, 101));
    // The firmware has read up to three words before the ring's end, and the host writes
    // from there.
    b.set(0x120 + 0x30, 0x3_fffd);
    b.set(0x120 + 0x34, 0x3_fffd);
    assert_eq!(hfi::send(&b, &message(5, 200)), Ok(true));
    assert_eq!(b.at(0x120 + 0x34), 2);
    assert_eq!(b.at(0x1c8 + 4 * 0x3_ffff), 202);
    assert_eq!((b.at(0x1c8), b.at(0x1c8 + 4)), (203, 204));
    // A firmware that asks for no interrupt gets none.
    b.set(0x120 + 0x20, 0);
    assert_eq!(hfi::send(&b, &message(8, 0)), Ok(false));
}

#[test]
fn a_full_ring_takes_nothing_and_asks_for_word() {
    let b = Buffer::new();
    // Room for nine words: the tenth would make the ring look empty.
    b.set(0x120 + 0x30, 10);
    assert_eq!(hfi::send(&b, &message(10, 0)), Err(Error::Full));
    assert_eq!((b.at(0x120 + 0x34), b.at(0x120 + 0x24)), (0, 1));
    assert_eq!(hfi::send(&b, &message(9, 0)), Ok(true));
}

#[test]
fn messages_that_cannot_be_are_not_sent() {
    let b = Buffer::new();
    assert_eq!(hfi::send(&b, &[]), Err(Error::Length));
    assert_eq!(hfi::send(&b, &[12, 0]), Err(Error::Length));
    let long = message(u32::try_from(LONGEST).unwrap() + 1, 0);
    assert_eq!(hfi::send(&b, &long), Err(Error::Length));
    b.set(0x120 + 0x34, 0x4_0000);
    assert_eq!(hfi::send(&b, &message(8, 0)), Err(Error::Corrupt));
}

#[test]
fn the_firmwares_messages_come_out_in_order() {
    let b = Buffer::new();
    let mut into = [0u32; LONGEST];
    assert_eq!(hfi::receive(&b, Queue::Message, &mut into), Ok(None));
    // Near the ring's end, so that the second one wraps.
    b.set(0x158 + 0x30, 0x3_fff0);
    b.set(0x158 + 0x34, 0x3_fff0);
    b.firmware_sends(1, &message(12, 500));
    b.firmware_sends(1, &message(9, 700));
    let got = hfi::receive(&b, Queue::Message, &mut into)
        .unwrap()
        .unwrap();
    assert_eq!(
        got,
        Received {
            words: 12,
            doorbell: false
        }
    );
    assert_eq!(into[..12], message(12, 500)[..]);
    // The firmware waits for room: it is told, once.
    b.set(0x158 + 0x24, 1);
    let got = hfi::receive(&b, Queue::Message, &mut into)
        .unwrap()
        .unwrap();
    assert_eq!(
        got,
        Received {
            words: 9,
            doorbell: true
        }
    );
    assert_eq!(into[..9], message(9, 700)[..]);
    assert_eq!(b.at(0x158 + 0x24), 0);
    assert_eq!(b.at(0x158 + 0x30), 5);
    assert_eq!(hfi::receive(&b, Queue::Message, &mut into), Ok(None));
    // The log's ring is read the same way, and nothing of its header is changed.
    b.firmware_sends(2, &message(8, 900));
    let got = hfi::receive(&b, Queue::Debug, &mut into).unwrap().unwrap();
    assert_eq!((got.words, b.at(0x190 + 0x20)), (8, 0));
}

#[test]
fn a_ring_that_cannot_be_right_is_emptied() {
    let mut into = [0u32; LONGEST];
    // A length that is no number of words, none, longer than a message, longer than what
    // was written.
    for bad in [[7u32, 0, 0], [0, 0, 0], [4100, 0, 0], [16, 0, 0]] {
        let b = Buffer::new();
        b.firmware_sends(1, &bad);
        assert_eq!(
            hfi::receive(&b, Queue::Message, &mut into),
            Err(Error::Corrupt)
        );
        assert_eq!(hfi::receive(&b, Queue::Message, &mut into), Ok(None));
    }
    let b = Buffer::new();
    b.set(0x158 + 0x30, 0x4_0000);
    assert_eq!(
        hfi::receive(&b, Queue::Message, &mut into),
        Err(Error::Corrupt)
    );
}

#[test]
fn the_first_message_is_the_specifications() {
    let m = hfi::system_init(1, 1);
    assert_eq!(m.len() * 4, 320);
    assert_eq!(m[..8], [320, 0, 1, 0, 0, 0, 0, 8]);
    // The command: answer, interrupt, not to be dropped; one word, the architecture.
    assert_eq!(m[8..17], [36, 0x0100_0001, 7, 1, 0, 1, 0, 0, 1]);
    let parsed = Message::parse(&m).unwrap();
    let packets: Vec<_> = parsed.packets().collect();
    assert_eq!(packets.len(), 8);
    let layout: Vec<(u32, u32)> = packets[1..]
        .iter()
        .map(|p| (p.kind, p.payload[0]))
        .collect();
    let expect = [
        (0x0300_0003, 8),
        (0x0300_0004, 32),
        (0x0300_0005, 16),
        (0x0300_0006, 0),
        (0x0300_0007, 1),
        (0x0300_0008, 1),
        (0x0300_0009, 1),
    ];
    assert_eq!(layout, expect);
    let ids: Vec<u32> = packets.iter().map(|p| p.id).collect();
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8]);
    // And it goes through the ring whole.
    let b = Buffer::new();
    assert_eq!(hfi::send(&b, &m), Ok(true));
    assert_eq!(b.at(0x120 + 0x34), 80);
}

#[test]
fn the_firmwares_answer_is_read() {
    // The answer to the first command, and the version, a string of eleven bytes.
    let text = b"video-fw.2\0\0";
    let mut m = vec![0u32; 8];
    m.extend([32, hfi::SYSTEM_INIT, hfi::SUCCESS, 0, 0, 9, 0, 0]);
    m.extend([44, hfi::IMAGE_VERSION, 0, hfi::PAYLOAD_STRING, 0, 10, 0, 0]);
    m.extend(
        text.chunks(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap())),
    );
    m[0] = u32::try_from(4 * m.len()).unwrap();
    m[2] = 3;
    m[7] = 2;
    let parsed = Message::parse(&m).unwrap();
    assert_eq!((parsed.session, parsed.id), (0, 3));
    let packets: Vec<_> = parsed.packets().collect();
    assert_eq!(packets.len(), 2);
    assert_eq!(
        (packets[0].kind, packets[0].flags & hfi::SUCCESS),
        (hfi::SYSTEM_INIT, 1)
    );
    let mut out = [0u8; 64];
    let n = packets[1].text(&mut out);
    assert_eq!(String::from_utf8_lossy(&out[..n]), "video-fw.2");
    // Text longer than there is room for is cut.
    assert_eq!(packets[1].text(&mut out[..5]), 5);
}

#[test]
fn packets_that_cannot_be_end_the_list() {
    assert_eq!(Message::parse(&[32, 0, 0]), Err(Error::Corrupt));
    assert_eq!(
        Message::parse(&[36, 0, 0, 0, 0, 0, 0, 1]),
        Err(Error::Corrupt)
    );
    // Two packets said, and the second longer than the message.
    let mut m = vec![0u32; 8];
    m.extend([32, hfi::SYSTEM_INIT, 0, 0, 0, 0, 0, 0]);
    m.extend([64, hfi::IMAGE_VERSION, 0, 0, 0, 0, 0, 0]);
    m[0] = u32::try_from(4 * m.len()).unwrap();
    m[7] = 2;
    assert_eq!(Message::parse(&m).unwrap().packets().count(), 1);
    // More packets said than there are.
    m[7] = 9;
    m[16] = 32;
    assert_eq!(Message::parse(&m).unwrap().packets().count(), 2);
}

#[test]
fn the_two_messages_after_the_first() {
    let v = hfi::version_request(1, 8);
    assert_eq!((v[0], v[2], v[7]), (64, 1, 1));
    assert_eq!(v[8..14], [32, 0x0300_0001, 0xB, 0, 0, 8]);
    let c = hfi::collapse_between_frames(2, 9);
    assert_eq!((c[0], c[2], c[7]), (68, 2, 1));
    assert_eq!(c[8..14], [36, 0x0300_0002, 0, 1, 0, 9]);
    assert_eq!(c[16], 1);
}
