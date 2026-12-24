// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! What is written into a context's ring (`gen8_engine_cs.c`): the commands
//! around a batch, and the driver's own small jobs.

use alloc::vec::Vec;

use crate::engine::Engine;

const fn mi(opcode: u32, rest: u32) -> u32 {
    opcode << 23 | rest
}

pub const NOTHING: u32 = 0;
pub const END: u32 = mi(0x0a, 0);
const INTERRUPT: u32 = mi(0x02, 0);
/// A point where the engine may leave for another context.
const MAY_LEAVE: u32 = mi(0x05, 0);
const LEAVING_OFF: u32 = mi(0x08, 0);
const LEAVING_ON: u32 = mi(0x08, 1);
const GLOBAL: u32 = 1 << 22;
const STORE: u32 = mi(0x20, 2);
const STORE_REGISTER: u32 = mi(0x24, 2) | GLOBAL;
const LOAD_REGISTER: u32 = mi(0x29, 2) | GLOBAL;
const COPY_WORD: u32 = mi(0x2e, 3);
const BATCH: u32 = mi(0x31, 1);
/// The batch is a program's: in the context's address space, and without the
/// driver's rights.
const UNPRIVILEGED: u32 = 1 << 8;
const FLUSH: u32 = mi(0x26, 2);
const FLUSH_STORES: u32 = 1 << 14;
const FLUSH_INDEXED: u32 = 1 << 21;
const FLUSH_TABLES: u32 = 1 << 18;
const FLUSH_VIDEO: u32 = 1 << 7;

/// The render engine's flush, and its bits.
const PIPE: u32 = 3 << 29 | 3 << 27 | 2 << 24 | 4;
mod pipe {
    pub(super) const DEPTH: u32 = 1 << 0;
    pub(super) const STATE: u32 = 1 << 2;
    pub(super) const CONSTANTS: u32 = 1 << 3;
    pub(super) const VERTICES: u32 = 1 << 4;
    pub(super) const DATA: u32 = 1 << 5;
    pub(super) const FLUSH: u32 = 1 << 7;
    pub(super) const TEXTURES: u32 = 1 << 10;
    pub(super) const INSTRUCTIONS: u32 = 1 << 11;
    pub(super) const TARGETS: u32 = 1 << 12;
    pub(super) const STORE: u32 = 1 << 14;
    pub(super) const TABLES: u32 = 1 << 18;
    pub(super) const STALL: u32 = 1 << 20;
    pub(super) const INDEXED: u32 = 1 << 21;
    pub(super) const GLOBAL: u32 = 1 << 24;
    pub(super) const L3: u32 = 1 << 27;
}
/// In a context's own page: where flushes that must store something do.
const SCRATCH: u32 = 0xd0;

/// The bytes of a job after its number is stored that only a second look at
/// the ring needs: an engine must not be told the same end twice.
pub const SPARE: u32 = 8;

/// Commands, being put together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commands(pub Vec<u32>);

impl Commands {
    fn add(&mut self, words: &[u32]) {
        self.0.extend_from_slice(words);
    }

    fn pipe(&mut self, bits: u32, address: u32, value: u32) {
        self.add(&[PIPE, bits, address, 0, value, 0]);
    }

    /// Everything read before is read anew, the page tables too.
    fn invalidate(&mut self, e: Engine) {
        if e == Engine::Render {
            self.pipe(0, 0, 0);
            let all = pipe::TABLES
                | pipe::INSTRUCTIONS
                | pipe::TEXTURES
                | pipe::VERTICES
                | pipe::CONSTANTS
                | pipe::STATE;
            let store = pipe::STORE | pipe::INDEXED;
            self.pipe(pipe::STALL | all | store, SCRATCH, 0);
        } else {
            let video = if e == Engine::Video { FLUSH_VIDEO } else { 0 };
            let bits = FLUSH_INDEXED | FLUSH_STORES | FLUSH_TABLES | video;
            self.add(&[FLUSH | bits, SCRATCH, 0, 0]);
        }
    }

    /// Everything written is in memory, and then `value` at `address`.
    fn finish(&mut self, e: Engine, address: u32, value: u32) {
        if e == Engine::Render {
            let caches = pipe::TARGETS | pipe::DEPTH | pipe::DATA;
            self.pipe(pipe::STALL | pipe::TABLES | caches, 0, 0);
            let bits = pipe::FLUSH | pipe::STALL | pipe::GLOBAL | pipe::STORE;
            self.pipe(bits, address, value);
        } else {
            const IN_GLOBAL: u32 = 1 << 2;
            self.add(&[FLUSH | FLUSH_STORES, address | IN_GLOBAL, 0, value]);
        }
        self.add(&[INTERRUPT, LEAVING_ON]);
    }

    /// Loads registers. At most 62 of them.
    pub fn load(&mut self, registers: &[(u32, u32)]) {
        let count = u32::try_from(registers.len()).unwrap_or(0).min(62);
        if count == 0 {
            return;
        }
        self.add(&[mi(0x22, 2 * count - 1)]);
        for (r, v) in registers.iter().take(62) {
            self.add(&[*r, *v]);
        }
        self.add(&[NOTHING]);
    }

    fn pad(&mut self, words: usize) {
        while !self.0.len().is_multiple_of(words) {
            self.0.push(NOTHING);
        }
    }
}

/// What a job does between its first commands and its last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    /// Nothing: to see whether the engine still leaves a context.
    Nothing,
    /// The driver's own commands, in the ring.
    Commands(Commands),
    /// A program's batch, in the context's address space.
    Batch { address: u64 },
    /// The driver's batch, in the global address space.
    Trusted { address: u32 },
}

/// A job as the ring takes it. The numbers are bytes from its start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub words: Vec<u32>,
    /// What is left out when the job is to do nothing any more.
    pub work: core::ops::Range<u32>,
    /// Up to here the engine runs it; [`SPARE`] bytes follow.
    pub end: u32,
}

/// A job that stores `number - 1` at `address` as it begins and `number` when
/// all it wrote is in memory. `address`: in the global address space, a
/// multiple of 64.
#[must_use]
pub fn job(e: Engine, work: &Work, address: u32, number: u32) -> Job {
    let bytes = |c: &Commands| u32::try_from(c.0.len() * 4).unwrap_or(u32::MAX);
    let mut c = Commands::default();
    c.invalidate(e);
    c.add(&[STORE | GLOBAL, address, 0, number.wrapping_sub(1)]);
    c.add(&[NOTHING, MAY_LEAVE]);
    let from = bytes(&c);
    #[allow(clippy::cast_possible_truncation, reason = "by halves")]
    match work {
        Work::Nothing => {}
        Work::Commands(own) => c.add(&own.0),
        Work::Batch { address } => {
            let (low, high) = (*address as u32, (*address >> 32) as u32);
            c.add(&[LEAVING_ON, BATCH | UNPRIVILEGED, low, high]);
            c.add(&[LEAVING_OFF, NOTHING]);
        }
        Work::Trusted { address } => {
            c.add(&[LEAVING_OFF, BATCH, *address, 0]);
        }
    }
    c.pad(2);
    let to = bytes(&c);
    c.finish(e, address, number);
    let end = bytes(&c);
    c.add(&[MAY_LEAVE, NOTHING]);
    Job {
        words: c.0,
        work: from..to,
        end,
    }
}

/// What the render engine runs whenever it switches to a context
/// (`gen9_init_indirectctx_bb`): workarounds, whole cache lines. `scratch`: 8
/// bytes in the global address space that nobody else uses.
#[must_use]
pub fn at_each_switch(scratch: u32) -> Commands {
    const L3_CONTROL: u32 = 0xb118;
    let mut c = Commands::default();
    c.add(&[LEAVING_OFF]);
    // The cache's coherent lines, out.
    c.add(&[STORE_REGISTER, L3_CONTROL, scratch, 0]);
    c.add(&[mi(0x22, 1), L3_CONTROL, 0x4040_0000 | 1 << 21]);
    c.pipe(pipe::STALL | pipe::DATA, 0, 0);
    c.add(&[LOAD_REGISTER, L3_CONTROL, scratch, 0]);
    // The memory shaders share, cleared.
    let bits = pipe::L3 | pipe::INDEXED | pipe::STALL | pipe::STORE;
    c.pipe(bits, SCRATCH, 0);
    c.load(&[
        (0x7014, 1 << (12 + 16)),
        (0x2088, 1 << (1 + 16) | 1 << 1),
        (0x2090, 1 << (12 + 16) | 1 << 12),
    ]);
    c.add(&[LEAVING_ON]);
    c.pad(16);
    c
}

/// `bytes` copied from `from` to `to` by the copy engine, whole pages.
#[must_use]
pub fn copy_pages(to: u64, from: u64, pages: u16) -> Commands {
    const COPY: u32 = 2 << 29 | 0x53 << 22 | 3 << 20 | 8;
    const SAME: u32 = 0xcc << 16;
    blit(COPY, SAME, to, pages, Some(from))
}

/// Pages filled with one 32-bit value by the copy engine.
#[must_use]
pub fn fill_pages(to: u64, pages: u16, value: u32) -> Commands {
    const FILL: u32 = 2 << 29 | 0x50 << 22 | 3 << 20 | 5;
    const PATTERN: u32 = 0xf0 << 16;
    let mut c = blit(FILL, PATTERN, to, pages, None);
    c.add(&[value, NOTHING]);
    c
}

/// A page is a line of 1024 pixels.
#[allow(clippy::cast_possible_truncation, reason = "by halves")]
fn blit(command: u32, how: u32, to: u64, pages: u16, from: Option<u64>) -> Commands {
    const PIXELS_32: u32 = 3 << 24;
    const PITCH: u32 = 4096;
    let mut c = Commands::default();
    c.add(&[command, PIXELS_32 | how | PITCH, 0]);
    c.add(&[u32::from(pages) << 16 | (PITCH / 4)]);
    c.add(&[to as u32, (to >> 32) as u32]);
    if let Some(from) = from {
        c.add(&[0, PITCH, from as u32, (from >> 32) as u32]);
    }
    c
}

/// `words` 32-bit words copied by any engine, one by one.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "by halves")]
pub fn copy_words(to: u64, from: u64, words: u32) -> Commands {
    let mut c = Commands::default();
    for n in 0..u64::from(words) {
        let (to, from) = (to + n * 4, from + n * 4);
        c.add(&[COPY_WORD, to as u32, (to >> 32) as u32]);
        c.add(&[from as u32, (from >> 32) as u32]);
    }
    c
}

/// `words` 32-bit words filled with one value by any engine.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "by halves")]
pub fn fill_words(to: u64, words: u32, value: u32) -> Commands {
    let mut c = Commands::default();
    for n in 0..u64::from(words) {
        let to = to + n * 4;
        c.add(&[STORE, to as u32, (to >> 32) as u32, value]);
    }
    c
}

/// A batch at `address` that never ends: it starts itself again. `leave`:
/// other contexts may have the engine meanwhile.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "by halves")]
pub fn endless(address: u64, leave: bool) -> Commands {
    let first = if leave { MAY_LEAVE } else { LEAVING_OFF };
    let start = BATCH | UNPRIVILEGED;
    Commands(alloc::vec![
        first,
        NOTHING,
        start,
        address as u32,
        (address >> 32) as u32,
        NOTHING
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job() {
        for e in Engine::ALL {
            let j = job(
                e,
                &Work::Batch {
                    address: 0x1_0000_2000,
                },
                0x5000,
                9,
            );
            assert!(j.words.len().is_multiple_of(2));
            assert_eq!(j.words.len(), (j.end + SPARE) as usize / 4);
            let word = |byte: u32| j.words[byte as usize / 4];
            // The number before, then the batch, then the number.
            assert_eq!(word(j.work.start - 12), 8);
            assert_eq!(word(j.work.start + 4), 0x1880_0101);
            assert_eq!(
                (word(j.work.start + 8), word(j.work.start + 12)),
                (0x2000, 1)
            );
            assert_eq!(word(j.end - 8), 0x0100_0000);
            let last = &j.words[j.work.end as usize / 4..];
            assert!(last.contains(&9));
            assert_eq!(e == Engine::Render, last[0] == 0x7a00_0004);
        }
    }

    #[test]
    fn whole_cache_lines_at_each_switch() {
        let c = at_each_switch(0x6100);
        assert!(c.0.len().is_multiple_of(16) && c.0.len() <= 1024);
        assert_eq!(c.0[..4], [0x0400_0000, 0x1240_0002, 0xb118, 0x6100]);
    }

    #[test]
    fn blits() {
        let c = copy_pages(0x2_0000_1000, 0x3000, 2);
        let want = [
            0x54f0_0008,
            0x03cc_1000,
            0,
            0x2_0400,
            0x1000,
            2,
            0,
            0x1000,
            0x3000,
            0,
        ];
        assert_eq!(c.0, want);
        let c = fill_pages(0x1000, 1, 0xabcd);
        assert_eq!(
            c.0,
            [0x5430_0005, 0x03f0_1000, 0, 0x1_0400, 0x1000, 0, 0xabcd, 0]
        );
    }
}
