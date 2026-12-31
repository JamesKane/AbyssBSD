// SPDX-License-Identifier: BSD-2-Clause
//! A table of the specification's layout, with what was read on the Radxa Dragon Q8B.

#![allow(clippy::cast_possible_truncation)] // Test data is small.

use std::vec;
use std::vec::Vec;

use crate::{Error, Kind, Table};

/// One group: its number, and each resource's name, address and data.
type Group<'a> = (u16, &'a [(&'a str, u32, &'a [u8])]);

fn build(groups: &[Group<'_>]) -> Vec<u8> {
    let mut out = vec![0u8; 0x90];
    out[0] = 1;
    out[4..8].copy_from_slice(&[0xDB, 0x30, 0x03, 0x0C]);
    for (i, (id, list)) in groups.iter().enumerate() {
        let entries = out.len() - 0x90;
        let data = entries + list.len() * 24;
        let h = 8 + i * 16;
        out[h..h + 2].copy_from_slice(&id.to_le_bytes());
        out[h + 2..h + 4].copy_from_slice(&(entries as u16).to_le_bytes());
        out[h + 4..h + 6].copy_from_slice(&(data as u16).to_le_bytes());
        out[h + 6..h + 8].copy_from_slice(&(list.len() as u16).to_le_bytes());
        let mut pool = Vec::new();
        for (name, addr, aux) in *list {
            let mut e = [0u8; 24];
            e[..name.len()].copy_from_slice(name.as_bytes());
            e[16..20].copy_from_slice(&addr.to_le_bytes());
            e[20..22].copy_from_slice(&(aux.len() as u16).to_le_bytes());
            e[22..24].copy_from_slice(&(pool.len() as u16).to_le_bytes());
            out.extend_from_slice(&e);
            pool.extend_from_slice(aux);
        }
        out.extend_from_slice(&pool);
    }
    out
}

fn levels(l: &[u16]) -> Vec<u8> {
    let mut out = vec![0u8; 32];
    for (i, v) in l.iter().enumerate() {
        out[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
    }
    out
}

fn board() -> Vec<u8> {
    let cx = levels(&[0, 16, 64, 128, 192, 256, 384, 416, 480]);
    let mx = levels(&[0, 16, 128, 192, 224, 256, 320, 384, 416, 480]);
    let gfx = levels(&[0, 64, 128, 192, 224, 256, 320, 384, 416]);
    let mut sh0 = Vec::new();
    sh0.extend_from_slice(&9_000_000u32.to_le_bytes());
    sh0.extend_from_slice(&128u16.to_le_bytes());
    sh0.extend_from_slice(&[1, 0]);
    build(&[
        (
            3,
            &[
                ("cx.lvl", 0x30000, &cx),
                ("mx.lvl", 0x30010, &mx),
                ("gfx.lvl", 0x30050, &gfx),
            ],
        ),
        (4, &[("smpa1", 0x40000, &[])]),
        (
            5,
            &[
                ("MC0", 0x50000, &[]),
                ("SH0", 0x50004, &sh0),
                ("ACV", 0x500AC, &[]),
            ],
        ),
    ])
}

#[test]
fn the_boards_rails_are_found_by_name() {
    let bytes = board();
    let t = Table::new(&bytes).unwrap();
    assert_eq!(t.len(), 7);
    let gfx = t.find("gfx.lvl").unwrap();
    assert_eq!(gfx.addr, 0x30050);
    assert_eq!(gfx.kind(), Kind::Arc);
    assert_eq!(
        gfx.levels().as_slice(),
        &[0, 64, 128, 192, 224, 256, 320, 384, 416]
    );
    // No retention level on this rail: 16 is answered by 64.
    assert_eq!(gfx.levels().at_least(16), Some(1));
    assert_eq!(gfx.levels().at_least(416), Some(8));
    assert_eq!(gfx.levels().at_least(417), None);
    assert_eq!(t.find("mx.lvl").unwrap().levels().as_slice().len(), 10);
    assert!(t.find("gmxc.lvl").is_none());
    assert!(t.find("").is_none());
    assert!(t.find("far.too.long").is_none());
}

#[test]
fn a_bus_manager_gives_its_unit_and_width() {
    let bytes = board();
    let t = Table::new(&bytes).unwrap();
    let sh0 = t.find("SH0").unwrap();
    assert_eq!(sh0.kind(), Kind::Bcm);
    assert_eq!(sh0.bcm(), Some((9_000_000, 128)));
    assert_eq!(t.find("MC0").unwrap().bcm(), None);
    assert_eq!(t.find("ACV").unwrap().addr, 0x500AC);
}

#[test]
fn a_name_of_eight_characters_has_no_terminator() {
    let bytes = build(&[(5, &[("ABCDEFGH", 0x50010, &[]), ("ABCDEFG", 0x50014, &[])])]);
    let t = Table::new(&bytes).unwrap();
    assert_eq!(t.find("ABCDEFGH").unwrap().addr, 0x50010);
    assert_eq!(t.find("ABCDEFG").unwrap().addr, 0x50014);
}

#[test]
fn a_table_that_cannot_be_right_is_refused() {
    let good = board();
    assert_eq!(Table::new(&good[..0x40]).unwrap_err(), Error::Short);
    let mut bad = good.clone();
    bad[5] = 0;
    assert_eq!(Table::new(&bad).unwrap_err(), Error::Magic);
    // A group that says it has more entries than there are bytes.
    let mut bad = good.clone();
    bad[8 + 6..8 + 8].copy_from_slice(&0xFFFFu16.to_le_bytes());
    assert_eq!(Table::new(&bad).unwrap_err(), Error::Bounds);
    // Data past the end: the resource is not found, nothing panics.
    let mut bad = good;
    let entry = 0x90;
    bad[entry + 22..entry + 24].copy_from_slice(&0xFFF0u16.to_le_bytes());
    let t = Table::new(&bad).unwrap();
    assert!(t.find("cx.lvl").is_none());
    assert!(t.find("mx.lvl").is_some());
}

#[test]
fn all_ones_is_refused() {
    assert_eq!(Table::new(&[0xFF; 0x200]).unwrap_err(), Error::Magic);
}
