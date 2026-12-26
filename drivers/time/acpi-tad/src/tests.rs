// SPDX-License-Identifier: BSD-2-Clause
//! The buffers. The methods run over a modelled bus in `geni-iic`'s tests.

use super::*;

const T: DateTime = DateTime {
    year: 2026,
    month: 12,
    day: 26,
    hour: 23,
    minute: 59,
    second: 58,
    nanosecond: 0,
};

/// `T` as firmware returns it, with a time zone.
fn buffer(zone: i16) -> Vec<u8> {
    let mut b = encode(&T);
    b[7] = 1;
    b[10..12].copy_from_slice(&zone.to_le_bytes());
    b
}

#[test]
fn a_time_reads_back() {
    assert_eq!(encode(&T)[..7], [0xea, 0x07, 12, 26, 23, 59, 58]);
    assert_eq!(decode(&buffer(NO_ZONE)), Some(T));
    assert_eq!(decode(&buffer(0)), Some(T));
    let mut b = buffer(0);
    b[8..10].copy_from_slice(&250u16.to_le_bytes());
    assert_eq!(decode(&b).unwrap().nanosecond, 250_000_000);
}

#[test]
fn a_time_zone_is_taken_out() {
    // UTC is local time and the zone.
    let t = decode(&buffer(360)).unwrap();
    assert_eq!((t.day, t.hour, t.minute), (27, 5, 59));
    let t = decode(&buffer(-60)).unwrap();
    assert_eq!((t.day, t.hour, t.minute), (26, 22, 59));
    assert_eq!(decode(&buffer(1441)), None);
    assert_eq!(decode(&buffer(i16::MIN)), None);
}

#[test]
fn what_is_no_time_is_refused() {
    // Not marked valid, as `encode` leaves it.
    assert_eq!(decode(&encode(&T)), None);
    assert_eq!(decode(&buffer(0)[..15]), None);
    assert_eq!(decode(&[]), None);
    for (at, v) in [(2, 0), (2, 13), (3, 0), (3, 32), (4, 24), (5, 60), (6, 61)] {
        let mut b = buffer(0);
        b[at] = v;
        assert_eq!(decode(&b), None, "byte {at} = {v}");
    }
    assert_eq!(decode(&[0xff; LEN]), None);
}
