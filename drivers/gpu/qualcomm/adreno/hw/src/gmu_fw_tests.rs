// SPDX-License-Identifier: BSD-2-Clause
//! Images made up to the specification's layout.

#![allow(clippy::cast_possible_truncation)] // Test data is small.

use std::vec::Vec;

use crate::gmu_fw::{Block, Buffer, Error, Target, Version, blocks, fixed_buffer};

fn block(addr: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&addr.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(data);
    out
}

#[test]
fn blocks_go_to_the_memory_their_address_is_in() {
    let mut image = block(0, &[1, 2, 3, 4]);
    image.extend(block(0x1000, &[]));
    image.extend(block(0x3FFC, &[5; 4]));
    image.extend(block(0x1000_4010, &[6; 8]));
    image.extend(block(0x4000, &[7; 4]));
    image.extend(block(0x6040_0000, &[8; 4]));
    let got: Vec<_> = blocks(&image).map(Result::unwrap).collect();
    assert_eq!(
        got,
        [
            Block {
                target: Target::Itcm(0),
                data: &[1, 2, 3, 4]
            },
            Block {
                target: Target::Itcm(0x3FFC),
                data: &[5; 4]
            },
            Block {
                target: Target::Dtcm(0x10),
                data: &[6; 8]
            },
            Block {
                target: Target::Memory(0x4000),
                data: &[7; 4]
            },
            Block {
                target: Target::Memory(0x6040_0000),
                data: &[8; 4]
            },
        ]
    );
}

#[test]
fn a_malformed_image_ends_with_one_error() {
    // Contents past the end.
    let mut image = block(0, &[0; 8]);
    image.truncate(20);
    let got: Vec<_> = blocks(&image).collect();
    assert_eq!(got, [Err(Error::Truncated(0))]);
    // Half a header after a good block.
    let mut image = block(0, &[0; 4]);
    image.extend_from_slice(&[0; 5]);
    let got: Vec<_> = blocks(&image).collect();
    assert_eq!(got.len(), 2);
    assert_eq!(got[1], Err(Error::Truncated(20)));
    // Not whole words.
    let image = block(0, &[0; 3]);
    let got: Vec<_> = blocks(&image).collect();
    assert_eq!(got, [Err(Error::Unaligned(0))]);
    // Which host memory may be.
    let image = block(0x4000, &[0; 3]);
    assert!(blocks(&image).all(|b| b.is_ok()));
    // Out of the end of the instruction memory.
    let image = block(0x3FFC, &[0; 8]);
    let got: Vec<_> = blocks(&image).collect();
    assert_eq!(got, [Err(Error::Overrun(0))]);
    // A length of all ones.
    let mut image = block(0, &[]);
    image[4..8].copy_from_slice(&[0xFC, 0xFF, 0xFF, 0xFF]);
    let got: Vec<_> = blocks(&image).collect();
    assert_eq!(got, [Err(Error::Truncated(0))]);
}

#[test]
fn the_fixed_buffers_take_only_what_fits() {
    assert_eq!(fixed_buffer(0x4000, 4), Some((Buffer::Icache, 0)));
    assert_eq!(
        fixed_buffer(0x00FF_FFFC, 4),
        Some((Buffer::Icache, 0xFF_BFFC))
    );
    assert_eq!(fixed_buffer(0x00FF_FFFC, 8), None);
    assert_eq!(fixed_buffer(0x6000_0010, 16), Some((Buffer::Dummy, 0x10)));
    assert_eq!(fixed_buffer(0x6000_1FFC, 8), None);
    // Nothing is loaded into the third buffer.
    assert_eq!(fixed_buffer(0x6040_0000, 4), None);
    assert_eq!(fixed_buffer(0x2000_0000, 4), None);
}

#[test]
fn newer_firmware_reports_its_start_in_fewer_bits() {
    assert_eq!(Version(0x2001_0004).started(), (0xFFFF_FFFF, 0xBABE_FACE));
    assert_eq!(Version(0x2001_0005).started(), (0x1FF, 0x100));
    let v = Version(0x3012_0034);
    assert_eq!((v.major(), v.minor(), v.step()), (3, 0x12, 0x34));
}

/// The real image, when `ADRENO_GMU_FIRMWARE` names one (never committed: it is Qualcomm's): it
/// parses whole, and each of its blocks has somewhere to go.
#[test]
fn the_real_image_parses() {
    let Ok(path) = std::env::var("ADRENO_GMU_FIRMWARE") else {
        return;
    };
    let image = std::fs::read(path).unwrap();
    let mut total = 0;
    for b in blocks(&image) {
        let b = b.unwrap();
        let fits = match b.target {
            Target::Memory(addr) => fixed_buffer(addr, b.data.len() as u32).map(|(which, _)| which),
            _ => None,
        };
        std::println!("  {:x?}: {} bytes {fits:?}", b.target, b.data.len());
        total += b.data.len();
    }
    assert!(total > 0x1000 && total <= image.len());
}
