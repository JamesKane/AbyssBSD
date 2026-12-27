// SPDX-License-Identifier: BSD-2-Clause
//! The unit's registers (Arm IHI 0062 §9, §10, §16), and what they say. [`crate::context`] writes
//! them.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use crate::context::{FAULTS, Write};

/// The unit's registers, and what goes with writing them.
pub trait Registers {
    /// The 32-bit register at byte `at`.
    fn read(&self, at: usize) -> u32;
    /// The length of the window, in bytes.
    fn span(&self) -> usize;
    /// Makes a write [`crate::context`] allows.
    fn write(&self, w: Write);
    /// Completes earlier stores to memory before a later write to a register.
    fn barrier(&self);
    /// A clock that does not go back, in nanoseconds.
    fn now_ns(&self) -> u64;
}

const SCR0: usize = 0x0;
const SACR: usize = 0x10;
pub(crate) const IDR0: usize = 0x20;
const IDR1: usize = 0x24;
const IDR2: usize = 0x28;
const IDR7: usize = 0x3c;
const SGFSR: usize = 0x48;
pub(crate) const SMR: usize = 0x800;
pub(crate) const S2CR: usize = 0xc00;
/// In the second page.
pub(crate) const CBAR: usize = 0x0;
pub(crate) const CBA2R: usize = 0x800;
/// In a context bank's page.
pub(crate) const SCTLR: usize = 0x0;
pub(crate) const TCR2: usize = 0x10;
pub(crate) const TTBR0: usize = 0x20;
pub(crate) const TCR: usize = 0x30;
const FSR: usize = 0x58;
const FAR: usize = 0x60;
const FSYNR0: usize = 0x68;

/// The registers the architecture has room for between `SMR0` and the next block
/// (IHI 0062 §9.6.33), whatever the unit's count says.
const MAX_STREAM_REGISTERS: usize = 128;

/// What the identification registers say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// Stage 1 translation.
    pub stage1: bool,
    /// Stage 2 translation.
    pub stage2: bool,
    /// Table walks snoop the CPUs' caches.
    pub coherent_walk: bool,
    /// Stream match registers, those the architecture has room for; 0 if streams index the table.
    pub matches: usize,
    /// Context banks.
    pub banks: usize,
    /// Those of them for stage 2 only.
    pub stage2_banks: usize,
    /// Tables of 4 KiB pages.
    pub small_pages: bool,
    /// Bytes of a register page.
    pub page: usize,
    /// Register pages before the first context bank's.
    pub global_pages: usize,
    /// Input address bits of stage 1 (the upstream bus).
    pub input_bits: u32,
    /// Output address bits.
    pub output_bits: u32,
}

fn field(v: u32, low: u32, bits: u32) -> usize {
    ((v >> low) & ((1 << bits) - 1)) as usize
}

fn address_bits(code: usize) -> u32 {
    match code {
        0 => 32,
        1 => 36,
        2 => 40,
        3 => 42,
        4 => 44,
        _ => 48,
    }
}

impl Features {
    /// Reads them. Fails if the window does not hold what they describe, a unit that is off
    /// (all ones) among them.
    ///
    /// # Errors
    ///
    /// What does not fit.
    pub fn read(r: &impl Registers) -> Result<Self, &'static str> {
        if r.span() < 0x1000 {
            return Err("register window too small");
        }
        let (id0, id1, id2) = (r.read(IDR0), r.read(IDR1), r.read(IDR2));
        if id0 == u32::MAX || id1 == u32::MAX {
            return Err("its registers read as ones");
        }
        let f = Self {
            stage1: id0 & 1 << 30 != 0,
            stage2: id0 & 1 << 29 != 0,
            coherent_walk: id0 & 1 << 14 != 0,
            matches: if id0 & 1 << 27 != 0 {
                field(id0, 0, 8).min(MAX_STREAM_REGISTERS)
            } else {
                0
            },
            banks: field(id1, 0, 8),
            stage2_banks: field(id1, 16, 8),
            small_pages: id2 & 1 << 12 != 0,
            page: if id1 & 1 << 31 != 0 { 0x1_0000 } else { 0x1000 },
            global_pages: 2 << field(id1, 28, 3),
            output_bits: address_bits(field(id2, 4, 4)),
            input_bits: address_bits(field(id2, 8, 4)),
        };
        if (f.global_pages + f.banks) * f.page > r.span() {
            return Err("its context banks do not fit its registers");
        }
        Ok(f)
    }
}

/// What a stream's transactions do (`SMMU_S2CRn.TYPE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// They go through a context bank.
    Bank(usize),
    /// They pass untranslated.
    Bypass,
    /// They fault.
    Fault,
    /// A reserved value.
    Reserved,
}

impl Fate {
    pub(crate) fn decode(s2cr: u32) -> Self {
        match field(s2cr, 16, 2) {
            0 => Self::Bank(field(s2cr, 0, 8)),
            1 => Self::Bypass,
            2 => Self::Fault,
            _ => Self::Reserved,
        }
    }
}

/// A valid stream match register, and where it sends its streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// The register's number.
    pub index: usize,
    /// The stream.
    pub id: u16,
    /// The bits of the stream that are not compared.
    pub mask: u16,
    /// What becomes of them.
    pub fate: Fate,
    /// The register that says so, whole.
    pub s2cr: u32,
}

/// The stream match registers in use, in order.
pub fn matches(r: &impl Registers, f: &Features) -> Vec<Match> {
    (0..f.matches)
        .filter_map(|index| {
            let smr = r.read(SMR + 4 * index);
            if smr & 1 << 31 == 0 {
                return None;
            }
            let s2cr = r.read(S2CR + 4 * index);
            Some(Match {
                index,
                id: (smr & 0x7fff) as u16,
                mask: (smr >> 16 & 0x7fff) as u16,
                fate: Fate::decode(s2cr),
                s2cr,
            })
        })
        .collect()
}

/// Whether the unit translates at all (`sCR0.CLIENTPD` clear).
pub fn enabled(r: &impl Registers) -> bool {
    r.read(SCR0) & 1 == 0
}

/// The unit as it stands, for `dev.smmuv2.N.state`: the global registers, the streams in use, and
/// the context banks they go to. A bank no stream uses is not read.
pub fn state(r: &impl Registers, f: &Features) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "\nsCR0 {:08x} sACR {:08x} IDR0 {:08x} IDR1 {:08x} IDR2 {:08x} IDR7 {:08x} sGFSR {:08x}",
        r.read(SCR0),
        r.read(SACR),
        r.read(IDR0),
        r.read(IDR1),
        r.read(IDR2),
        r.read(IDR7),
        r.read(SGFSR),
    );
    let mut banks: Vec<usize> = Vec::new();
    for m in matches(r, f) {
        let _ = writeln!(
            out,
            "match {}: stream {:#x} mask {:#x} S2CR {:08x} {:?}",
            m.index, m.id, m.mask, m.s2cr, m.fate
        );
        if let Fate::Bank(b) = m.fate
            && b < f.banks
            && !banks.contains(&b)
        {
            banks.push(b);
        }
    }
    banks.sort_unstable();
    for b in banks {
        let bank = (f.global_pages + b) * f.page;
        let _ = writeln!(
            out,
            "bank {b}: CBAR {:08x} CBA2R {:08x} SCTLR {:08x} TCR {:08x} TCR2 {:08x} \
             TTBR0 {:08x}{:08x} FSR {:08x}",
            r.read(f.page + CBAR + 4 * b),
            r.read(f.page + CBA2R + 4 * b),
            r.read(bank + SCTLR),
            r.read(bank + TCR),
            r.read(bank + TCR2),
            r.read(bank + TTBR0 + 4),
            r.read(bank + TTBR0),
            r.read(bank + FSR),
        );
        if r.read(bank + SCTLR) & 1 != 0 && r.read(bank + FSR) & FAULTS != 0 {
            let _ = writeln!(
                out,
                "bank {b}: a fault at {:#x}{:08x}, FSYNR0 {:08x}",
                r.read(bank + FAR + 4),
                r.read(bank + FAR),
                r.read(bank + FSYNR0),
            );
        }
    }
    out
}
