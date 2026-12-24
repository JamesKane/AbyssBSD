// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The graphics block (`gfx_v6_0.c`): its configuration for this chip's
//! shape, and its run list controller, which saves, clears and restores the
//! registers of a context. [`super::command_ring`] is given work after both.

use alloc::vec::Vec;

use super::firmware::Image;
use super::graphics_tables::{SAVE_RESTORE, TILE_MODES};
use super::packets::command;
use super::survey::RUN_LIST_CONTROL;
use crate::regs::Window;

/// Dword indices.
mod reg {
    pub(super) const MEMORY_SHAPE: u32 = 0x9d8;
    pub(super) const MEMORY_MISC: u32 = 0xa80;
    pub(super) const HOST_PATH_CNTL: u32 = 0xb00;
    /// `GRBM_GFX_INDEX`: which of the units the next accesses reach.
    pub(super) const SELECT: u32 = 0x200b;
    pub(super) const GRBM_SOFT_RESET: u32 = 0x2008;
    /// Where the addresses' configuration is held: the graphics block, the
    /// display (two), the host data path and the two DMA engines.
    pub(super) const ADDRESS_CONFIG: [u32; 6] = [0x263e, 0x2f5, 0x300, 0xbd2, 0x342e, 0x362e];
    pub(super) const TILE_MODE0: u32 = 0x2644;
    pub(super) const RASTER_CONFIG: u32 = 0xa0d4;
    /// The units fused off, and those a driver turned off.
    pub(super) const BACKENDS_OFF: [u32; 2] = [0x263d, 0x26df];
    pub(super) const COMPUTE_UNITS_OFF: [u32; 2] = [0x226f, 0x2270];
    pub(super) const THREAD_MGMT_3: u32 = 0x243a;
    pub(super) const SX_DEBUG_1: u32 = 0x2418;
    pub(super) const LOAD_BALANCE_UNITS: u32 = 0x24d5;
    /// `CP_INT_CNTL_RING0`, and `DB_DEPTH_INFO`, read to have the block
    /// look.
    pub(super) const INTERRUPTS: u32 = 0x306a;
    pub(super) const DEPTH_INFO: u32 = 0xa00f;
    pub(super) const LOAD_BALANCE: u32 = 0x30c3;
    pub(super) const SAVE_BASE: u32 = 0x30c4;
    pub(super) const CLEAR_BASE: u32 = 0x30c8;
    pub(super) const UCODE_ADDR: u32 = 0x30cb;
    pub(super) const UCODE_DATA: u32 = 0x30cc;
    pub(super) const RUN_LIST_STATUS: u32 = 0x30d3;
    pub(super) const SERDES_BUSY: [u32; 2] = [0x3119, 0x311a];
    /// Which units, by two masks, and what they are told.
    pub(super) const SERDES_MASKS: [u32; 2] = [0x3115, 0x3116];
    pub(super) const SERDES_WRITE: u32 = 0x3117;
    /// `CGTS_SM_CTRL_REG`, `CP_MEM_SLP_CNTL`, `RLC_CGTT_MGCG_OVERRIDE`,
    /// `RLC_CGCG_CGLS_CTRL` and `CB_CGTT_SCLK_CTRL`.
    pub(super) const SHADER_GATING: u32 = 0x2454;
    pub(super) const COMMAND_SLEEP: u32 = 0x3079;
    pub(super) const FINE_OVERRIDE: u32 = 0x3100;
    pub(super) const COARSE: u32 = 0x3101;
    pub(super) const COLOR_GATING: u32 = 0x2698;
}

/// The chip's shape: shader engines, arrays in each, and what each array
/// has.
pub const ENGINES: usize = 2;
pub const ARRAYS: usize = 2;
pub const COMPUTE_UNITS: u32 = 8;
const BACKENDS: u32 = 2;
/// Every engine, array and instance.
const ALL: u32 = 0xe000_0000;

/// `RASTER_CONFIG` with every backend there.
const RASTER_CONFIG: u32 = 0x2a00_1260;
/// The addresses' configuration (`TAHITI_GB_ADDR_CONFIG_GOLDEN`, two shader
/// engines), without the memory's row size.
const ADDRESS_CONFIG: u32 = 0x0201_1003 | 1 << 12;
/// How long the reference waits, in microseconds.
const TIMEOUT_US: u32 = 100_000;

/// Why the block was not configured. It is left part way and is not to be
/// given work; the choice of units is put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The memory's rows are not 2 KiB, which the tiling table is for:
    /// `MC_ARB_RAMCFG`.
    MemoryShape(u32),
    /// Not every render backend is there: which are, 2 bits for each array.
    /// The D700 has all eight, and the rasterizer is configured for that.
    Backends(u32),
}

/// What was found and configured, much of which user programs ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub memory_shape: u32,
    pub address_config: u32,
    /// The render backends there are, 2 bits for each array.
    pub backends: u32,
    /// The registers each array's come from: those fused off, and those a
    /// driver turned off.
    pub backends_off: [[[u32; 2]; ARRAYS]; ENGINES],
    /// `PA_SC_RASTER_CONFIG` read back from each array.
    pub raster_config: [[u32; ARRAYS]; ENGINES],
    /// The compute units there are in each array.
    pub compute_units: [[u32; ARRAYS]; ENGINES],
}

impl Config {
    /// How many compute units there are.
    #[must_use]
    pub fn compute_unit_count(&self) -> u32 {
        self.compute_units
            .iter()
            .flatten()
            .map(|u| u.count_ones())
            .sum()
    }

    /// The tiling modes the block was given.
    #[must_use]
    pub fn tile_modes(&self) -> &'static [u32; 32] {
        &TILE_MODES
    }
}

/// The arrays in order, each with its choice for [`reg::SELECT`].
fn arrays() -> impl Iterator<Item = (usize, usize, u32)> {
    (0u32..).zip(0..ENGINES).flat_map(|(e, engine)| {
        (0u32..)
            .zip(0..ARRAYS)
            .map(move |(a, array)| (engine, array, 1 << 30 | e << 16 | a << 8))
    })
}

/// Whether the tiling table is for memory of this `MC_ARB_RAMCFG`: rows of
/// 2 KiB.
#[must_use]
pub fn takes_memory(shape: u32) -> bool {
    shape >> 6 & 3 == 1
}

/// Configures the block (`gfx_v6_0_constants_init`).
///
/// # Errors
///
/// [`Error`].
pub fn configure(registers: &dyn Window, delay_us: &dyn Fn(u64)) -> Result<Config, Error> {
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);

    // The registers' own bus: its timeout, its interrupts, and the
    // processor's way to video memory open.
    write(0x2000, 0xff);
    write(0x3a8, 1);
    write(0x3aa, 1);
    write(0x1524, 3);

    let memory_shape = read(reg::MEMORY_SHAPE);
    if !takes_memory(memory_shape) {
        return Err(Error::MemoryShape(memory_shape));
    }
    let address_config = ADDRESS_CONFIG | 1 << 28;
    for r in reg::ADDRESS_CONFIG {
        write(r, address_config);
    }
    for (r, mode) in (reg::TILE_MODE0..).zip(TILE_MODES) {
        write(r, mode);
    }

    let mut backends = 0;
    for (place, (_, _, select)) in arrays().enumerate() {
        write(reg::SELECT, select);
        let [fused, chosen] = reg::BACKENDS_OFF.map(read);
        let there = !((fused | chosen) >> 16) & ((1 << BACKENDS) - 1);
        backends |= there << (place * BACKENDS as usize);
    }
    write(reg::SELECT, ALL);
    if backends != (1 << (ENGINES * ARRAYS * BACKENDS as usize)) - 1 {
        return Err(Error::Backends(backends));
    }
    write(reg::RASTER_CONFIG, RASTER_CONFIG);
    let mut raster_config = [[0; ARRAYS]; ENGINES];
    let mut backends_off = [[[0; 2]; ARRAYS]; ENGINES];
    for (engine, array, select) in arrays() {
        write(reg::SELECT, select);
        backends_off[engine][array] = reg::BACKENDS_OFF.map(read);
        raster_config[engine][array] = read(reg::RASTER_CONFIG);
    }
    write(reg::SELECT, ALL);

    let units = || {
        let [fused, chosen] = reg::COMPUTE_UNITS_OFF.map(read);
        !((fused | chosen) >> 16) & ((1 << COMPUTE_UNITS) - 1)
    };
    // One unit of each array is kept from some of the work. The reference
    // means the first there is, but passes over some if unit 0 is not there.
    for (_, _, select) in arrays() {
        write(reg::SELECT, select);
        let threads = read(reg::THREAD_MGMT_3);
        let there = units();
        if there != 0 {
            write(reg::THREAD_MGMT_3, threads & !(1 << there.trailing_zeros()));
        }
    }
    write(reg::SELECT, ALL);
    let mut compute_units = [[0; ARRAYS]; ENGINES];
    for (engine, array, select) in arrays() {
        write(reg::SELECT, select);
        compute_units[engine][array] = units();
    }
    write(reg::SELECT, ALL);

    // The queues' thresholds.
    write(0x21d8, 0x2b << 8 | 0x16);
    write(0x21d9, 0x60 << 8 | 0x30);
    write(reg::SX_DEBUG_1, read(reg::SX_DEBUG_1));
    write(0x244f, 4);
    // The scan converter's queues: primitives in front and behind, tiles of
    // the coarse and the early depth tests.
    write(0x22f3, 0x130 << 23 | 0x30 << 15 | 0x100 << 6 | 0x20);
    write(0x225d, 1);
    write(0x21ff, 0);
    write(0x2300, 0);
    write(0x22c9, 0xff << 16 | 0xfff);
    write(0x2231, 3 << 6 | 2);
    write(0x2235, 0x10);
    write(0x22c4, 0);
    // The colour blocks' performance counters.
    for r in 0x2688..=0x268f {
        write(r, 0);
    }
    write(reg::HOST_PATH_CNTL, read(reg::HOST_PATH_CNTL));
    write(0x2285, 3 << 1 | 1);
    delay_us(50);

    Ok(Config {
        memory_shape,
        address_config,
        backends,
        backends_off,
        raster_config,
        compute_units,
    })
}

/// The memory the run list controller is given: both of 256 bytes'
/// alignment, by the memory controller's address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunListMemory {
    /// Where it saves registers: [`SAVE_BYTES`], holding [`save_list`].
    pub save: u64,
    /// The cleared state: [`clear_state_block`].
    pub clear: u64,
}

pub const SAVE_BYTES: usize = SAVE_RESTORE.len() * 4;

/// What [`RunListMemory::save`] starts with.
#[must_use]
pub fn save_list() -> &'static [u32] {
    &SAVE_RESTORE
}

/// The cleared state's block, to be at the memory controller's address
/// `address`: where the packets are and how many words, then, from byte 256,
/// the packets.
#[must_use]
pub fn clear_state_block(address: u64, config: &Config) -> Vec<u32> {
    let mut packets = Vec::new();
    command::clear_state_buffer(&mut packets, config.raster_config[0][0]);
    let at = address + 256;
    let mut block = Vec::with_capacity(64 + packets.len());
    #[allow(clippy::cast_possible_truncation, reason = "the halves")]
    block.extend([(at >> 32) as u32, at as u32]);
    block.push(u32::try_from(packets.len()).unwrap_or(0));
    block.resize(64, 0);
    block.append(&mut packets);
    block
}

/// The block's idle and busy interrupts, by which the run list controller
/// knows when to act: on, or off and the block quiet. The reference does not
/// look at whether it became quiet, and on the Mac Pro it does not once the
/// run list controller runs; this says.
pub(super) fn idle_interrupts(registers: &dyn Window, delay_us: &dyn Fn(u64), on: bool) -> bool {
    const BITS: u32 = 1 << 19 | 1 << 20;
    let read = |r: u32| registers.read32(r as usize * 4);
    let held = read(reg::INTERRUPTS);
    let value = if on { held | BITS } else { held & !BITS };
    registers.write32(reg::INTERRUPTS as usize * 4, value);
    if on {
        return true;
    }
    read(reg::DEPTH_INFO);
    for _ in 0..TIMEOUT_US {
        // Clocked and powered; neither asleep nor busy with a list.
        if read(reg::RUN_LIST_STATUS) & 0xf == 0b0110 {
            return true;
        }
        delay_us(1);
    }
    false
}

fn wait_zero(registers: &dyn Window, delay_us: &dyn Fn(u64), register: u32) -> bool {
    for _ in 0..TIMEOUT_US {
        if registers.read32(register as usize * 4) == 0 {
            return true;
        }
        delay_us(1);
    }
    false
}

/// Stops the run list controller. Returns whether everything became quiet.
pub fn stop_run_list(registers: &dyn Window, delay_us: &dyn Fn(u64)) -> bool {
    registers.write32(RUN_LIST_CONTROL as usize * 4, 0);
    let quiet = idle_interrupts(registers, delay_us, false);
    let [first, second] = reg::SERDES_BUSY.map(|r| wait_zero(registers, delay_us, r));
    quiet && first && second
}

/// Sets the block's clock gating as the reference leaves it
/// (`gfx_v6_0_set_clockgating_state`): each unit's clock stops when it has
/// no work, and the whole block's does not. The golden settings turn the
/// second on, which the reference does not support on this chip.
///
/// This reads the run list controller's status, which after a translation
/// fault is not to be done.
pub(super) fn gate_clocks(registers: &dyn Window, delay_us: &dyn Fn(u64)) {
    const RUNS: u32 = 1;
    const COARSE_ON: u32 = 0b11;
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    let change = |r: u32, to: &dyn Fn(u32) -> u32| {
        let held = read(r);
        if to(held) != held {
            write(r, to(held));
        }
    };

    idle_interrupts(registers, delay_us, false);
    change(reg::SHADER_GATING, &|_| 0x9694_0200);
    change(reg::COMMAND_SLEEP, &|v| v | 1);
    change(reg::FINE_OVERRIDE, &|v| v & !0x3f);
    // The units are told with the controller halted.
    let control = read(RUN_LIST_CONTROL);
    if control & RUNS != 0 {
        write(RUN_LIST_CONTROL, control & !RUNS);
        for r in reg::SERDES_BUSY {
            wait_zero(registers, delay_us, r);
        }
    }
    for mask in reg::SERDES_MASKS {
        write(mask, u32::MAX);
    }
    write(reg::SERDES_WRITE, 0x00d0_00ff);
    change(RUN_LIST_CONTROL, &|_| control);

    idle_interrupts(registers, delay_us, false);
    for _ in 0..4 {
        read(reg::COLOR_GATING);
    }
    change(reg::COARSE, &|v| v & !COARSE_ON);
    idle_interrupts(registers, delay_us, true);
}

/// Loads the run list controller and starts it (`gfx_v6_0_rlc_resume`).
pub fn start_run_list(
    registers: &dyn Window,
    delay_us: &dyn Fn(u64),
    firmware: &Image<'_>,
    memory: &RunListMemory,
) {
    let read = |r: u32| registers.read32(r as usize * 4);
    let write = |r: u32, v: u32| registers.write32(r as usize * 4, v);
    #[allow(clippy::cast_possible_truncation, reason = "40-bit addresses")]
    let block = |address: u64| (address >> 8) as u32;

    stop_run_list(registers, delay_us);
    for in_reset in [true, false] {
        const RUN_LIST: u32 = 1 << 2;
        let held = read(reg::GRBM_SOFT_RESET);
        write(
            reg::GRBM_SOFT_RESET,
            if in_reset {
                held | RUN_LIST
            } else {
                held & !RUN_LIST
            },
        );
        delay_us(50);
    }
    write(reg::SAVE_BASE, block(memory.save));
    write(reg::CLEAR_BASE, block(memory.clear));
    // No run list, no load balancing, for every unit.
    write(0x30c1, 0);
    write(0x30c2, 0);
    write(reg::LOAD_BALANCE, 0);
    write(0x30c5, u32::MAX);
    write(0x30c6, 0);
    write(0x3107, u32::MAX);
    write(0x30d1, 0);
    write(0x30d2, 0);
    for (index, word) in (0..).zip(firmware.words()) {
        write(reg::UCODE_ADDR, index);
        write(reg::UCODE_DATA, word);
    }
    write(reg::UCODE_ADDR, 0);
    // Load balancing is for DDR3, which has kind 0xb here.
    let ddr3 = read(reg::MEMORY_MISC) >> 28 == 0xb;
    write(
        reg::LOAD_BALANCE,
        read(reg::LOAD_BALANCE) & !1 | u32::from(ddr3),
    );
    if !ddr3 {
        write(reg::SELECT, ALL);
        write(reg::LOAD_BALANCE_UNITS, 0xff);
    }
    write(RUN_LIST_CONTROL, 1);
    idle_interrupts(registers, delay_us, true);
    delay_us(50);
}
