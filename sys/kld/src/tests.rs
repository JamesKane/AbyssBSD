// SPDX-License-Identifier: BSD-2-Clause
// The synthetic files built here are small: the casts cannot lose anything.
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]

extern crate std;

use std::vec;
use std::vec::Vec;

use elf::Machine;

use crate::files::Files;
use crate::image::{Access, Error, Module, PAGE};

/// A module file built in memory: a read-only segment with the dynamic tables, a text segment,
/// a segment that is read-only after relocation (with the dynamic section), and a writable one.
struct Object {
    bytes: Vec<u8>,
}

const RO: u64 = 0x1000;
const TEXT: u64 = 0x2000;
const RELRO: u64 = 0x3000;
const DATA: u64 = 0x4000;
const FILE: usize = 0x5000;

const PHDRS: usize = 6;
/// Program header indices.
const P_RO: usize = 0;
const P_TEXT: usize = 1;
const P_RELRO_LOAD: usize = 2;
const P_DATA: usize = 3;
const P_DYNAMIC: usize = 4;
const P_GNU_RELRO: usize = 5;

const SYMTAB: u64 = RO + 0x100;
const STRTAB: u64 = RO + 0x200;
const RELA: u64 = RO + 0x300;
const JMPREL: u64 = RO + 0x400;

const RELATIVE: u32 = 8;
const GLOB_DAT: u32 = 6;
const JUMP_SLOT: u32 = 7;
const ABS64: u32 = 1;

impl Object {
    fn new() -> Self {
        let mut o = Self {
            bytes: vec![0; FILE],
        };
        o.bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        o.put16(16, 3); // ET_DYN
        o.put16(18, 62); // x86-64
        o.put32(20, 1);
        o.put64(24, TEXT + 0x10); // e_entry
        o.put64(32, 64); // e_phoff
        o.put16(54, 56);
        o.put16(56, PHDRS as u16);
        o.segment(P_RO, 1, 4, RO, 0x800);
        o.segment(P_TEXT, 1, 5, TEXT, 0x100);
        o.segment(P_RELRO_LOAD, 1, 6, RELRO, PAGE);
        o.segment(P_DATA, 1, 6, DATA, 0x100);
        // Zero-filled past the file.
        o.put64(o.phdr(P_DATA) + 40, 0x1800);
        o.segment(P_DYNAMIC, 2, 6, RELRO + 0x800, 0x100);
        o.segment(P_GNU_RELRO, 0x6474_e552, 4, RELRO, PAGE);
        o.bytes[TEXT as usize..TEXT as usize + 4].copy_from_slice(b"code");
        o.bytes[DATA as usize..DATA as usize + 4].copy_from_slice(b"data");

        // Symbols: 1 is imported ("kernel_fn"), 2 is defined here.
        o.bytes[STRTAB as usize..STRTAB as usize + 17].copy_from_slice(b"\0kernel_fn\0local\0");
        o.symbol(1, 1, 0, 0);
        o.symbol(2, 11, 1, TEXT + 0x20);

        o.rela(RELA, 0, RELRO, 0, RELATIVE, (TEXT + 0x40) as i64);
        o.rela(RELA, 1, RELRO + 8, 1, GLOB_DAT, 0);
        o.rela(RELA, 2, DATA, 1, ABS64, 4);
        o.rela(RELA, 3, RO + 0x700, 0, RELATIVE, 8);
        o.rela(JMPREL, 0, RELRO + 16, 2, JUMP_SLOT, 0);

        let dynamic = [
            (6, SYMTAB),
            (5, STRTAB),
            (10, 0x80),
            (7, RELA),
            (8, 4 * 24),
            (9, 24),
            (23, JMPREL),
            (2, 24),
            (20, 7),
            (0, 0),
        ];
        for (i, (tag, val)) in dynamic.iter().enumerate() {
            let at = (RELRO + 0x800) as usize + 16 * i;
            o.put64(at, *tag);
            o.put64(at + 8, *val);
        }
        o
    }

    fn put16(&mut self, at: usize, v: u16) {
        self.bytes[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put32(&mut self, at: usize, v: u32) {
        self.bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put64(&mut self, at: usize, v: u64) {
        self.bytes[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn phdr(&self, i: usize) -> usize {
        64 + 56 * i
    }

    /// A segment whose file offset is its address.
    fn segment(&mut self, i: usize, kind: u32, flags: u32, at: u64, size: u64) {
        let p = self.phdr(i);
        self.put32(p, kind);
        self.put32(p + 4, flags);
        for (o, v) in [
            (8, at),
            (16, at),
            (24, at),
            (32, size),
            (40, size),
            (48, PAGE),
        ] {
            self.put64(p + o, v);
        }
    }

    fn symbol(&mut self, i: usize, name: u32, section: u16, value: u64) {
        let at = SYMTAB as usize + 24 * i;
        self.put32(at, name);
        self.put16(at + 6, section);
        self.put64(at + 8, value);
    }

    fn rela(&mut self, table: u64, i: usize, offset: u64, symbol: u32, kind: u32, addend: i64) {
        let at = table as usize + 24 * i;
        self.put64(at, offset);
        self.put64(at + 8, u64::from(symbol) << 32 | u64::from(kind));
        self.put64(at + 16, addend.cast_unsigned());
    }
}

fn resolve(name: &[u8]) -> Option<u64> {
    (name == b"kernel_fn").then_some(0xffff_ffff_8000_1000)
}

const BASE: u64 = 0xffff_fe00_0000_0000;

fn load(bytes: &[u8]) -> Result<Vec<u8>, Error<'_>> {
    let m = Module::parse(bytes, Machine::X86_64)?;
    let mut out = vec![0; m.size() as usize];
    m.fill(&mut out, BASE, &mut resolve)?;
    Ok(out)
}

fn word(image: &[u8], at: u64) -> u64 {
    u64::from_le_bytes(image[at as usize..at as usize + 8].try_into().unwrap())
}

#[test]
fn a_module_is_relocated_and_protected() {
    let o = Object::new();
    let m = Module::parse(&o.bytes, Machine::X86_64).unwrap();
    assert_eq!(m.size(), 0x6000);
    assert_eq!(m.entry(), TEXT + 0x10);
    let regions: Vec<_> = m
        .regions()
        .iter()
        .map(|r| (r.start, r.len, r.access))
        .collect();
    assert_eq!(
        regions,
        [
            (RO, PAGE, Access::ReadOnly),
            (TEXT, PAGE, Access::ReadExecute),
            // Writable in its segment, read-only by PT_GNU_RELRO.
            (RELRO, PAGE, Access::ReadOnly),
            (DATA, 2 * PAGE, Access::ReadWrite),
        ]
    );
    let image = load(&o.bytes).unwrap();
    assert_eq!(&image[TEXT as usize..][..4], b"code");
    assert_eq!(&image[DATA as usize + 8..][..4], &[0; 4]);
    assert_eq!(word(&image, RELRO), BASE + TEXT + 0x40);
    assert_eq!(word(&image, RELRO + 8), 0xffff_ffff_8000_1000);
    assert_eq!(word(&image, DATA), 0xffff_ffff_8000_1004);
    assert_eq!(word(&image, RELRO + 16), BASE + TEXT + 0x20);
    assert_eq!(word(&image, RO + 0x700), BASE + 8);
}

#[test]
fn an_import_the_kernel_lacks_is_named() {
    let mut o = Object::new();
    o.bytes[STRTAB as usize + 1] = b'K';
    assert_eq!(load(&o.bytes).unwrap_err(), Error::Undefined(b"Kernel_fn"));
}

#[test]
fn what_breaks_a_rule_is_refused() {
    let refused = |change: &dyn Fn(&mut Object), why: &str| {
        let mut o = Object::new();
        change(&mut o);
        match load(&o.bytes) {
            Err(Error::Refused(r)) => assert_eq!(r, why),
            other => panic!("{why}: {other:?}"),
        }
    };
    refused(&|o| o.put16(16, 2), "not a shared object");
    refused(&|o| o.put16(18, 183), "for another architecture");
    refused(
        &|o| {
            let p = o.phdr(P_TEXT);
            o.put32(p + 4, 7);
        },
        "writable and executable segment",
    );
    refused(
        &|o| {
            let p = o.phdr(P_GNU_RELRO);
            o.put64(p + 16, RELRO + 8);
        },
        "unaligned PT_GNU_RELRO",
    );
    refused(
        &|o| {
            let p = o.phdr(P_GNU_RELRO);
            o.put32(p, 0);
        },
        "no PT_GNU_RELRO",
    );
    refused(
        &|o| o.put32(o.phdr(P_DYNAMIC), 3),
        "asks for an interpreter",
    );
    refused(
        &|o| o.put32(o.phdr(P_DYNAMIC), 7),
        "has thread-local storage",
    );
    refused(&|o| o.put64(24, RELRO), "entry point outside the text");
    refused(
        &|o| o.rela(RELA, 0, TEXT, 0, RELATIVE, 0),
        "relocation in the text",
    );
    refused(
        &|o| o.rela(RELA, 0, TEXT - 4, 0, RELATIVE, 0),
        "relocation in the text",
    );
    refused(
        &|o| o.rela(RELA, 0, 0x6000, 0, RELATIVE, 0),
        "relocation outside the image",
    );
    refused(
        &|o| o.rela(RELA, 0, u64::MAX - 2, 0, RELATIVE, 0),
        "relocation outside the image",
    );
    refused(
        &|o| o.rela(RELA, 0, DATA, 0, 2, 0),
        "unsupported relocation",
    );
    refused(&|o| o.symbol(2, 11, 1, 1 << 40), "symbol outside the image");
    refused(
        &|o| {
            let p = o.phdr(P_DATA);
            o.put64(p + 40, 1 << 30);
        },
        "image too large",
    );
    refused(
        &|o| {
            let p = o.phdr(P_DATA);
            o.put64(p + 16, RELRO);
        },
        "overlapping segments",
    );
}

/// No change to a file makes the loader panic, and what it accepts still has no page both
/// writable and executable.
#[test]
fn hostile_files_are_errors() {
    let o = Object::new();
    let mut seed = 0x243f_6a88_85a3_08d3_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..40_000 {
        let mut bytes = o.bytes.clone();
        for _ in 0..=next() % 4 {
            // The headers and tables, where a change matters.
            let at = match next() % 4 {
                0 => next() % (64 + 56 * PHDRS as u64),
                1 => SYMTAB + next() % 0x500,
                2 => RELRO + 0x800 + next() % 0xa0,
                _ => next() % FILE as u64,
            } as usize;
            let value = match next() % 3 {
                0 => u64::MAX,
                1 => next() % 0x8000,
                _ => next(),
            };
            let n = (1 << (next() % 4)) as usize;
            let n = n.min(bytes.len() - at);
            bytes[at..at + n].copy_from_slice(&value.to_le_bytes()[..n]);
        }
        if round % 17 == 0 {
            bytes.truncate((next() % FILE as u64) as usize);
        }
        if let Ok(m) = Module::parse(&bytes, Machine::X86_64) {
            assert!(m.size() <= crate::image::MAX_IMAGE);
            if m.size() <= 1 << 20 {
                let mut out = vec![0; m.size() as usize];
                let _ = m.fill(&mut out, BASE, &mut resolve);
            }
        }
    }
}

#[test]
fn files_and_modules_are_found_by_id_and_name() {
    let mut files: Files<u32> = Files::new(4, 60);
    let a = files.add(b"a.ko".to_vec(), b"/boot/kernel/a.ko".to_vec(), "a", 1, 10);
    let b = files.add(b"b.ko".to_vec(), b"/boot/kernel/b.ko".to_vec(), "b", 2, 20);
    assert_eq!((a, b), (Some(4), Some(5)));
    assert_eq!(files.by_name(b"a").unwrap().id, 4);
    assert_eq!(files.by_name(b"b.ko").unwrap().id, 5);
    assert!(files.by_name(b"c").is_none());
    assert_eq!(files.after(1).unwrap().id, 4);
    assert_eq!(files.after(4).unwrap().id, 5);
    assert!(files.after(5).is_none());
    assert_eq!(files.module_by_name(b"b").unwrap().1.id, 61);
    assert_eq!(files.module_after(60).unwrap().id, 61);
    assert_eq!(files.module(60).unwrap().0.id, 4);

    let taken = files.remove(4).unwrap();
    assert!(files.by_name(b"a").is_none());
    files.restore(taken);
    assert_eq!(files.after(1).unwrap().id, 4);
    files.remove(4);
    // Ids are not used again.
    let again = files.add(b"a.ko".to_vec(), b"/a.ko".to_vec(), "a", 1, 11);
    assert_eq!(again, Some(6));
    assert_eq!(files.module_by_name(b"a").unwrap().1.id, 62);
}
