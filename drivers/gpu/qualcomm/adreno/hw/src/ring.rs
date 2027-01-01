// SPDX-License-Identifier: BSD-2-Clause
//! Command packets and the ring the host feeds the command processor through (03 §3, §4).
//!
//! The driver uses one ring of 8192 words and never more than a few packets of its own around
//! what user space submits. The command processor stores the ring's read pointer in a word of
//! host memory, the shadow, and the sequence number of each finished submission in another, the
//! fence; the host reads both there and never from registers.

use alloc::vec::Vec;

/// The ring's length in words and in bytes.
pub const WORDS: u32 = 8192;
pub const BYTES: u32 = WORDS * 4;
/// `CP_RB_CNTL` for it: blocks of 32 bytes, the shadow kept up to date.
pub const CONTROL: u32 = 0x0000_020C;

/// The bookkeeping buffer (03 §2.3): its length, and where in it the command processor stores
/// the fence, a submission's statistics, and the table it has loaded.
pub const BOOKKEEPING_BYTES: u32 = 0x820;
pub const FENCE_AT: u64 = 0x004;
const STATISTICS_AT: u64 = 0x010;
const STATISTICS_RECORDS: u32 = 64;
const TABLE_AT: u64 = 0x810;

pub const CP_WAIT_REG_MEM: u8 = 0x3C;
pub const CP_MEM_WRITE: u8 = 0x3D;
pub const CP_REG_TO_MEM: u8 = 0x3E;
pub const CP_INDIRECT_BUFFER: u8 = 0x3F;
pub const CP_EVENT_WRITE: u8 = 0x46;
pub const CP_ME_INIT: u8 = 0x48;
pub const CP_SMMU_TABLE_UPDATE: u8 = 0x53;
pub const CP_SET_PROTECTED_MODE: u8 = 0x5F;
pub const CP_SET_SECURE_MODE: u8 = 0x66;

/// Events of `CP_EVENT_WRITE`.
const EVENT_TIMESTAMP: u32 = 4;
const EVENT_INVALIDATE_DEPTH: u32 = 24;
const EVENT_INVALIDATE_COLOR: u32 = 25;
const EVENT_CACHE_INVALIDATE: u32 = 49;
const EVENT_INTERRUPT: u32 = 1 << 31;

const RBBM_PERFCTR_CP_0: u32 = 0x0400;
const RBBM_PERFCTR_SRAM_INIT_CMD: u32 = 0x050E;
const RBBM_PERFCTR_SRAM_INIT_STATUS: u32 = 0x050F;
const CP_SCRATCH_REG_2: u32 = 0x0885;
const CP_ALWAYS_ON_COUNTER: u32 = 0x0980;

/// The bit that gives `v` and itself an odd number of ones.
const fn parity(v: u32) -> u32 {
    (v.count_ones() + 1) & 1
}

/// The header of a write of `count` words to the registers from word `reg` on.
#[must_use]
pub const fn register_write(reg: u32, count: u8) -> u32 {
    let (reg, count) = (reg & 0x3_FFFF, (count & 0x7F) as u32);
    0x4000_0000 | parity(reg) << 27 | reg << 8 | parity(count) << 7 | count
}

/// The header of command `opcode` with `count` words after it.
#[must_use]
pub const fn command(opcode: u8, count: u16) -> u32 {
    let (op, count) = ((opcode & 0x7F) as u32, (count & 0x7FFF) as u32);
    0x7000_0000 | parity(op) << 23 | op << 16 | parity(count) << 15 | count
}

fn halves(v: u64) -> [u32; 2] {
    let b = v.to_le_bytes();
    [
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
    ]
}

/// The first packet after the command processor starts.
#[must_use]
pub fn me_init() -> Vec<u32> {
    alloc::vec![command(CP_ME_INIT, 8), 0x2F, 3, 0x2000_0000, 0, 0, 0, 0, 0]
}

/// The packet that takes the core out of secure mode.
#[must_use]
pub fn leave_secure_mode() -> Vec<u32> {
    alloc::vec![command(CP_SET_SECURE_MODE, 1), 0]
}

/// A process's table for the command processor to load before a submission's commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    /// The physical address of its root.
    pub root: u64,
    /// The host's own number for the process.
    pub context: u32,
}

/// A command buffer of a submission: its address in the process's table, and its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub at: u64,
    pub words: u32,
}

/// The packets of submission `seq` (03 §4.3): `switch` if the process is not the one whose table
/// is loaded, then the process's buffers between two readings of the counters, and last the
/// store of `seq` in the fence word, with the interrupt. `bookkeeping` is the bookkeeping
/// buffer's address for the core.
#[must_use]
pub fn submission(
    seq: u32,
    bookkeeping: u64,
    switch: Option<Table>,
    buffers: &[Buffer],
) -> Vec<u32> {
    let mut p = Vec::with_capacity(64 + 4 * buffers.len());
    if let Some(t) = switch {
        let [low, high] = halves(t.root);
        p.extend([command(CP_SET_PROTECTED_MODE, 1), 0]);
        p.extend([register_write(RBBM_PERFCTR_SRAM_INIT_CMD, 1), 1]);
        // Every process has the identifier 0: the bank's.
        p.extend([command(CP_SMMU_TABLE_UPDATE, 4), low, high & 0xFFFF, 0, 0]);
        let [at_low, at_high] = halves(bookkeeping + TABLE_AT);
        p.extend([
            command(CP_MEM_WRITE, 5),
            at_low,
            at_high,
            low,
            high,
            t.context,
        ]);
        p.extend([command(CP_EVENT_WRITE, 1), EVENT_CACHE_INVALIDATE]);
        p.extend([
            command(CP_WAIT_REG_MEM, 6),
            3,
            RBBM_PERFCTR_SRAM_INIT_STATUS,
            0,
            1,
            1,
            0,
        ]);
        p.extend([command(CP_SET_PROTECTED_MODE, 1), 1]);
    }
    let record = bookkeeping + STATISTICS_AT + 32 * u64::from(seq % STATISTICS_RECORDS);
    let counters = |p: &mut Vec<u32>, field: u64| {
        for (reg, at) in [
            (RBBM_PERFCTR_CP_0, field),
            (CP_ALWAYS_ON_COUNTER, field + 16),
        ] {
            let [low, high] = halves(record + at);
            // Two words, as one 64-bit value.
            p.extend([
                command(CP_REG_TO_MEM, 3),
                1 << 30 | 2 << 18 | reg,
                low,
                high,
            ]);
        }
    };
    counters(&mut p, 0);
    p.extend([command(CP_EVENT_WRITE, 1), EVENT_INVALIDATE_DEPTH]);
    p.extend([command(CP_EVENT_WRITE, 1), EVENT_INVALIDATE_COLOR]);
    for b in buffers {
        let [low, high] = halves(b.at);
        p.extend([
            command(CP_INDIRECT_BUFFER, 3),
            low,
            high,
            b.words & 0xF_FFFF,
        ]);
    }
    counters(&mut p, 8);
    p.extend([register_write(CP_SCRATCH_REG_2, 1), seq]);
    let [low, high] = halves(bookkeeping + FENCE_AT);
    p.extend([
        command(CP_EVENT_WRITE, 4),
        EVENT_INTERRUPT | EVENT_TIMESTAMP,
        low,
        high,
        seq,
    ]);
    p
}

/// The ring's memory, and the two words the command processor keeps for the host.
pub trait Memory {
    /// Stores word `index` (below [`WORDS`]) of the ring.
    fn write(&self, index: u32, value: u32);
    /// The read pointer as the command processor last stored it.
    fn shadow(&self) -> u32;
    fn set_shadow(&self, value: u32);
    /// The sequence number of the last finished submission.
    fn fence(&self) -> u32;
    fn set_fence(&self, value: u32);
    /// Orders what was stored before what follows, as the core sees it.
    fn barrier(&self);
}

/// The host's side of the ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ring {
    /// Where the next word goes.
    write: u32,
    /// The sequence number last given out.
    pub sequence: u32,
    /// The context whose table the command processor has loaded.
    pub loaded: Option<u32>,
}

/// The ring has no room, and the command processor takes nothing out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

impl Ring {
    /// As after a start of the core (03 §6 step 25): empty, no table loaded, and the fence no
    /// further than the numbers given out.
    pub fn restart(&mut self, m: &dyn Memory) {
        self.write = 0;
        self.loaded = None;
        if self.sequence.wrapping_sub(m.fence()) > u32::MAX / 2 {
            m.set_fence(self.sequence);
        }
        m.set_shadow(0);
    }

    /// The write pointer to publish.
    #[must_use]
    pub fn write_pointer(&self) -> u32 {
        self.write
    }

    /// The words free: one stays unused, so that a full ring does not look empty.
    #[must_use]
    pub fn free(&self, m: &dyn Memory) -> u32 {
        // What the core stored is not trusted to be inside the ring.
        (m.shadow() % WORDS + WORDS - 1 - self.write) % WORDS
    }

    /// Whether the command processor has taken everything.
    #[must_use]
    pub fn drained(&self, m: &dyn Memory) -> bool {
        m.shadow() == self.write
    }

    /// Puts `packets` in the ring. The caller then publishes [`Ring::write_pointer`].
    ///
    /// # Errors
    ///
    /// [`Full`], with nothing written.
    pub fn put(&mut self, m: &dyn Memory, packets: &[u32]) -> Result<(), Full> {
        if u32::try_from(packets.len()).map_or(true, |n| n > self.free(m)) {
            return Err(Full);
        }
        for &w in packets {
            m.write(self.write, w);
            self.write = (self.write + 1) % WORDS;
        }
        m.barrier();
        Ok(())
    }

    /// The next sequence number.
    pub fn next_sequence(&mut self) -> u32 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    /// Whether submission `seq` is finished, by the fence (in wrapping arithmetic).
    #[must_use]
    pub fn finished(m: &dyn Memory, seq: u32) -> bool {
        m.fence().wrapping_sub(seq) <= u32::MAX / 2
    }
}
