// SPDX-License-Identifier: BSD-2-Clause
//! The interface's layouts against the request codes Mesa uses, and the address space.

use crate::space::{Space, Taken};
use crate::uapi::{self as u, Cmd, Invalid, SyncObj};

/// The request codes of 04 §2 give each argument's size, but for the submission's, whose
/// structure in the header is 72 bytes.
#[test]
fn argument_sizes_are_the_request_codes() {
    let size = |code: u32| (code >> 16 & 0x3FFF) as usize;
    assert_eq!(size(0xc018_6440), u::PARAM_SIZE);
    assert_eq!(size(0xc010_6442), u::GEM_NEW_SIZE);
    assert_eq!(size(0xc018_6443), u::GEM_INFO_SIZE);
    assert_eq!(size(0x4018_6444), u::CPU_PREP_SIZE);
    assert_eq!(size(0x4020_6447), u::WAIT_FENCE_SIZE);
    assert_eq!(size(0xc00c_6448), u::MADVISE_SIZE);
    assert_eq!(size(0xc00c_644a), u::QUEUE_SIZE);
    assert_eq!(size(0x4018_644c), u::QUEUE_QUERY_SIZE);
    assert_eq!(u::SUBMIT_SIZE, 4 * 4 + 2 * 8 + 2 * 4 + 2 * 8 + 4 * 4);
}

#[test]
fn what_mesa_needs_to_know_the_chip() {
    assert_eq!(u::constant(u::PARAM_CHIP_ID), Some(0xffff_0609_0000));
    assert_eq!(u::constant(u::PARAM_GMEM_SIZE), Some(0x40_0000));
    assert_eq!(u::constant(u::PARAM_VA_START), Some(0x1_0000_0000));
    assert_eq!(u::constant(u::PARAM_VA_SIZE), Some(0xffff_0000_0000));
    assert_eq!(
        u::constant(u::PARAM_UCHE_TRAP_BASE),
        Some(0x1_ffff_ffff_f000)
    );
    assert_eq!(u::constant(u::PARAM_TIMESTAMP), None);
    assert_eq!(u::constant(u::PARAM_EN_VM_BIND), None);
    assert_eq!(u::constant(0x99), None);
}

fn cmd(kind: u32, bo: u32, offset: u32, size: u32, relocs: u32) -> [u8; 32] {
    let mut b = [0; 32];
    for (at, v) in [(0, kind), (4, bo), (8, offset), (12, size), (20, relocs)] {
        u::put_u32(&mut b, at, v);
    }
    b
}

#[test]
fn commands_are_whole_words_of_the_submissions_buffers() {
    let ok = Cmd::parse(&cmd(1, 2, 0x100, 0x40, 0), 3).unwrap();
    assert_eq!(
        (ok.restore, ok.bo, ok.offset, ok.words),
        (false, 2, 0x100, 16)
    );
    assert!(Cmd::parse(&cmd(3, 0, 0, 4, 0), 1).unwrap().restore);
    for bad in [
        cmd(2, 0, 0, 4, 0),
        cmd(1, 3, 0, 4, 0),
        cmd(1, 0, 2, 4, 0),
        cmd(1, 0, 0, 6, 0),
        cmd(1, 0, 0, 0, 0),
        cmd(1, 0, 0, 4, 1),
        cmd(1, 0, 0, 0x40_0000, 0),
    ] {
        assert_eq!(Cmd::parse(&bad, 3), Err(Invalid));
    }
    // A field beyond a short argument reads as 0.
    assert_eq!(u::u32_at(&[1, 2], 0), 0);
    assert_eq!(u::u64_at(&[0xFF; 6], 0), 0xFFFF_FFFF);
}

#[test]
fn sync_objects() {
    let mut b = [0; 16];
    u::put_u32(&mut b, 0, 7);
    u::put_u32(&mut b, 4, 1);
    u::put_u64(&mut b, 8, 42);
    let s = SyncObj::parse(&b).unwrap();
    assert_eq!((s.handle, s.reset, s.point), (7, true, 42));
    u::put_u32(&mut b, 4, 2);
    assert_eq!(SyncObj::parse(&b), Err(Invalid));
}

#[test]
fn a_space_keeps_spans_apart() {
    let mut s = Space::new(u::VA_START, 0x10_0000);
    let base = u::VA_START;
    assert_eq!(s.allocate(0x2000), Some(base));
    assert_eq!(s.allocate(0x1000), Some(base + 0x2000));
    // A program's own choice, and the gap before it.
    assert_eq!(s.reserve(base + 0x5000, 0x3000), Ok(()));
    assert_eq!(s.allocate(0x3000), Some(base + 0x8000));
    assert_eq!(s.allocate(0x2000), Some(base + 0x3000));
    for (at, len) in [
        (base + 0x4000, 0x2000),
        (base + 0x7000, 0x1000),
        (base + 0x6000, 0x1000),
        (base, 0x1000),
        (base - 0x1000, 0x1000),
        (base + 0xF_F000, 0x2000),
        (base + 0x800, 0x1000),
        (base + 0xC000, 0),
        (u64::MAX - 0xFFF, 0x1000),
    ] {
        assert_eq!(s.reserve(at, len), Err(Taken), "{at:#x}+{len:#x}");
    }
    assert_eq!(s.release(base + 0x5000), Some(0x3000));
    assert_eq!(s.release(base + 0x5000), None);
    assert_eq!(s.reserve(base + 0x6000, 0x1000), Ok(()));
    assert_eq!(s.spans().count(), 5);
    // Full: nothing is found, and nothing is placed outside.
    let mut small = Space::new(base, 0x2000);
    assert_eq!(small.allocate(0x2000), Some(base));
    assert_eq!(small.allocate(0x1000), None);
    assert_eq!(small.allocate(0x800), None);
}
