// SPDX-License-Identifier: BSD-2-Clause
//! Votes from the rail levels read on the Radxa Dragon Q8B (`qcom-sc8280xp` 03 §3.2).

use crate::hfi::Level;
use crate::votes::{Error, SC8280XP_CX, SC8280XP_GX, levels, vote};

const GFX: [u16; 9] = [0, 64, 128, 192, 224, 256, 320, 384, 416];
const CX: [u16; 9] = [0, 16, 64, 128, 192, 256, 384, 416, 480];
const MX: [u16; 10] = [0, 16, 128, 192, 224, 256, 320, 384, 416, 480];

#[test]
fn the_cores_votes_on_the_board() {
    let t = levels(&SC8280XP_GX, &GFX, &MX).unwrap();
    assert_eq!(t.len(), 9);
    assert_eq!(t[0], Level { vote: 0, khz: 0 });
    // 270 MHz: level 64 is the rail's index 1; the follower's first level of at least 64 is
    // 128, its index 2.
    assert_eq!(
        t[1],
        Level {
            vote: 64 << 16 | 2 << 8 | 1,
            khz: 270_000
        }
    );
    assert_eq!(
        t[8],
        Level {
            vote: 416 << 16 | 8 << 8 | 8,
            khz: 690_000
        }
    );
}

#[test]
fn the_units_votes_on_the_board() {
    let t = levels(&SC8280XP_CX, &CX, &MX).unwrap();
    // 200 MHz asks for 48, which the rail answers with 64.
    assert_eq!(
        t[1],
        Level {
            vote: 64 << 16 | 2 << 8 | 2,
            khz: 200_000
        }
    );
    assert_eq!(
        t[2],
        Level {
            vote: 128 << 16 | 2 << 8 | 3,
            khz: 500_000
        }
    );
}

#[test]
fn the_tables_are_the_ones_sent_on_the_board() {
    // 02 §6.4.
    let gx: std::vec::Vec<u32> = levels(&SC8280XP_GX, &GFX, &MX)
        .unwrap()
        .iter()
        .map(|l| l.vote)
        .collect();
    assert_eq!(
        gx,
        [
            0,
            0x0040_0201,
            0x0080_0202,
            0x00C0_0303,
            0x00E0_0404,
            0x0100_0505,
            0x0140_0606,
            0x0180_0707,
            0x01A0_0808
        ]
    );
    let cx: std::vec::Vec<u32> = levels(&SC8280XP_CX, &CX, &MX)
        .unwrap()
        .iter()
        .map(|l| l.vote)
        .collect();
    assert_eq!(cx, [0, 0x0040_0202, 0x0080_0203]);
}

#[test]
fn a_follower_too_low_gives_its_highest() {
    assert_eq!(vote(416, &GFX, &[0, 16, 128]), Some(416 << 16 | 2 << 8 | 8));
}

#[test]
fn rails_that_cannot_serve_are_errors() {
    assert_eq!(levels(&SC8280XP_GX, &[], &MX), Err(Error::NoLevels));
    assert_eq!(levels(&SC8280XP_GX, &GFX, &[]), Err(Error::NoLevels));
    assert_eq!(
        levels(&SC8280XP_GX, &GFX[..8], &MX),
        Err(Error::TooHigh(690_000_000))
    );
}
