// SPDX-License-Identifier: BSD-2-Clause
//! A module file checked and relocated (docs/drivers/modules.md §7.1, steps 2 to 4).
//!
//! The file is untrusted until this has accepted it: every offset is checked, and a malformed one
//! is an error, never a panic. What is produced is the image as it is to be mapped, relocated in a
//! buffer of the caller's, and the permissions of each of its pages, so that the caller maps each
//! page once with what it is to keep: no page is ever writable and executable, and nothing is
//! writable that the module's `PT_GNU_RELRO` says is not.

use alloc::vec::Vec;

use elf::{Elf, FileType, Machine, Relocation, SegmentKind, SymbolUse};

/// The page modules are linked for (`cargo xtask` passes `-z max-page-size=4096`).
pub const PAGE: u64 = 4096;
/// The largest image accepted: well above any driver, and low enough that a hostile header
/// cannot ask for the machine's memory.
pub const MAX_IMAGE: u64 = 64 << 20;

/// Why a module file was not accepted (`ENOEXEC`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<'a> {
    /// The ELF file could not be read.
    Elf(elf::Error),
    /// It is not a module: which rule it breaks.
    Refused(&'static str),
    /// It imports a name the kernel does not export.
    Undefined(&'a [u8]),
}

impl From<elf::Error> for Error<'_> {
    fn from(e: elf::Error) -> Self {
        Self::Elf(e)
    }
}

impl core::fmt::Display for Error<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Elf(e) => write!(f, "bad ELF file ({e:?})"),
            Self::Refused(why) => write!(f, "{why}"),
            Self::Undefined(name) => write!(
                f,
                "undefined symbol {}",
                core::str::from_utf8(name).unwrap_or("(not text)")
            ),
        }
    }
}

/// What a page of the image is mapped as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadOnly,
    ReadExecute,
    ReadWrite,
}

/// A run of pages with one [`Access`]; offsets are from the image's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: u64,
    pub len: u64,
    pub access: Access,
}

/// A module file that may be loaded.
#[derive(Debug)]
pub struct Module<'a> {
    elf: Elf<'a>,
    size: u64,
    entry: u64,
    /// Sorted, apart, and page-aligned; what none covers is not mapped.
    regions: Vec<Region>,
}

impl<'a> Module<'a> {
    /// Checks `file`, a module for `machine`.
    pub fn parse(file: &'a [u8], machine: Machine) -> Result<Self, Error<'a>> {
        let elf = Elf::parse(file)?;
        if elf.file_type != FileType::Shared {
            return Err(Error::Refused("not a shared object"));
        }
        if elf.machine != machine {
            return Err(Error::Refused("for another architecture"));
        }
        let mut loads = Vec::new();
        let mut relro = None;
        for s in elf.segments() {
            let s = s?;
            match s.kind {
                SegmentKind::Load if s.mem_size > 0 => {
                    let end = s.vaddr.checked_add(s.mem_size);
                    if end.is_none_or(|e| e > MAX_IMAGE) {
                        return Err(Error::Refused("image too large"));
                    }
                    if !s.vaddr.is_multiple_of(PAGE) {
                        return Err(Error::Refused("unaligned segment"));
                    }
                    if s.perms.write && s.perms.exec {
                        return Err(Error::Refused("writable and executable segment"));
                    }
                    // The file bytes must be there.
                    elf.segment_data(&s)?;
                    loads.try_reserve(1).map_err(|_| OUT_OF_MEMORY)?;
                    loads.push(s);
                }
                SegmentKind::GnuRelro => {
                    if relro.replace(s).is_some() {
                        return Err(Error::Refused("two PT_GNU_RELRO"));
                    }
                }
                SegmentKind::Interp => return Err(Error::Refused("asks for an interpreter")),
                SegmentKind::Tls => return Err(Error::Refused("has thread-local storage")),
                _ => {}
            }
        }
        loads.sort_unstable_by_key(|s| s.vaddr);
        if loads
            .windows(2)
            .any(|w| w[1].vaddr < page_up(w[0].vaddr + w[0].mem_size))
        {
            return Err(Error::Refused("overlapping segments"));
        }
        let relro = relro.ok_or(Error::Refused("no PT_GNU_RELRO"))?;
        let relro_end = relro
            .vaddr
            .checked_add(relro.mem_size)
            .ok_or(Error::Refused("PT_GNU_RELRO wraps"))?;
        if !relro.vaddr.is_multiple_of(PAGE) || !relro_end.is_multiple_of(PAGE) {
            return Err(Error::Refused("unaligned PT_GNU_RELRO"));
        }
        if !loads.iter().any(|s| {
            s.perms.write && relro.vaddr >= s.vaddr && relro_end <= page_up(s.vaddr + s.mem_size)
        }) {
            return Err(Error::Refused("PT_GNU_RELRO outside a writable segment"));
        }

        let mut regions: Vec<Region> = Vec::new();
        for s in &loads {
            let end = page_up(s.vaddr + s.mem_size);
            let mut at = s.vaddr;
            while at < end {
                let access = if s.perms.exec {
                    Access::ReadExecute
                } else if s.perms.write && !(at >= relro.vaddr && at < relro_end) {
                    Access::ReadWrite
                } else {
                    Access::ReadOnly
                };
                match regions.last_mut() {
                    Some(r) if r.start + r.len == at && r.access == access => r.len += PAGE,
                    _ => {
                        regions.try_reserve(1).map_err(|_| OUT_OF_MEMORY)?;
                        regions.push(Region {
                            start: at,
                            len: PAGE,
                            access,
                        });
                    }
                }
                at += PAGE;
            }
        }
        let size = regions.last().map_or(0, |r| r.start + r.len);
        let entry = elf.entry;
        let module = Self {
            elf,
            size,
            entry,
            regions,
        };
        if module.access_at(entry) != Some(Access::ReadExecute) {
            return Err(Error::Refused("entry point outside the text"));
        }
        if let Some(d) = module.elf.dynamic()? {
            if d.needed != 0 {
                return Err(Error::Refused("needs a shared library"));
            }
            if d.rel {
                return Err(Error::Refused("has relocations without addends"));
            }
        } else {
            return Err(Error::Refused("no dynamic segment"));
        }
        Ok(module)
    }

    /// Bytes of address space the image takes, a multiple of [`PAGE`].
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The entry point, from the image's start.
    pub fn entry(&self) -> u64 {
        self.entry
    }

    /// The runs of pages to map, in order.
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    fn access_at(&self, at: u64) -> Option<Access> {
        self.regions
            .iter()
            .find(|r| at >= r.start && at - r.start < r.len)
            .map(|r| r.access)
    }

    /// Writes the image, as it is to be at `base`, into `out`, which is [`Module::size`] bytes
    /// of zeros. `resolve` gives the address of an imported name.
    pub fn fill(
        &self,
        out: &mut [u8],
        base: u64,
        resolve: &mut dyn FnMut(&[u8]) -> Option<u64>,
    ) -> Result<(), Error<'a>> {
        if out.len() as u64 != self.size {
            return Err(Error::Refused("image buffer of the wrong size"));
        }
        for s in self.elf.segments() {
            let s = s?;
            if s.kind != SegmentKind::Load {
                continue;
            }
            let data = self.elf.segment_data(&s)?;
            let at = usize::try_from(s.vaddr).map_err(|_| Error::Refused("image too large"))?;
            out.get_mut(at..)
                .and_then(|b| b.get_mut(..data.len()))
                .ok_or(Error::Refused("segment outside the image"))?
                .copy_from_slice(data);
        }
        let relocations = self.elf.relocations()?;
        let plt = self.elf.plt_relocations()?;
        let symbols = self.elf.dynamic_symbols()?;
        for r in relocations.iter().chain(plt.iter()) {
            let (offset, value) = match r {
                Relocation::None => continue,
                Relocation::Relative { offset, addend } => {
                    (offset, base.wrapping_add_signed(addend))
                }
                Relocation::Symbolic {
                    offset,
                    symbol,
                    addend,
                    kind,
                } => {
                    let sym = symbols.get(symbol)?;
                    let at = if sym.defined {
                        if sym.value >= self.size {
                            return Err(Error::Refused("symbol outside the image"));
                        }
                        base + sym.value
                    } else {
                        resolve(sym.name).ok_or(Error::Undefined(sym.name))?
                    };
                    match kind {
                        SymbolUse::Absolute | SymbolUse::Slot => {
                            (offset, at.wrapping_add_signed(addend))
                        }
                    }
                }
                Relocation::Unsupported { .. } => {
                    return Err(Error::Refused("unsupported relocation"));
                }
            };
            // Nothing writes into the text.
            let last = offset
                .checked_add(7)
                .ok_or(Error::Refused("relocation outside the image"))?;
            for at in [offset, last] {
                match self.access_at(at) {
                    Some(Access::ReadOnly | Access::ReadWrite) => {}
                    Some(Access::ReadExecute) => {
                        return Err(Error::Refused("relocation in the text"));
                    }
                    None => return Err(Error::Refused("relocation outside the image")),
                }
            }
            let at = usize::try_from(offset).map_err(|_| Error::Refused("image too large"))?;
            out.get_mut(at..at + 8)
                .ok_or(Error::Refused("relocation outside the image"))?
                .copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }
}

const OUT_OF_MEMORY: Error<'static> = Error::Refused("out of memory");

/// `at` rounded up to a page; segments end below [`MAX_IMAGE`], so it cannot overflow.
fn page_up(at: u64) -> u64 {
    at.div_ceil(PAGE) * PAGE
}
