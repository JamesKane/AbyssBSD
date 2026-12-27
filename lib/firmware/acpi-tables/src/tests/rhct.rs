// SPDX-License-Identifier: BSD-2-Clause
//! RHCT tests.

extern crate std;
use std::vec::Vec;

use crate::rhct::{CacheBlocks, Hart, MmuType, parse};
use crate::testutil::{Mem, one};
use crate::{Error, Sdt};

const ISA: &[u8] = b"rv64imafdc_zicbom_Sstc_svpbmt\0";

/// Two harts that share an instruction set; only the first has the others.
fn body() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(0u32.to_le_bytes());
    b.extend(10_000_000u64.to_le_bytes());
    b.extend(5u32.to_le_bytes());
    b.extend(56u32.to_le_bytes());
    let mut node = |kind: u16, data: &[u8]| {
        let at = u32::try_from(36 + b.len()).unwrap();
        let len = (6 + data.len()).next_multiple_of(4);
        b.extend(kind.to_le_bytes());
        b.extend(u16::try_from(len).unwrap().to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(data);
        b.resize(b.len() + len - 6 - data.len(), 0);
        at
    };
    let mut isa = u16::try_from(ISA.len()).unwrap().to_le_bytes().to_vec();
    isa.extend(ISA);
    let isa = node(0, &isa);
    let cmo = node(1, &[0, 6, 0, 7]);
    let mmu = node(2, &[0, 1]);
    let mut hart = |uid: u32, nodes: &[u32]| {
        let mut d = u16::try_from(nodes.len()).unwrap().to_le_bytes().to_vec();
        d.extend(uid.to_le_bytes());
        nodes.iter().for_each(|n| d.extend(n.to_le_bytes()));
        node(0xffff, &d);
    };
    hart(0, &[isa, cmo, mmu]);
    hart(7, &[isa]);
    b
}

fn hart(m: &Mem, uid: u32) -> Result<Option<Hart<'_>>, Error> {
    parse(&Sdt::read(&m, 0).unwrap()).unwrap().hart(uid)
}

#[test]
fn harts_and_what_describes_them() {
    let m = one(*b"RHCT", 1, &body());
    let t = parse(&Sdt::read(&&m, 0).unwrap()).unwrap();
    assert_eq!(t.time_base_frequency(), 10_000_000);
    let h = hart(&m, 0).unwrap().unwrap();
    assert_eq!(h.isa, Some("rv64imafdc_zicbom_Sstc_svpbmt"));
    assert_eq!(h.mmu, Some(MmuType::Sv48));
    let blocks = CacheBlocks {
        management: Some(64),
        prefetch: None,
        zero: Some(128),
    };
    assert_eq!(h.cache_blocks, Some(blocks));
    let h = hart(&m, 7).unwrap().unwrap();
    assert!(h.has("sstc") && h.mmu.is_none() && h.cache_blocks.is_none());
    assert_eq!(hart(&m, 1), Ok(None));
}

#[test]
fn extensions() {
    let has = |isa, name| {
        let h = Hart {
            isa: Some(isa),
            ..Hart::default()
        };
        h.has(name)
    };
    assert!(has("rv64imafdc_zicbom", "d") && has("RV64IMAFDC", "c"));
    assert!(!has("rv64imac_zicbom_svade", "d") && !has("rv64imac_zvkb", "v"));
    assert!(has("rv64gc", "f") && !has("rv64gc", "h"));
    assert!(has("rv64gczicbom_sstc", "zicbom") && !has("rv64gczicbom_sstc", "z"));
    assert!(!has("rv64gc_zicbomx", "zicbom") && !has("rv32gc", "c"));
    assert!(!Hart::default().has("i"));
}

#[test]
fn bad_nodes_are_errors() {
    let bad = Err(Error::Malformed("RHCT node"));
    // A length of zero on the way to the hart.
    let mut b = body();
    b[22] = 0;
    b[23] = 0;
    assert_eq!(hart(&one(*b"RHCT", 1, &b), 7), bad);
    // More nodes than there are.
    let mut b = body();
    b[12] = 9;
    assert_eq!(hart(&one(*b"RHCT", 1, &b), 3), bad);
    // The hart names a node past the table's end.
    let mut b = body();
    let last = b.len() - 4;
    b[last] = 0xff;
    b[last + 1] = 0xff;
    assert!(hart(&one(*b"RHCT", 1, &b), 7).is_err());
    let m = one(*b"RHCT", 1, &[0; 19]);
    assert!(parse(&Sdt::read(&&m, 0).unwrap()).is_err());
}
