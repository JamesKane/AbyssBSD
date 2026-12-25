// SPDX-License-Identifier: BSD-2-Clause
//! `linker.hints`, which `devmatch(8)` reads to choose a module for a device (docs/drivers/modules.md
//! §8.2): written here from each module's records, as FreeBSD 15.1's `kldxref` writes it from
//! the same records (`usr.sbin/kldxref/kldxref.c`).

use std::collections::BTreeMap;

use elf::{Elf, Relocation};

use crate::util::Result;

/// The file's version, its first word (`sys/linker.h`).
const VERSION: i32 = 1;
const MDT_MODULE: i32 = 2;
const MDT_VERSION: i32 = 3;
const MDT_PNP_INFO: i32 = 4;
/// The section of a module's records: an array of pointers to `struct mod_metadata`.
const SECTION: &[u8] = b"set_modmetadata_set";

/// A module file's contents, read as the linker would leave them in memory.
struct Memory<'a> {
    elf: Elf<'a>,
    /// Where a relocation stores the load address plus a value: the value, by address.
    relative: BTreeMap<u64, u64>,
}

impl<'a> Memory<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        let elf = Elf::parse(bytes)?;
        let relative = elf
            .relocations()?
            .iter()
            .filter_map(|r| match r {
                Relocation::Relative { offset, addend } => Some((offset, addend.cast_unsigned())),
                _ => None,
            })
            .collect();
        Ok(Self { elf, relative })
    }

    fn bytes(&self, at: u64, len: u64) -> Result<&'a [u8]> {
        let offset = self.elf.vaddr_to_offset(at, len)?;
        Ok(self.elf.bytes(offset, len)?)
    }

    fn int(&self, at: u64) -> Result<i32> {
        Ok(i32::from_le_bytes(self.bytes(at, 4)?.try_into()?))
    }

    fn short(&self, at: u64) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(at, 2)?.try_into()?))
    }

    fn pointer(&self, at: u64) -> Result<u64> {
        match self.relative.get(&at) {
            Some(&v) => Ok(v),
            None => Ok(u64::from_le_bytes(self.bytes(at, 8)?.try_into()?)),
        }
    }

    /// The zero-terminated string at `at`.
    fn string(&self, at: u64) -> Result<Vec<u8>> {
        let mut s = Vec::new();
        for i in 0..256 {
            match self.bytes(at + i, 1)?[0] {
                0 => return Ok(s),
                c => s.push(c),
            }
        }
        Err("a string of a module's records has no end".into())
    }
}

/// One record being written: ints aligned to 4 within it, strings led by their length.
#[derive(Default)]
struct Record(Vec<u8>);

impl Record {
    fn align(&mut self) {
        self.0.resize(self.0.len().next_multiple_of(4), 0);
    }

    fn int(&mut self, v: i32) {
        self.align();
        self.0.extend(v.to_le_bytes());
    }

    fn string(&mut self, s: &[u8]) -> Result<()> {
        self.0.push(u8::try_from(s.len())?);
        self.0.extend_from_slice(s);
        Ok(())
    }

    /// Appends the record to `out`, led by its length.
    fn write(mut self, out: &mut Vec<u8>) -> Result<()> {
        self.align();
        out.extend(i32::try_from(self.0.len())?.to_le_bytes());
        out.append(&mut self.0);
        Ok(())
    }
}

/// How one field of a table's entry is written.
#[derive(Clone, Copy)]
enum Field {
    /// A 16-bit number; `flagged`, all ones means any.
    Short { flagged: bool },
    /// A pointer to a string.
    String,
}

/// Each field of a table with its offset in an entry, and the table's description.
type Table = (Vec<(Field, u64)>, Vec<u8>);

/// The fields of a table described by `description` (`U16:vendor;V16:device;`), with each one's
/// offset in an entry, and the description as the file has it (`I:vendor;J:device;`). Only the
/// types `module::pnp` writes are known.
fn fields(description: &[u8]) -> Result<Table> {
    let text = std::str::from_utf8(description).map_err(|e| e.to_string())?;
    let (mut fields, mut out, mut at) = (Vec::new(), String::new(), 0_u64);
    for field in text.split_terminator(';') {
        let (kind, name) = field
            .split_once(':')
            .ok_or_else(|| format!("a table's field with no type: {field}"))?;
        let (kind, letter, size) = match kind {
            "U16" => (Field::Short { flagged: false }, 'I', 2),
            "V16" => (Field::Short { flagged: true }, 'J', 2),
            "Z" => (Field::String, 'Z', 8),
            _ => return Err(format!("a table's field of an unknown type: {field}").into()),
        };
        at = at.next_multiple_of(size);
        fields.push((kind, at));
        at += size;
        out.push(letter);
        out.push(':');
        out.push_str(name);
        out.push(';');
    }
    Ok((fields, out.into_bytes()))
}

/// Appends the records of the module file `name`, whose contents are `bytes`.
fn module(name: &str, bytes: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let m = Memory::new(bytes)?;
    let Some(set) = m.elf.section_by_name(SECTION)? else {
        return Ok(());
    };
    // (type, data, name)
    let mut records = Vec::new();
    for i in 0..set.size / 8 {
        let at = m.pointer(set.addr + 8 * i)?;
        records.push((m.int(at + 4)?, m.pointer(at + 8)?, m.pointer(at + 16)?));
    }
    // The module's own record comes first: it is what the others belong to.
    records.sort_by_key(|r| r.0 != MDT_MODULE);
    for (kind, data, label) in records {
        let label = m.string(label)?;
        let mut r = Record::default();
        r.int(kind);
        r.string(&label)?;
        match kind {
            MDT_MODULE => r.string(name.as_bytes())?,
            MDT_VERSION => {
                r.int(m.int(data)?);
                r.string(name.as_bytes())?;
            }
            MDT_PNP_INFO => {
                let description = m.string(m.pointer(data)?)?;
                let table = m.pointer(data + 16)?;
                let entry_len = u64::from(m.int(data + 24)?.cast_unsigned());
                let entries = m.int(data + 28)?;
                let (fields, written) = fields(&description)?;
                r.string(&written)?;
                r.int(entries);
                for e in 0..u64::from(entries.cast_unsigned()) {
                    for &(field, offset) in &fields {
                        let at = table + e * entry_len + offset;
                        match field {
                            Field::Short { flagged } => {
                                let v = m.short(at)?;
                                r.int(if flagged && v == u16::MAX {
                                    -1
                                } else {
                                    i32::from(v)
                                });
                            }
                            Field::String => r.string(&m.string(m.pointer(at)?)?)?,
                        }
                    }
                }
            }
            _ => continue,
        }
        r.write(out)?;
    }
    Ok(())
}

/// The `linker.hints` of a directory with the module files `modules`, each a file's name and
/// contents.
pub(crate) fn linker_hints(modules: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut sorted: Vec<&(String, Vec<u8>)> = modules.iter().collect();
    // `kldxref` reads a directory's files in the order of their names.
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = VERSION.to_le_bytes().to_vec();
    for (name, bytes) in sorted {
        module(name, bytes, &mut out).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_led_by_its_length_padded_to_a_word() {
        let mut r = Record::default();
        r.int(MDT_MODULE);
        r.string(b"amdgpu").unwrap();
        r.string(b"amdgpu.ko").unwrap();
        let mut out = Vec::new();
        r.write(&mut out).unwrap();
        // As `kldxref` of FreeBSD 15.1 writes a module's record.
        assert_eq!(out, b"\x18\0\0\0\x02\0\0\0\x06amdgpu\x09amdgpu.ko\0\0\0");
    }

    #[test]
    fn a_tables_description_names_what_the_file_holds() {
        let (f, written) = fields(b"U16:vendor;V16:device;").unwrap();
        assert_eq!(written, b"I:vendor;J:device;");
        assert_eq!(f.iter().map(|f| f.1).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(fields(b"Z:_HID;").unwrap().1, b"Z:_HID;");
        assert!(fields(b"W32:vendor/device;").is_err());
    }
}
