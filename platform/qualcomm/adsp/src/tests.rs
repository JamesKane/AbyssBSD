// SPDX-License-Identifier: BSD-2-Clause
//! Images made here, with the layout of the Radxa Dragon Q8B's.

use std::cell::RefCell;
use std::vec;
use std::vec::Vec;

use qcom_scm::image::{Bad, Memory, load, parse};

const HASHES: u32 = 2 << 24;
const HEADERS: u32 = 7 << 24;
const RELOCATABLE: u32 = 1 << 27;
const ROOM: u64 = 0x10000;
const BYTES: usize = 0x10000;

/// Kind, offset, address, bytes in the file, bytes in memory, flags.
type Row = [u32; 6];

const ROWS: [Row; 5] = [
    [0, 0, 0, 52 + 5 * 32, 0, HEADERS],
    [0, 0x200, 0x88a0_0000, 0x40, 0x1000, HASHES],
    [1, 0x300, 0x86a0_0000, 0x21, 0x1000, RELOCATABLE | 5],
    // Not aligned, and with bytes to clear.
    [1, 0x340, 0x86a0_2003, 0x1d, 0x30, RELOCATABLE | 6],
    // Nothing in the file.
    [1, 0x1000, 0x86a0_4000, 0, 0x801, RELOCATABLE | 7],
];

fn file(rows: &[Row]) -> Vec<u8> {
    let mut f = vec![0u8; 0x400];
    for (i, b) in f.iter_mut().enumerate().skip(0x200) {
        *b = i.to_le_bytes()[0] | 1;
    }
    f[..6].copy_from_slice(b"\x7fELF\x01\x01");
    f[28..32].copy_from_slice(&52u32.to_le_bytes());
    f[42..44].copy_from_slice(&32u16.to_le_bytes());
    f[44..46].copy_from_slice(&u16::try_from(rows.len()).unwrap().to_le_bytes());
    for (n, r) in rows.iter().enumerate() {
        let [kind, offset, address, size, memory, flags] = *r;
        for (k, v) in [kind, offset, address, address, size, memory, flags, 0]
            .into_iter()
            .enumerate()
        {
            let at = 52 + n * 32 + k * 4;
            f[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    f
}

struct Ram(RefCell<Vec<u8>>);

impl Memory for Ram {
    fn write8(&self, at: usize, v: u8) {
        self.0.borrow_mut()[at] = v;
    }
    fn write64(&self, at: usize, v: u64) {
        assert_eq!(at % 8, 0);
        self.0.borrow_mut()[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
}

#[test]
fn an_image_is_loaded_to_the_start_of_its_memory() {
    let f = file(&ROWS);
    let image = parse(&f, ROOM).unwrap();
    assert_eq!(image.metadata, [&f[..52 + 5 * 32], &f[0x200..0x240]]);
    assert_eq!(image.len, 0x5000);

    let ram = Ram(RefCell::new(vec![0xee; BYTES]));
    load(&image, &ram);
    let mut want = vec![0xee; BYTES];
    want[..0x1000].fill(0);
    want[..0x21].copy_from_slice(&f[0x300..0x321]);
    want[0x2003..0x2033].fill(0);
    want[0x2003..0x2020].copy_from_slice(&f[0x340..0x35d]);
    want[0x4000..0x4801].fill(0);
    assert!(*ram.0.borrow() == want);
}

#[test]
fn an_image_that_just_fits() {
    let f = file(&ROWS);
    assert!(parse(&f, 0x5000).is_ok());
    assert_eq!(parse(&f, 0x4fff), Err(Bad("larger than its memory")));
}

/// Each defect is found, whichever number it is in.
#[test]
fn damaged_images() {
    let with = |row: usize, column: usize, v: u32| {
        let mut rows = ROWS;
        rows[row][column] = v;
        parse(&file(&rows), ROOM).map(|_| ()).unwrap_err().0
    };
    assert_eq!(with(0, 0, 1), "no segment for the headers");
    assert_eq!(with(0, 1, 4), "no segment for the headers");
    assert_eq!(with(0, 3, u32::MAX), "metadata beyond the file");
    assert_eq!(with(1, 5, 0), "no hashes");
    assert_eq!(with(1, 1, u32::MAX), "metadata beyond the file");
    assert_eq!(with(1, 3, 0x201), "metadata beyond the file");
    assert_eq!(with(2, 1, 0x3f0), "segment beyond the file");
    assert_eq!(with(2, 2, 0), "larger than its memory");
    assert_eq!(with(2, 3, 0x1001), "segment beyond the file");
    assert_eq!(with(3, 4, 0x1c), "segment smaller than its bytes");
    assert_eq!(with(3, 4, u32::MAX), "larger than its memory");
    assert_eq!(with(3, 5, 6), "not relocatable");
    assert_eq!(with(4, 2, u32::MAX), "larger than its memory");

    let none: Vec<Row> = ROWS[..2].to_vec();
    assert_eq!(parse(&file(&none), ROOM), Err(Bad("nothing to load")));
    assert_eq!(parse(&file(&[]), ROOM), Err(Bad("no program headers")));
}

/// A file cut short anywhere, or with any one byte of its headers changed, is refused or still
/// stays inside its memory.
#[test]
fn no_file_reaches_beyond_its_memory() {
    let whole = file(&ROWS);
    let check = |f: &[u8]| {
        if let Ok(image) = parse(f, ROOM) {
            // Panics on a write outside.
            load(&image, &Ram(RefCell::new(vec![0; BYTES])));
            assert!(image.len <= ROOM);
        }
    };
    for n in 0..whole.len() {
        check(&whole[..n]);
    }
    for at in 0..52 + 5 * 32 {
        for v in [0, 1, 0x7f, 0x80, 0xff] {
            let mut f = whole.clone();
            f[at] = v;
            check(&f);
        }
    }
}

/// The board's own image, where it has been fetched (`QCADSP_IMAGE` names it): it is Qualcomm's,
/// and not in the repository.
#[test]
fn the_boards_image() {
    let Some(path) = std::env::var_os("QCADSP_IMAGE") else {
        return;
    };
    let f = std::fs::read(path).unwrap();
    let image = parse(&f, 0x200_0000).unwrap();
    assert_eq!(image.segments.len(), 24);
    assert_eq!(image.len, 0x200_0000);
    assert_eq!(image.metadata.map(<[u8]>::len), [0x374, 0x1df0]);
    let ram = Ram(RefCell::new(vec![0xee; 0x200_0000]));
    load(&image, &ram);
    assert_eq!(ram.0.borrow()[..4], [0x0e, 0xc0, 0x00, 0x58]);
}
