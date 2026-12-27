// SPDX-License-Identifier: BSD-2-Clause
//! A UEFI application from a static PIE, for the architecture Rust has no
//! UEFI target for (riscv64).
//!
//! The PIE is linked at 0 with a page before its first segment
//! (`boot/loader-efi/riscv64.ld`). Each loadable segment becomes a section at
//! its own address, and each relative relocation, its addend written in
//! place, a base relocation, which the firmware applies when it has loaded
//! the image elsewhere.
//!
//! Reference: Microsoft's PE Format; the UEFI specification, 2.1.1.

use std::collections::BTreeMap;

use elf::{Elf, FileType, Machine, Relocation, SegmentKind};

use crate::util::Result;

const PAGE: u32 = 4096;
/// `IMAGE_FILE_MACHINE_RISCV64`.
const MACHINE_RISCV64: u16 = 0x5064;
/// `IMAGE_FILE_EXECUTABLE_IMAGE`, `IMAGE_FILE_LARGE_ADDRESS_AWARE`.
const CHARACTERISTICS: u16 = 0x0022;
/// `IMAGE_SUBSYSTEM_EFI_APPLICATION`.
const EFI_APPLICATION: u16 = 10;
/// `DYNAMIC_BASE`, `NX_COMPAT`.
const DLL_CHARACTERISTICS: u16 = 0x0140;
/// `IMAGE_REL_BASED_DIR64`.
const DIR64: u16 = 10;
const CODE: u32 = 0x20;
const DATA: u32 = 0x40;
const DISCARDABLE: u32 = 0x0200_0000;
const EXECUTE: u32 = 0x2000_0000;
const READ: u32 = 0x4000_0000;
const WRITE: u32 = 0x8000_0000;
/// The size of the optional header with its 16 data directories.
const OPTIONAL: u16 = 112 + 16 * 8;
const PE_AT: usize = 0x40;

struct Section {
    name: &'static str,
    address: u32,
    /// Its size in memory; `data` may be shorter.
    size: u32,
    data: Vec<u8>,
    flags: u32,
}

/// The UEFI application of `pie`, the bytes of a static PIE.
pub(crate) fn from_pie(pie: &[u8]) -> Result<Vec<u8>> {
    let bad = |e: elf::Error| format!("the loader's ELF file: {e:?}");
    let elf = Elf::parse(pie).map_err(bad)?;
    if elf.machine != Machine::Riscv64 || elf.file_type != FileType::Shared {
        return Err("the loader is not a position-independent riscv64 image".into());
    }
    let mut sections = Vec::new();
    for s in elf.segments() {
        let s = s.map_err(bad)?;
        if s.kind != SegmentKind::Load {
            continue;
        }
        let (name, flags) = match (s.perms.write, s.perms.exec) {
            (false, true) => (".text", CODE | EXECUTE | READ),
            (false, false) => (".rdata", DATA | READ),
            (true, false) => (".data", DATA | READ | WRITE),
            (true, true) => return Err("a writable and executable segment".into()),
        };
        let address = u32::try_from(s.vaddr)?;
        if address < PAGE || !address.is_multiple_of(PAGE) {
            return Err(format!("a segment at {address:#x}").into());
        }
        sections.push(Section {
            name,
            address,
            size: u32::try_from(s.mem_size)?,
            data: elf.segment_data(&s).map_err(bad)?.to_vec(),
            flags,
        });
    }
    let mut pages: BTreeMap<u32, Vec<u16>> = BTreeMap::new();
    for r in elf.relocations().map_err(bad)?.iter() {
        let (offset, addend) = match r {
            Relocation::None => continue,
            Relocation::Relative { offset, addend } => (u32::try_from(offset)?, addend),
            other => return Err(format!("the loader has the relocation {other:?}").into()),
        };
        let s = sections
            .iter_mut()
            .find(|s| (s.address..s.address + s.size).contains(&offset))
            .ok_or("a relocation outside the loader")?;
        let at = (offset - s.address) as usize;
        if s.data.len() < at + 8 {
            s.data.resize(at + 8, 0);
        }
        s.data[at..at + 8].copy_from_slice(&addend.to_le_bytes());
        pages
            .entry(offset & !(PAGE - 1))
            .or_default()
            .push(DIR64 << 12 | (offset % PAGE) as u16);
    }
    let mut reloc = Vec::new();
    for (page, mut entries) in pages {
        // A block is a multiple of 4 bytes: an entry of type 0 pads it.
        if entries.len() % 2 == 1 {
            entries.push(0);
        }
        reloc.extend(page.to_le_bytes());
        reloc.extend((8 + 2 * u32::try_from(entries.len())?).to_le_bytes());
        entries.iter().for_each(|e| reloc.extend(e.to_le_bytes()));
    }
    let end = sections
        .iter()
        .map(|s| s.address + s.size)
        .max()
        .ok_or("the loader is empty")?;
    let reloc_at = end.next_multiple_of(PAGE);
    let reloc_len = u32::try_from(reloc.len())?;
    sections.push(Section {
        name: ".reloc",
        address: reloc_at,
        size: reloc_len,
        data: reloc,
        flags: DATA | READ | DISCARDABLE,
    });
    image(&sections, u32::try_from(elf.entry)?, (reloc_at, reloc_len))
}

/// The file: headers in the first page, then each section's data at a page.
fn image(sections: &[Section], entry: u32, reloc: (u32, u32)) -> Result<Vec<u8>> {
    let sum = |flag: u32| {
        sections
            .iter()
            .filter(|s| s.flags & flag != 0)
            .map(|s| s.size.next_multiple_of(PAGE))
            .sum::<u32>()
    };
    let last = sections.last().ok_or("no sections")?;
    let mut out = vec![0u8; PE_AT];
    out[..2].copy_from_slice(b"MZ");
    out[0x3c..0x40].copy_from_slice(&u32::try_from(PE_AT)?.to_le_bytes());
    out.extend(b"PE\0\0");
    // The COFF header.
    out.extend(MACHINE_RISCV64.to_le_bytes());
    out.extend(u16::try_from(sections.len())?.to_le_bytes());
    out.extend([0; 12]);
    out.extend(OPTIONAL.to_le_bytes());
    out.extend(CHARACTERISTICS.to_le_bytes());
    // The optional header (PE32+).
    let optional = out.len();
    out.extend(0x20bu16.to_le_bytes());
    out.extend([0; 2]);
    for v in [sum(CODE), sum(DATA), 0, entry, sections[0].address] {
        out.extend(v.to_le_bytes());
    }
    // The image's base, 0: it goes anywhere.
    out.extend(0u64.to_le_bytes());
    out.extend(PAGE.to_le_bytes());
    out.extend(PAGE.to_le_bytes());
    out.extend([0; 16]);
    out.extend(
        (last.address + last.size)
            .next_multiple_of(PAGE)
            .to_le_bytes(),
    );
    out.extend(PAGE.to_le_bytes());
    out.extend([0; 4]);
    out.extend(EFI_APPLICATION.to_le_bytes());
    out.extend(DLL_CHARACTERISTICS.to_le_bytes());
    // Stack and heap sizes and the loader flags mean nothing here.
    out.extend([0; 36]);
    out.extend(16u32.to_le_bytes());
    for i in 0..16 {
        let (at, len) = if i == 5 { reloc } else { (0, 0) };
        out.extend(at.to_le_bytes());
        out.extend(len.to_le_bytes());
    }
    assert_eq!(out.len() - optional, usize::from(OPTIONAL));
    let mut file_at = PAGE;
    for s in sections {
        let raw = u32::try_from(s.data.len())?.next_multiple_of(PAGE);
        let mut name = [0u8; 8];
        name[..s.name.len()].copy_from_slice(s.name.as_bytes());
        out.extend(name);
        for v in [s.size, s.address, raw, file_at] {
            out.extend(v.to_le_bytes());
        }
        out.extend([0; 12]);
        out.extend(s.flags.to_le_bytes());
        file_at += raw;
    }
    if out.len() > PAGE as usize {
        return Err("the headers do not fit their page".into());
    }
    for s in sections {
        out.resize(out.len().next_multiple_of(PAGE as usize), 0);
        out.extend(&s.data);
    }
    out.resize(out.len().next_multiple_of(PAGE as usize), 0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_say_where_things_are() {
        let sections = [
            Section {
                name: ".text",
                address: 0x1000,
                size: 0x1800,
                data: vec![1; 0x1800],
                flags: CODE | EXECUTE | READ,
            },
            Section {
                name: ".data",
                address: 0x3000,
                size: 0x5000,
                data: vec![2; 8],
                flags: DATA | READ | WRITE,
            },
        ];
        let f = image(&sections, 0x1010, (0, 0)).unwrap();
        let u32_at = |at: usize| u32::from_le_bytes(f[at..at + 4].try_into().unwrap());
        assert_eq!(&f[..2], b"MZ");
        assert_eq!(&f[PE_AT..PE_AT + 6], b"PE\0\0\x64\x50");
        let optional = PE_AT + 24;
        assert_eq!(u32_at(optional + 16), 0x1010);
        // The image's and the headers' sizes.
        assert_eq!(
            (u32_at(optional + 56), u32_at(optional + 60)),
            (0x8000, 0x1000)
        );
        assert_eq!(f[optional + 68..optional + 70], [10, 0]);
        let table = optional + usize::from(OPTIONAL);
        assert_eq!(&f[table..table + 5], b".text");
        assert_eq!(u32_at(table + 20), 0x1000);
        let data = table + 40;
        assert_eq!(
            [8, 12, 16, 20].map(|o| u32_at(data + o)),
            [0x5000, 0x3000, 0x1000, 0x3000]
        );
        assert_eq!((f[0x1000], f[0x3000], f[0x3008]), (1, 2, 0));
        assert_eq!(f.len(), 0x4000);
    }
}
