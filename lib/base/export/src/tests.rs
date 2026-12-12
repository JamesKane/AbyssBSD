// SPDX-License-Identifier: BSD-2-Clause

use super::*;

#[test]
fn a_table_reads_back() {
    let entries: [(&[u8], u64); 3] = [(b"a", 1), (b"bc", u64::MAX), (b"d", 3)];
    let mut out = [0xaa; 128];
    encode(&entries, &mut out).unwrap();
    let t = Table::new(&out).unwrap();
    assert_eq!(t.len(), 3);
    for (i, &(n, a)) in entries.iter().enumerate() {
        assert_eq!(t.entry(i), Some((n, a)));
        assert_eq!(t.lookup(n), Some(a));
    }
    assert_eq!(t.lookup(b"b"), None);
    assert_eq!(t.lookup(b"e"), None);
    assert_eq!(t.entry(3), None);
}

#[test]
fn an_unwritten_space_is_no_table() {
    assert!(Table::new(&[0; 64]).is_none());
    assert!(Table::new(&[]).is_none());
}

#[test]
fn a_count_past_the_space_is_cut_off() {
    let mut out = [0; 40];
    out[..8].copy_from_slice(&MAGIC);
    out[8..12].copy_from_slice(&1000u32.to_le_bytes());
    let t = Table::new(&out).unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t.lookup(b"x"), None);
}

#[test]
fn too_small_and_unsorted_are_refused() {
    let mut out = [0; 16];
    assert_eq!(
        encode(&[(b"a", 1)], &mut out),
        Err(EncodeError::TooSmall { need: 33, have: 16 })
    );
    assert_eq!(
        encode(&[(b"b", 1), (b"a", 2)], &mut out),
        Err(EncodeError::Unsorted)
    );
    assert_eq!(encode(&[], &mut out), Ok(()));
    assert!(Table::new(&out).unwrap().is_empty());
}
