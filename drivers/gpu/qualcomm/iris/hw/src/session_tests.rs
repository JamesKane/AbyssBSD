// SPDX-License-Identifier: BSD-2-Clause
//! A decoder session's messages and sizes against figures worked out by hand from the
//! specification's formulas.

use crate::hfi;
use crate::session::{self, Buffer, Kind, Numbers, Payload, Port, Settings};
use crate::sizes::{self, Codec, Picture};

#[test]
fn a_message_is_one_packet_numbered_on() {
    let mut n = Numbers {
        message: 3,
        packet: 10,
    };
    let open = n.open(0x1234);
    // No session in the header of the message that opens one.
    assert_eq!(open.words()[..8], [68, 0, 3, 0, 0, 0, 0, 1]);
    assert_eq!(
        open.words()[8..],
        [36, 0x0100_0003, 3, 1, 0, 10, 0, 0, 0x1234]
    );
    let codec = n.choice(0x1234, session::CODEC, Port::None, Codec::H264.number());
    assert_eq!(codec.words()[..3], [68, 0x1234, 4]);
    assert_eq!(codec.words()[8..14], [36, 0x0300_0100, 0, 9, 0, 11]);
    let start = n.command(0x1234, session::START, session::ANSWER, Port::Stream);
    assert_eq!(start.words().len(), 16);
    assert_eq!(start.words()[8..14], [32, 0x0100_0005, 3, 0, 1, 12]);
    // What the queue takes: the first word is the length in bytes.
    let parsed = hfi::Message::parse(start.words()).unwrap();
    assert_eq!(parsed.session, 0x1234);
    assert_eq!(parsed.packets().count(), 1);
}

#[test]
fn a_subscription_lists_the_settings_after_its_kind() {
    let mut n = Numbers::default();
    let list = session::settings(Codec::H264);
    let m = n.subscribe(7, Port::Stream, session::ON_CHANGE, list);
    let w = m.words();
    assert_eq!(w[0] as usize, 4 * w.len());
    assert_eq!(w[8..13], [4 * (8 + 10), 0x0100_000B, 3, 0xB, 1]);
    assert_eq!(w[16], 1);
    assert_eq!(&w[17..], list);
    let with = n.subscribe(
        7,
        Port::Stream,
        session::WITH_BUFFERS,
        &[session::NO_OUTPUT],
    );
    assert_eq!(with.words()[16..], [2, 0x0300_016A]);
}

#[test]
fn a_buffer_is_given_and_asked_back() {
    let mut n = Numbers::default();
    let mut b = Buffer::empty(Kind::Stream, 2, 0x2_6000_0000, 0x6C_0000);
    b.data_bytes = 1000;
    b.stamp = 0x1_0000_0002;
    let given = n.buffer(9, &b, false);
    let w = given.words();
    assert_eq!(w[0], 128);
    assert_eq!(w[8..13], [96, 0x0100_0009, 1, 5, 1]);
    assert_eq!(
        w[16..],
        [
            1,
            2,
            0x6000_0000,
            2,
            0,
            0x6C_0000,
            0,
            1000,
            2,
            1,
            0x200,
            0,
            0,
            0,
            0,
            0
        ]
    );
    // Its descriptor comes back as it went.
    let back = Buffer::parse(&w[16..]).unwrap();
    assert_eq!(Buffer { flags: 0, ..back }, b);
    let line = Buffer::empty(Kind::Line, 0, 0x2700_0000, 4096);
    let asked = n.buffer(9, &line, true);
    assert_eq!(asked.words()[10], 3);
    assert_eq!(asked.words()[12], 1);
    assert_eq!(asked.words()[26], 0x201);
    // The session's lasting buffer and the reference pictures have their own ports.
    assert_eq!(Kind::Persist.port(), Port::None);
    assert_eq!(Kind::Reference.port(), Port::Pictures);
    assert!(Buffer::parse(&[99; 16]).is_none());
    assert!(Buffer::parse(&[1; 4]).is_none());
}

#[test]
fn settings_go_out_and_come_back() {
    let mut s = Settings::guess(Codec::H264);
    assert_eq!(s.value(session::RESOLUTION), Some([320 << 16 | 240, 0]));
    assert_eq!(s.value(session::BIT_DEPTH), Some([0x0008_0008, 0]));
    assert_eq!(s.value(session::COLOR_INFO), Some([0x1400_0003, 0]));
    assert_eq!((s.profile, s.level), (4, 18));
    assert_eq!(s.value(session::CODEC), None);
    // The firmware's report of a 1920x1080 stream in 1920x1088.
    assert!(s.take(session::RESOLUTION, &[1920 << 16 | 1088]));
    assert!(s.take(session::CROP, &[0, 8]));
    assert!(s.take(session::MIN_OUTPUT_COUNT, &[6]));
    assert!(s.take(session::BIT_DEPTH, &[0x000A_000A]));
    assert!(!s.take(session::CROP, &[0]));
    assert!(!s.take(session::PICTURE_TYPE, &[1]));
    assert_eq!(
        (s.width, s.height, s.crop, s.pictures, s.depth),
        (1920, 1088, [0, 0, 0, 8], 6, 10)
    );
    let mut n = Numbers::default();
    let crop = s.message(&mut n, 5, session::CROP, Port::Pictures).unwrap();
    assert_eq!(crop.words()[11], Payload::TwoPacked as u32);
    assert_eq!(crop.words()[16..], [0, 8]);
    let level = s.message(&mut n, 5, session::LEVEL, Port::Stream).unwrap();
    assert_eq!(level.words()[11], Payload::Choice as u32);
    // Every listed setting has a message.
    for codec in [Codec::H264, Codec::Hevc, Codec::Vp9] {
        for &p in session::settings(codec) {
            assert!(s.message(&mut n, 5, p, Port::Stream).is_some(), "{p:#x}");
        }
    }
}

#[test]
fn working_buffers_of_a_small_h264_stream() {
    let (w, h) = sizes::coded(Codec::H264, 320, 240);
    assert_eq!((w, h), (320, 240));
    assert_eq!(sizes::coded(Codec::Hevc, 320, 240), (320, 256));
    assert_eq!(sizes::persist(Codec::H264), 0x7_9A00);
    // Never less than a 1280x736 picture's: 942080 * 3 / 2 in quarters.
    assert_eq!(sizes::bin(Codec::H264, w, h), 1_413_120 + 4_239_360);
    // 20 by 15 blocks, 8 rows a field, four pictures.
    assert_eq!(
        sizes::comv(Codec::H264, w, h, 4),
        Some((40960 + 1536 + 512) * 4 + 512)
    );
    assert_eq!(sizes::non_comv(Codec::H264, w, h), Some(557_056));
    assert_eq!(sizes::comv(Codec::Vp9, w, h, 9), None);
    assert_eq!(sizes::non_comv(Codec::Vp9, w, h), None);
    // Term by term: 614400, 1280, 4 * 1024, 512, 4 * 256, 7680, 2560, 2 * 7680, 2560; then
    // the output's share, 2 * 10496 + 2 * 7680.
    assert_eq!(sizes::line(Codec::H264, w, h), 649_472 + 36_352);
    assert_eq!(sizes::stages(320, 240), 1);
    assert_eq!(sizes::stages(1920, 1088), 2);
    assert_eq!(sizes::stream(Codec::H264, 1920, 1088), 7_077_888);
    assert_eq!(sizes::stream(Codec::Vp9, 1920, 1088), 14_155_776);
    assert_eq!(sizes::stream(Codec::H264, 7680, 4320), 13_271_040);
}

#[test]
fn pictures_of_a_small_stream() {
    // 320x240 in 384x256 lines.
    assert_eq!(Picture::Nv12.rounded(320, 240), (384, 256));
    assert_eq!(Picture::Nv12.bytes(320, 240), 384 * 256 + 384 * 128);
    assert_eq!(Picture::Nv12.stride_lines(320, 240), Some((384, 256)));
    assert_eq!(Picture::Nv12Compressed.stride_lines(320, 240), None);
    assert_eq!(Picture::P010.bytes(320, 240), 2 * (384 * 256 + 384 * 128));
    // Compressed: 4096 + 98304 + 4096 + 49152 + 18432, and reference pictures are kept so.
    assert_eq!(Picture::Nv12Compressed.bytes(320, 240), 176_128);
    assert_eq!(Picture::Nv12.reference(), Picture::Nv12Compressed);
    assert_eq!(Picture::P010.reference(), Picture::Tp10Compressed);
    assert_eq!(Picture::Tp10Compressed.rounded(320, 240), (384, 240));
}
