// SPDX-License-Identifier: BSD-2-Clause
//! Giving a stream a context bank of its own (Arm IHI 0062 §2, §9.6, §10.6, §16.5): every write
//! the driver makes.
//!
//! The hypervisor below the OS on Qualcomm's chips resets the machine for writes it does not
//! allow (docs/hardware/radxa-dragon-q8b/lessons.md §1). So a [`Write`] can only be made here, and
//! only for a [`Bank`] no stream uses and a [`Slot`] not in use, which only [`free_bank`] and
//! [`free_slots`] give out. The unit's own configuration, and what firmware set up for its
//! devices, cannot be written, nor a bank's `ACTLR`, of which nobody knows whether it may be.
//!
//! A stream's match comes last: until then its transactions fault as before.

use alloc::vec::Vec;

use crate::hw::{
    CBA2R, CBAR, Fate, Features, IDR0, Registers, S2CR, SCTLR, SMR, TCR, TCR2, TTBR0, matches,
};

/// In a context bank's page.
const MAIR0: usize = 0x38;
const MAIR1: usize = 0x3c;
const FSR: usize = 0x58;
const TLBIASID: usize = 0x610;
const TLBSYNC: usize = 0x7f0;
const TLBSTATUS: usize = 0x7f4;

/// Stage 1 translates and stage 2 passes, non-shareable write-back: the one value the hypervisor
/// is known to take. Stage 2's type (zero) resets the machine.
const STAGE1: u32 = 0x0001_f300;
/// 64-bit descriptors.
const VA64: u32 = 1;
/// `SCTLR`: translation on (M), memory types from `MAIR` (TRE), the access flag simplified (AFE),
/// address space private (ASIDPNE). Neither CFRE nor CFIE: a transaction that faults reads as
/// zero and writes nothing, rather than bringing its device down, and `FSR` keeps the fault.
const ON: u32 = 1 | 1 << 1 | 1 << 2 | 1 << 12;
/// Every fault flag, cleared by writing ones.
pub(crate) const FAULTS: u32 = 0xc000_01fe;

/// How long an invalidation may take.
const SYNC: u64 = 10_000_000;

/// A write of 32 bits, the only width the hypervisor is known to take, to one of the unit's registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write {
    at: usize,
    value: u32,
}

impl Write {
    /// The register's byte.
    #[must_use]
    pub fn at(&self) -> usize {
        self.at
    }

    /// Its value.
    #[must_use]
    pub fn value(&self) -> u32 {
        self.value
    }
}

fn word(r: &impl Registers, at: usize, value: u32) {
    r.write(Write { at, value });
}

/// Why a stream got no context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The unit passes everything untranslated, or lacks what is needed.
    Unit,
    /// Every context bank is in use.
    NoBank,
    /// Every stream match is in use.
    NoMatch,
    /// A match in use covers the stream.
    Taken,
    /// The register at this byte did not keep what was written.
    NotKept(usize),
    /// An invalidation did not end.
    Stuck,
}

/// A context bank firmware left unused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bank {
    index: u16,
    /// Its own registers.
    page: usize,
    /// The page of its attributes.
    attributes: usize,
}

/// A stream match register that is not valid, and the match it is for.
#[derive(Debug, PartialEq, Eq)]
pub struct Slot {
    index: usize,
    stream: u16,
    mask: u16,
}

/// What a bank walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tables {
    /// The table the walk starts from.
    pub root: u64,
    /// The bits of its input addresses.
    pub input_bits: u32,
    /// `MAIR0` and `MAIR1`.
    pub mair: u64,
}

/// The first bank for stage 1 that no stream in use goes to, that is off, and whose attributes
/// are as at reset or as this driver leaves them. `taken` are those given out already.
pub fn free_bank(r: &impl Registers, f: &Features, taken: &[u16]) -> Result<Bank, Refused> {
    let used = matches(r, f);
    (f.stage2_banks..f.banks)
        .filter(|&b| used.iter().all(|m| m.fate != Fate::Bank(b)))
        .filter_map(|b| {
            Some(Bank {
                index: u16::try_from(b).ok()?,
                page: (f.global_pages + b) * f.page,
                attributes: f.page,
            })
        })
        .find(|b| {
            !taken.contains(&b.index)
                && r.read(b.page + SCTLR) & 1 == 0
                && [0, STAGE1].contains(&r.read(b.attributes + CBAR + 4 * usize::from(b.index)))
        })
        .ok_or(Refused::NoBank)
}

/// A match for each of `streams`, which are as a match register has them: the stream in the
/// low half, and in the high half the mask of the bits that are not compared. Each is one not
/// in use, whose streams would fault.
pub fn free_slots(r: &impl Registers, f: &Features, streams: &[u32]) -> Result<Vec<Slot>, Refused> {
    let known = 1u32 << (r.read(IDR0) >> 9 & 0xf);
    let used = matches(r, f);
    let mut slots: Vec<Slot> = Vec::new();
    for &s in streams {
        let (id, mask) = (s & 0xffff, s >> 16);
        let part = |v: u32| u16::try_from(v).ok().filter(|&v| u32::from(v) < known);
        let (Some(id), Some(mask)) = (part(id), part(mask)) else {
            return Err(Refused::NoMatch);
        };
        // Two matches for a stream are unpredictable (IHI 0062 §2.3).
        let meets = |other: u16, its: u16| (other ^ id) & !(its | mask) == 0;
        if used.iter().any(|m| meets(m.id, m.mask)) || slots.iter().any(|o| meets(o.stream, o.mask))
        {
            return Err(Refused::Taken);
        }
        let index = (0..f.matches).find(|&i| {
            used.iter().all(|m| m.index != i)
                && slots.iter().all(|o| o.index != i)
                && Fate::decode(r.read(S2CR + 4 * i)) == Fate::Fault
        });
        slots.push(Slot {
            index: index.ok_or(Refused::NoMatch)?,
            stream: id,
            mask,
        });
    }
    if slots.is_empty() {
        return Err(Refused::NoMatch);
    }
    Ok(slots)
}

impl Bank {
    /// Its number, which is also its address space's.
    #[must_use]
    pub fn index(&self) -> u16 {
        self.index
    }

    fn set(&self, r: &impl Registers, at: usize, v: u32) {
        word(r, self.page + at, v);
    }

    /// Makes it walk `t`. No stream goes to it yet.
    pub fn set_up(&self, r: &impl Registers, f: &Features, t: &Tables) -> Result<(), Refused> {
        let n = 4 * usize::from(self.index);
        let (cbar, cba2r) = (self.attributes + CBAR + n, self.attributes + CBA2R + n);
        // Inner-shareable write-back walks if they snoop, else uncached.
        let walk = if f.coherent_walk {
            1 << 8 | 1 << 10 | 3 << 12
        } else {
            2 << 12
        };
        // The second table is not walked.
        let tcr = (64 - t.input_bits) | walk | 1 << 23;
        let reach = match f.output_bits {
            32 => 0,
            36 => 1,
            40 => 2,
            42 => 3,
            44 => 4,
            _ => 5,
        };
        // The upstream bus's sign bit. Address space numbers of 8 bits hold every bank's.
        let tcr2 = reach | 7 << 15;
        let ttbr = t.root | u64::from(self.index) << 48;

        self.set(r, SCTLR, 0);
        self.set(r, FSR, FAULTS);
        word(r, cba2r, VA64);
        word(r, cbar, STAGE1);
        self.set(r, TCR2, tcr2);
        self.set(r, TCR, tcr);
        let (low, high) = ((ttbr & 0xffff_ffff) as u32, (ttbr >> 32) as u32);
        self.set(r, TTBR0, low);
        self.set(r, TTBR0 + 4, high);
        let [a, b, c, d, e, g, h, i] = t.mair.to_le_bytes();
        self.set(r, MAIR0, u32::from_le_bytes([a, b, c, d]));
        self.set(r, MAIR1, u32::from_le_bytes([e, g, h, i]));

        let kept = [
            (cba2r, VA64, VA64),
            (cbar, 3 << 16, STAGE1),
            (self.page + TCR, u32::MAX, tcr),
            (self.page + TTBR0, u32::MAX, low),
            (self.page + TTBR0 + 4, u32::MAX, high),
        ];
        for (at, mask, v) in kept {
            if r.read(at) & mask != v & mask {
                return Err(Refused::NotKept(at));
            }
        }
        // What the bank's number stood for before the last restart.
        if !self.invalidate(r) {
            return Err(Refused::Stuck);
        }
        self.set(r, SCTLR, ON);
        if r.read(self.page + SCTLR) & 1 == 0 {
            return Err(Refused::NotKept(self.page + SCTLR));
        }
        Ok(())
    }

    /// Forgets every translation of its address space, once earlier changes to its tables are
    /// visible. Whether the unit confirmed it.
    #[must_use]
    pub fn invalidate(&self, r: &impl Registers) -> bool {
        r.barrier();
        self.set(r, TLBIASID, u32::from(self.index));
        self.set(r, TLBSYNC, 0);
        let start = r.now_ns();
        loop {
            // Before the reading: a thread that was held up in between still sees the end.
            let late = r.now_ns().saturating_sub(start) > SYNC;
            if r.read(self.page + TLBSTATUS) & 1 == 0 {
                return true;
            }
            if late {
                return false;
            }
            core::hint::spin_loop();
        }
    }
}

/// Sends the slot's stream to `bank`, which [`Bank::set_up`] made ready.
pub fn connect(r: &impl Registers, slot: &Slot, bank: &Bank) -> Result<(), Refused> {
    let (smr, s2cr) = (SMR + 4 * slot.index, S2CR + 4 * slot.index);
    word(r, s2cr, u32::from(bank.index));
    if Fate::decode(r.read(s2cr)) != Fate::Bank(usize::from(bank.index)) {
        return Err(Refused::NotKept(s2cr));
    }
    let v = 1 << 31 | u32::from(slot.mask) << 16 | u32::from(slot.stream);
    word(r, smr, v);
    if r.read(smr) != v {
        return Err(Refused::NotKept(smr));
    }
    Ok(())
}
