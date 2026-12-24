// SPDX-License-Identifier: MIT
// Copyright 2011 Advanced Micro Devices, Inc.
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! What the rings are given: the command processor's packets
//! (`gfx_v6_0.c`), and the two DMA engines' (`si_dma.c`), whose format is
//! their own.

use alloc::vec::Vec;

use super::graphics_tables::CLEAR_STATE;
use super::memory_hub::{HOST_READS, HOST_WRITES, INVALIDATE_REQUEST, base_register};

fn low(v: u64) -> u32 {
    (v & 0xffff_ffff) as u32
}

/// Bits 32 to 39: an address has no more.
fn high(v: u64) -> u32 {
    (v >> 32 & 0xff) as u32
}

/// Packets for the command processor.
pub mod command {
    use super::{
        CLEAR_STATE, HOST_READS, HOST_WRITES, INVALIDATE_REQUEST, Vec, base_register, high, low,
    };

    /// Opcodes.
    mod op {
        pub(super) const SET_BASE: u32 = 0x11;
        pub(super) const CLEAR_STATE: u32 = 0x12;
        pub(super) const CONTEXT_CONTROL: u32 = 0x28;
        pub(super) const INDIRECT_BUFFER_CONST: u32 = 0x31;
        pub(super) const WRITE_DATA: u32 = 0x37;
        pub(super) const WAIT_REG_MEM: u32 = 0x3c;
        pub(super) const INDIRECT_BUFFER: u32 = 0x3f;
        pub(super) const PFP_SYNC_ME: u32 = 0x42;
        pub(super) const SURFACE_SYNC: u32 = 0x43;
        pub(super) const ME_INITIALIZE: u32 = 0x44;
        pub(super) const EVENT_WRITE: u32 = 0x46;
        pub(super) const EVENT_WRITE_EOP: u32 = 0x47;
        pub(super) const PREAMBLE_CNTL: u32 = 0x4a;
        pub(super) const SET_CONFIG_REG: u32 = 0x68;
        pub(super) const SET_CONTEXT_REG: u32 = 0x69;
        pub(super) const SWITCH_BUFFER: u32 = 0x8b;
    }

    const CONFIG_START: u32 = 0x2000;
    const CONTEXT_START: u32 = 0xa000;
    /// `CP_COHER_CNTL2`, `PA_SC_RASTER_CONFIG` and `SCRATCH_REG0`.
    const COHERENCE2: u32 = 0x217a;
    const RASTER_CONFIG: u32 = 0xa0d4;
    pub const SCRATCH: u32 = 0x2140;
    /// What a ring's length is padded to, and an indirect buffer's.
    pub const RING_ALIGN: usize = 256;
    /// A packet of one word that does nothing.
    const FILLER: u32 = 0x8000_0000;

    const VGT_FLUSH: u32 = 36;
    /// `CACHE_FLUSH_AND_INV_TS_EVENT`, of event index 5.
    const END_OF_PIPE: u32 = 20 | 5 << 8;
    /// The first level and second level texture caches, and the shaders'
    /// constants and instructions.
    const READ_CACHES: u32 = 1 << 22 | 1 << 23 | 1 << 27 | 1 << 29;

    /// Which ring the packets are for: some differ.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        Graphics,
        Compute,
    }

    /// A packet of `body`.
    fn packet(out: &mut Vec<u32>, op: u32, body: &[u32]) {
        let count = u32::try_from(body.len()).unwrap_or(1) - 1;
        out.push(3 << 30 | (count & 0x3fff) << 16 | op << 8);
        out.extend_from_slice(body);
    }

    /// Fills up to a multiple of `align` words.
    pub fn pad(out: &mut Vec<u32>, align: usize) {
        out.resize(out.len().next_multiple_of(align), FILLER);
    }

    /// The first packets of the graphics ring, before the command processor
    /// is started.
    pub fn initialize(out: &mut Vec<u32>) {
        // Eight hardware contexts, by the last one's number.
        packet(out, op::ME_INITIALIZE, &[1, 0, 7, 1 << 16, 0, 0]);
        // The constant engine's partitions.
        packet(out, op::SET_BASE, &[3, 0xc000, 0xe000]);
    }

    fn context_registers(out: &mut Vec<u32>, first: u32, values: &[u32]) {
        let count = u32::try_from(values.len()).unwrap_or(0);
        out.push(3 << 30 | (count & 0x3fff) << 16 | op::SET_CONTEXT_REG << 8);
        out.push(first - CONTEXT_START);
        out.extend_from_slice(values);
    }

    const PREAMBLE_BEGIN: u32 = 2 << 28;
    const PREAMBLE_END: u32 = 3 << 28;

    /// The second packets: what a cleared context holds.
    pub fn clear_state(out: &mut Vec<u32>) {
        packet(out, op::PREAMBLE_CNTL, &[PREAMBLE_BEGIN]);
        for (first, values) in CLEAR_STATE {
            context_registers(out, first, values);
        }
        packet(out, op::PREAMBLE_CNTL, &[PREAMBLE_END]);
        packet(out, op::CLEAR_STATE, &[0]);
        context_registers(out, CONTEXT_START + 0x316, &[0xe, 0x10]);
    }

    /// The same for the run list controller, which has it from memory:
    /// with the rasterizer's configuration.
    pub fn clear_state_buffer(out: &mut Vec<u32>, raster_config: u32) {
        packet(out, op::PREAMBLE_CNTL, &[PREAMBLE_BEGIN]);
        packet(out, op::CONTEXT_CONTROL, &[1 << 31, 1 << 31]);
        for (first, values) in CLEAR_STATE {
            context_registers(out, first, values);
        }
        context_registers(out, RASTER_CONFIG, &[raster_config]);
        packet(out, op::PREAMBLE_CNTL, &[PREAMBLE_END]);
        packet(out, op::CLEAR_STATE, &[0]);
    }

    /// Writes `value` to [`SCRATCH`]: the ring test.
    pub fn write_scratch(out: &mut Vec<u32>, value: u32) {
        packet(out, op::SET_CONFIG_REG, &[SCRATCH - CONFIG_START, value]);
    }

    fn write_register(out: &mut Vec<u32>, kind: Kind, register: u32, value: u32) {
        let prefetch = u32::from(kind == Kind::Graphics);
        packet(out, op::WRITE_DATA, &[prefetch << 30, register, 0, value]);
    }

    /// Writes `words` to `address`, by the micro engine, and waits until
    /// they are there.
    pub fn write_memory(out: &mut Vec<u32>, address: u64, words: &[u32]) {
        /// Through the graphics block's own bus: the reference's name for it
        /// is "memory (sync - via GRBM)".
        const MEMORY: u32 = 1 << 8;
        const CONFIRM: u32 = 1 << 20;
        let mut body = Vec::with_capacity(3 + words.len());
        body.extend([MEMORY | CONFIRM, low(address) & !3, high(address)]);
        body.extend_from_slice(words);
        packet(out, op::WRITE_DATA, &body);
    }

    fn switch_buffer(out: &mut Vec<u32>) {
        packet(out, op::SWITCH_BUFFER, &[0]);
    }

    /// Waits until the word at `address` is `value`: an earlier fence of
    /// the same ring.
    pub fn wait_memory(out: &mut Vec<u32>, kind: Kind, address: u64, value: u32) {
        let prefetch = u32::from(kind == Kind::Graphics);
        let how = 3 | 1 << 4 | prefetch << 8;
        packet(
            out,
            op::WAIT_REG_MEM,
            &[how, low(address) & !3, high(address), value, u32::MAX, 4],
        );
        if kind == Kind::Graphics {
            switch_buffer(out);
            switch_buffer(out);
        }
    }

    /// Gives `context` the directory at `directory`, and empties the
    /// translation caches of it.
    pub fn set_directory(out: &mut Vec<u32>, kind: Kind, context: u32, directory: u64) {
        write_register(out, kind, base_register(context), low(directory >> 12));
        write_register(out, kind, INVALIDATE_REQUEST, 1 << context);
        packet(
            out,
            op::WAIT_REG_MEM,
            &[0, INVALIDATE_REQUEST, 0, 0, 0, 0x20],
        );
        if kind == Kind::Graphics {
            packet(out, op::PFP_SYNC_ME, &[0]);
            switch_buffer(out);
            switch_buffer(out);
        }
    }

    /// Makes what the processor wrote through its window on video memory
    /// visible to what follows.
    pub fn flush_host_writes(out: &mut Vec<u32>, kind: Kind) {
        write_register(out, kind, HOST_WRITES, 1);
    }

    /// Has the processor read video memory again after this.
    pub fn invalidate_host_reads(out: &mut Vec<u32>, kind: Kind) {
        write_register(out, kind, HOST_READS, 1);
    }

    /// Before a process's commands on the graphics ring: `switched` if the
    /// last were another's.
    pub fn context_control(out: &mut Vec<u32>, switched: bool) {
        if switched {
            packet(out, op::EVENT_WRITE, &[VGT_FLUSH]);
        }
        packet(out, op::CONTEXT_CONTROL, &[1 << 31, 0]);
    }

    /// Drops what the read caches hold.
    pub fn read_again(out: &mut Vec<u32>) {
        packet(out, op::SURFACE_SYNC, &[READ_CACHES, u32::MAX, 0, 10]);
    }

    /// Commands kept elsewhere.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Buffer {
        /// In `context`'s address space, of 4 bytes' alignment.
        pub address: u64,
        pub words: u32,
        pub context: u32,
        /// For the constant engine (the graphics ring has one).
        pub constant: bool,
    }

    /// Runs `buffer`. `switched` for the first on the graphics ring after
    /// another process's.
    pub fn run(out: &mut Vec<u32>, buffer: &Buffer, switched: bool) {
        if switched {
            switch_buffer(out);
        }
        packet(
            out,
            if buffer.constant {
                op::INDIRECT_BUFFER_CONST
            } else {
                op::INDIRECT_BUFFER
            },
            &[
                low(buffer.address) & !3,
                high(buffer.address),
                (buffer.words & 0xf_ffff) | (buffer.context & 15) << 24,
            ],
        );
    }

    /// Writes `value` (all of it, or its low word) to `address` when
    /// everything before is done and written back, and may interrupt.
    pub fn fence(out: &mut Vec<u32>, address: u64, value: u64, wide: bool, interrupt: bool) {
        packet(out, op::SET_CONFIG_REG, &[COHERENCE2 - CONFIG_START, 0]);
        read_again(out);
        let what = if wide { 2 << 29 } else { 1 << 29 };
        let tell = if interrupt { 2 << 24 } else { 0 };
        packet(
            out,
            op::EVENT_WRITE_EOP,
            &[
                END_OF_PIPE,
                low(address) & !3,
                high(address) | what | tell,
                low(value),
                (value >> 32) as u32,
            ],
        );
    }
}

/// Packets for the DMA engines.
pub mod dma {
    use super::{HOST_READS, HOST_WRITES, INVALIDATE_REQUEST, Vec, base_register, high, low};

    /// Opcodes.
    mod op {
        pub(super) const WRITE: u32 = 0x2;
        pub(super) const COPY: u32 = 0x3;
        pub(super) const INDIRECT_BUFFER: u32 = 0x4;
        pub(super) const FENCE: u32 = 0x6;
        pub(super) const TRAP: u32 = 0x7;
        pub(super) const REGISTER_WRITE: u32 = 0x9;
        pub(super) const FILL: u32 = 0xd;
        pub(super) const POLL: u32 = 0xe;
        pub(super) const NOP: u32 = 0xf;
    }

    /// What a ring's length is padded to, and an indirect buffer's.
    pub const RING_ALIGN: usize = 16;
    pub const BUFFER_ALIGN: usize = 8;
    /// The most one copy or fill moves.
    pub const MOST_BYTES: u32 = 0xf_fff8;
    const FILLER: u32 = op::NOP << 28;

    fn header(op: u32, count: u32) -> u32 {
        op << 28 | (count & 0xf_ffff)
    }

    /// Fills up to a multiple of `align` words.
    pub fn pad(out: &mut Vec<u32>, align: usize) {
        out.resize(out.len().next_multiple_of(align), FILLER);
    }

    /// Writes `words` to `address`: the ring test, and page tables.
    pub fn write(out: &mut Vec<u32>, address: u64, words: &[u32]) {
        let count = u32::try_from(words.len()).unwrap_or(0);
        out.extend([header(op::WRITE, count), low(address), high(address)]);
        out.extend_from_slice(words);
    }

    /// Copies `bytes`, in as many packets as it takes.
    pub fn copy(out: &mut Vec<u32>, mut from: u64, mut to: u64, mut bytes: u64) {
        while bytes > 0 {
            #[allow(clippy::cast_possible_truncation, reason = "at most MOST_BYTES")]
            let part = bytes.min(u64::from(MOST_BYTES)) as u32;
            out.extend([
                // Counted in bytes, not words.
                header(op::COPY, part) | 1 << 26,
                low(to),
                low(from),
                high(to),
                high(from),
            ]);
            from += u64::from(part);
            to += u64::from(part);
            bytes -= u64::from(part);
        }
    }

    /// Fills `bytes`, whole words, with `value`.
    pub fn fill(out: &mut Vec<u32>, mut to: u64, value: u32, mut bytes: u64) {
        while bytes > 0 {
            #[allow(clippy::cast_possible_truncation, reason = "at most MOST_BYTES")]
            let part = bytes.min(u64::from(MOST_BYTES)) as u32;
            out.extend([header(op::FILL, part / 4), low(to), value, high(to) << 16]);
            to += u64::from(part);
            bytes -= u64::from(part);
        }
    }

    fn write_register(out: &mut Vec<u32>, register: u32, value: u32) {
        out.extend([header(op::REGISTER_WRITE, 0), 0xf << 16 | register, value]);
    }

    /// Waits until the word at `address` is `value`.
    pub fn wait_memory(out: &mut Vec<u32>, address: u64, value: u32) {
        out.extend([
            header(op::POLL, 0) | 1 << 27,
            low(address),
            0xff << 16 | high(address),
            u32::MAX,
            value,
            3 << 28 | 0x20,
        ]);
    }

    /// Gives `context` the directory at `directory`, and empties the
    /// translation caches of it.
    pub fn set_directory(out: &mut Vec<u32>, context: u32, directory: u64) {
        write_register(out, base_register(context), low(directory >> 12));
        write_register(out, INVALIDATE_REQUEST, 1 << context);
        out.extend([
            header(op::POLL, 0),
            INVALIDATE_REQUEST,
            0xff << 16,
            1 << context,
            0,
            0x20,
        ]);
    }

    /// Makes what the processor wrote through its window on video memory
    /// visible to what follows.
    pub fn flush_host_writes(out: &mut Vec<u32>) {
        write_register(out, HOST_WRITES, 1);
    }

    /// Has the processor read video memory again after this.
    pub fn invalidate_host_reads(out: &mut Vec<u32>) {
        write_register(out, HOST_READS, 1);
    }

    /// Runs `words` of commands at `address` (of 32 bytes' alignment) in
    /// `context`'s address space. `out` starts where a multiple of 8 words
    /// of the ring does: the packet has to end on one.
    pub fn run(out: &mut Vec<u32>, address: u64, words: u32, context: u32) {
        while out.len() % 8 != 5 {
            out.push(FILLER);
        }
        out.extend([
            header(op::INDIRECT_BUFFER, 0) | (context & 15) << 20,
            low(address) & !0x1f,
            (words & 0xf_ffff) << 12 | high(address),
        ]);
    }

    /// Writes `value` (all of it, or its low word) to `address`, and may
    /// interrupt.
    pub fn fence(out: &mut Vec<u32>, address: u64, value: u64, wide: bool, interrupt: bool) {
        out.extend([
            header(op::FENCE, 0),
            low(address) & !3,
            high(address),
            low(value),
        ]);
        if wide {
            let second = address + 4;
            out.extend([
                header(op::FENCE, 0),
                low(second) & !3,
                high(second),
                (value >> 32) as u32,
            ]);
        }
        if interrupt {
            out.push(header(op::TRAP, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::command::{Buffer, Kind};
    use super::*;

    const AT: u64 = 0xff_0040_1000;

    /// The headers of a stream, each packet's length followed: a wrong
    /// count shows as a wrong header after it.
    fn opcodes(mut words: &[u32]) -> Vec<u32> {
        let mut seen = Vec::new();
        while let Some(header) = words.first() {
            if *header == 0x8000_0000 {
                words = &words[1..];
                continue;
            }
            assert_eq!(header >> 30, 3, "not a header: {header:#x}");
            seen.push(header >> 8 & 0xff);
            words = &words[(header >> 16 & 0x3fff) as usize + 2..];
        }
        seen
    }

    #[test]
    fn the_first_packets_are_the_references_words() {
        let mut out = Vec::new();
        command::initialize(&mut out);
        assert_eq!(
            out,
            [
                0xc005_4400,
                1,
                0,
                7,
                0x1_0000,
                0,
                0,
                0xc002_1100,
                3,
                0xc000,
                0xe000
            ]
        );
        let mut out = Vec::new();
        command::clear_state(&mut out);
        assert_eq!(out.len(), 906);
        assert_eq!(
            opcodes(&out),
            [
                0x4a, 0x69, 0x69, 0x69, 0x69, 0x69, 0x69, 0x69, 0x4a, 0x12, 0x69
            ]
        );
        let mut out = Vec::new();
        command::clear_state_buffer(&mut out, 0x2a00_1260);
        // `gfx_v6_0_get_csb_size`.
        assert_eq!(out.len(), 2 + 3 + 896 + 3 + 2 + 2);
        assert_eq!(out[out.len() - 6..][..2], [0xd4, 0x2a00_1260]);
        opcodes(&out);
    }

    #[test]
    fn a_submissions_packets_follow_on() {
        for kind in [Kind::Graphics, Kind::Compute] {
            let graphics = kind == Kind::Graphics;
            let mut out = Vec::new();
            command::wait_memory(&mut out, kind, AT, 6);
            command::set_directory(&mut out, kind, 2, 0xf4_0010_0000);
            if graphics {
                command::context_control(&mut out, true);
            }
            let buffer = Buffer {
                address: 0x12_3456_7000,
                words: 64,
                context: 2,
                constant: false,
            };
            command::run(&mut out, &buffer, graphics);
            command::fence(&mut out, AT, 0x1_0000_0007, true, true);
            let want: &[u32] = if graphics {
                &[
                    0x3c, 0x8b, 0x8b, 0x37, 0x37, 0x3c, 0x42, 0x8b, 0x8b, 0x46, 0x28, 0x8b, 0x3f,
                    0x68, 0x43, 0x47,
                ]
            } else {
                &[0x3c, 0x37, 0x37, 0x3c, 0x3f, 0x68, 0x43, 0x47]
            };
            assert_eq!(opcodes(&out), want);
        }
    }

    #[test]
    fn the_fence_and_the_buffers_words_are_the_references() {
        let mut out = Vec::new();
        command::fence(&mut out, AT, 7, false, true);
        assert_eq!(
            out,
            [
                0xc001_6800,
                0x17a,
                0,
                0xc003_4300,
                0x28c0_0000,
                0xffff_ffff,
                0,
                10,
                0xc004_4700,
                0x514,
                0x40_1000,
                0x2200_00ff,
                7,
                0
            ]
        );
        let mut out = Vec::new();
        let buffer = Buffer {
            address: 0x12_3456_7004,
            words: 9,
            context: 3,
            constant: true,
        };
        command::run(&mut out, &buffer, false);
        assert_eq!(out, [0xc002_3100, 0x3456_7004, 0x12, 0x300_0009]);
    }

    #[test]
    fn the_dma_packets_words_are_the_references() {
        let mut out = Vec::new();
        dma::write(&mut out, AT, &[0xdead_beef]);
        assert_eq!(out, [0x2000_0001, 0x40_1000, 0xff, 0xdead_beef]);
        let mut out = Vec::new();
        dma::run(&mut out, 0x12_3456_7020, 8, 3);
        assert_eq!(out[..5], [0xf000_0000; 5]);
        assert_eq!(out[5..], [0x4030_0000, 0x3456_7020, 0x8012]);
        let mut out = Vec::new();
        dma::fence(&mut out, AT, 0x2_0000_0001, true, true);
        assert_eq!(
            out,
            [
                0x6000_0000,
                0x40_1000,
                0xff,
                1,
                0x6000_0000,
                0x40_1004,
                0xff,
                2,
                0x7000_0000
            ]
        );
    }

    #[test]
    fn long_copies_and_fills_are_split() {
        let most = u64::from(dma::MOST_BYTES);
        let mut out = Vec::new();
        dma::copy(&mut out, 0x1000, 0xf4_0000_0000, most + 16);
        assert_eq!(out.len(), 10);
        assert_eq!(out[..5], [0x340f_fff8, 0, 0x1000, 0xf4, 0]);
        assert_eq!(out[5..], [0x3400_0010, 0xf_fff8, 0x10_0ff8, 0xf4, 0]);
        let mut out = Vec::new();
        dma::fill(&mut out, 0xf4_0000_0000, 5, most + 4);
        assert_eq!(out[..4], [0xd003_fffe, 0, 5, 0xf4_0000]);
        assert_eq!(out[4..], [0xd000_0001, 0xf_fff8, 5, 0xf4_0000]);
    }
}
