// SPDX-License-Identifier: BSD-2-Clause
//! The codec's own processor: the registers that start its firmware once the secure world has
//! loaded it, those that say what it wants, and the quiet it needs before its power goes
//! (01 §5, §6.1 steps 5 to 8, §6.2, §6.3).
//!
//! Everything here is for a codec whose power [`crate::power::up`] gave.

use crate::power::{self, Io, Reg, Stuck};

/// The firmware's image on every board with the SoC, by its name in linux-firmware.
pub const FIRMWARE: &str = "qcom/vpu/vpu20_p4_gen2_s6.mbn";

/// The bus addresses the secure world keeps for protected content once the firmware runs,
/// and the part of them not for pictures: base and length. Memory shared with the firmware is
/// above them.
pub const PROTECTED: (u32, u32) = (0, 0x2580_0000);
pub const PROTECTED_NOT_PICTURES: (u32, u32) = (0x0100_0000, 0x2480_0000);
/// The first bus address the codec cannot reach.
pub const REACH: u64 = 0xE000_0000;

// The processor's control and status.
const INTERRUPT_CLEAR: Reg = Reg::Video(0xA_001C);
const INIT: Reg = Reg::Video(0xA_0048);
const STATUS: Reg = Reg::Video(0xA_004C);
const QUEUES_VALID: Reg = Reg::Video(0xA_0050);
const QUEUES_ADDRESS: Reg = Reg::Video(0xA_0054);
const IDLE: Reg = Reg::Video(0xA_0058);
const FAILURE_ADDRESS: Reg = Reg::Video(0xA_005C);
const SHARED_ADDRESS: Reg = Reg::Video(0xA_0064);
const SHARED_SIZE: Reg = Reg::Video(0xA_0068);
const HOST_INTERRUPT_ENABLE: Reg = Reg::Video(0xA_0148);
const DOORBELL: Reg = Reg::Video(0xA_0150);
const BRIDGE_RESET: Reg = Reg::Video(0xA_0160);
const POWER_MANAGER_HANDSHAKE: Reg = Reg::Video(0xA_0168);
// The wrapper.
const WRAPPER_CLOCKS: Reg = Reg::Video(0xB_0004);
const INTERRUPT_STATUS: Reg = Reg::Video(0xB_000C);
const INTERRUPT_MASK: Reg = Reg::Video(0xB_0010);
const PROCESSOR_CLOCK: Reg = Reg::Video(0xB_0024);
const CORE_CLOCK_PARK: Reg = Reg::Video(0xB_0050);
const DEBUG_BRIDGE_CONTROL: Reg = Reg::Video(0xB_0078);
const DEBUG_BRIDGE_STATUS: Reg = Reg::Video(0xB_007C);
const PROCESSOR_BUS_CONTROL: Reg = Reg::Video(0xB_0080);
const PROCESSOR_BUS_STATUS: Reg = Reg::Video(0xB_0084);
const CORE_POWER: Reg = Reg::Video(0xB_0188);
const SPARE: Reg = Reg::Video(0xB_01A8);
// The secure wrapper.
const SECURE_INTERRUPT_STATUS: Reg = Reg::Video(0xC_0010);
const SECURE_BUS_CLOCK: Reg = Reg::Video(0xC_0034);
const SECURE_FIFO_RESET: Reg = Reg::Video(0xC_0038);
// The engines' bus, and the part that is always on.
const ENGINE_BUS_FLUSH: Reg = Reg::Video(0x115C);
const ENGINE_BUS_RESET: Reg = Reg::Video(0x1_F000);
const ENGINE_BUS_RESET_DONE: Reg = Reg::Video(0x1_F004);
const ENGINE_BUS_CONTROL: Reg = Reg::Video(0xE_0004);
const ENGINE_BUS_STATUS: Reg = Reg::Video(0xE_0008);

/// The status: the firmware runs; and the bits of which any says it failed.
const RUNS: u32 = 1 << 0;
const FAILED: u32 = 0xFE;
/// The interrupts: a message from the firmware, and its watchdog.
const MESSAGE: u32 = 1 << 2;
const WATCHDOG: u32 = 1 << 3;
const SECURE_WATCHDOG: u32 = 1 << 4;
/// The doorbell's bit for the host.
const RING: u32 = 1 << 16;
/// The firmware is idle: any of these.
const IDLE_BITS: u32 = 0x38;
/// The core's domain is off.
const CORE_IS_OFF: u32 = 1 << 1;
/// In the failure buffer's address: the kind of the host's processors.
const HOST_KIND: u32 = 1;

/// How long the firmware may take to start, and how often it is looked at, in microseconds.
const START_US: u32 = 100_000;
const START_STEP_US: u32 = 100;
/// How long it may take to go idle, and a handshake to be answered.
const IDLE_US: u32 = 15_000;
const HANDSHAKE_US: u32 = 1000;

/// Where the memory shared with the firmware is, as the codec sees it: the queues, which start
/// with their table, and the buffer it writes its reason for failing to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub queues: u32,
    pub queues_bytes: u32,
    pub failure: u32,
}

/// Why the firmware does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// It said so, with this status: its reason is in the failure buffer.
    Status(u32),
    /// It said nothing in time; the status last read.
    Silent(u32),
}

/// Starts the firmware the secure world loaded, and waits until it says that it runs.
///
/// # Errors
/// What it said instead.
pub fn start(io: &dyn Io, m: &Memory) -> Result<(), Failed> {
    io.write(WRAPPER_CLOCKS, 0);
    io.write(PROCESSOR_CLOCK, 0);
    let mask = io.read(INTERRUPT_MASK);
    io.write(INTERRUPT_MASK, mask & !(MESSAGE | WATCHDOG));
    io.write(HOST_INTERRUPT_ENABLE, 1);
    io.write(POWER_MANAGER_HANDSHAKE, 0);
    io.write(SHARED_ADDRESS, m.queues);
    io.write(SHARED_SIZE, m.queues_bytes);
    io.write(QUEUES_ADDRESS, m.queues);
    io.write(QUEUES_VALID, 1);
    io.write(FAILURE_ADDRESS, m.failure | HOST_KIND);
    io.barrier();
    io.write(INIT, 1);
    let mut status = 0;
    for _ in 0..START_US / START_STEP_US {
        status = io.read(STATUS);
        if status & FAILED != 0 {
            return Err(Failed::Status(status));
        }
        if status & RUNS != 0 {
            return Ok(());
        }
        io.delay_us(START_STEP_US);
    }
    Err(Failed::Silent(status))
}

/// Leaves the core's domain to the firmware, which switches it as it has work: after
/// [`start`].
pub fn hand_over(io: &dyn Io) {
    power::core_by_hardware(io, true);
    io.write(SPARE, 0);
}

/// Tells the firmware that the command queue has something for it.
pub fn ring(io: &dyn Io) {
    io.write(DOORBELL, RING);
}

/// What the codec's interrupt is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupt {
    /// The firmware has written to its queues.
    pub messages: bool,
    /// The firmware has failed: its reason is in the failure buffer.
    pub failed: bool,
}

/// Reads what the codec wants and takes the interrupt back. Also for a caller that polls.
pub fn interrupt(io: &dyn Io) -> Interrupt {
    let status = io.read(INTERRUPT_STATUS);
    io.write(INTERRUPT_CLEAR, 1);
    let failed = status & WATCHDOG != 0
        || io.read(SECURE_INTERRUPT_STATUS) & SECURE_WATCHDOG != 0
        || io.read(STATUS) & FAILED != 0;
    Interrupt {
        messages: status & MESSAGE != 0,
        failed,
    }
}

/// The text the firmware left in its failure buffer, whose bytes `byte` reads: after a length
/// of four bytes, up to the first zero. Returns how much of `out` it fills.
pub fn reason(bytes: usize, byte: &dyn Fn(usize) -> u8, out: &mut [u8]) -> usize {
    let mut n = 0;
    for at in 4..bytes {
        let b = byte(at);
        if b == 0 || n == out.len() {
            break;
        }
        // Printable, whatever it wrote.
        out[n] = if b.is_ascii_graphic() || b == b' ' {
            b
        } else {
            b'.'
        };
        n += 1;
    }
    n
}

fn handshake(io: &dyn Io, r: Reg, mask: u32, want: u32, what: &'static str) -> Result<(), Stuck> {
    for _ in 0..HANDSHAKE_US {
        if io.read(r) & mask == want {
            return Ok(());
        }
        io.delay_us(1);
    }
    Err(Stuck(what))
}

/// Takes the clocks and the power from a codec whose firmware was started: the firmware is
/// given time to go idle, each bus is asked to stop before what clocks it goes, and then all
/// is as [`power::down`] does it. Goes on past what does not come, and returns the first such
/// thing.
///
/// # Errors
/// The first step that did not come.
pub fn stop(io: &dyn Io) -> Result<(), Stuck> {
    // Gone on without: a firmware that failed never says it is idle.
    for _ in 0..IDLE_US / 100 {
        if io.read(IDLE) & IDLE_BITS != 0 {
            break;
        }
        io.delay_us(100);
    }
    // The core's domain is the driver's again, and on, for what follows.
    power::core_by_hardware(io, false);
    io.delay_us(1);
    let core_on = power::core_domain_on(io);
    let mut engines = Ok(());
    if io.read(CORE_POWER) & CORE_IS_OFF == 0 {
        io.write(CORE_CLOCK_PARK, 1);
        let _ = io.read(ENGINE_BUS_FLUSH);
        io.write(ENGINE_BUS_RESET, 3);
        let set = handshake(io, ENGINE_BUS_RESET_DONE, 3, 3, "the engines' bus reset");
        io.write(ENGINE_BUS_RESET, 0);
        let cleared = handshake(
            io,
            ENGINE_BUS_RESET_DONE,
            u32::MAX,
            0,
            "the engines' bus reset ending",
        );
        engines = set.and(cleared);
    }
    for v in [3, 2, 0] {
        io.write(BRIDGE_RESET, v);
    }
    let core = power::core_off(io);

    io.write(POWER_MANAGER_HANDSHAKE, 3);
    let v = io.read(ENGINE_BUS_CONTROL);
    io.write(ENGINE_BUS_CONTROL, v | 1);
    let engine_bus = handshake(io, ENGINE_BUS_STATUS, 1, 1, "the engines' bus going idle");
    let v = io.read(PROCESSOR_BUS_CONTROL);
    io.write(PROCESSOR_BUS_CONTROL, v | 1);
    let processor_bus = handshake(
        io,
        PROCESSOR_BUS_STATUS,
        1,
        1,
        "the processor's bus going idle",
    );
    io.write(DEBUG_BRIDGE_CONTROL, 0);
    let bridge = handshake(
        io,
        DEBUG_BRIDGE_STATUS,
        u32::MAX,
        0,
        "the debug bridge going idle",
    );
    io.write(SECURE_BUS_CLOCK, 3);
    io.write(SECURE_FIFO_RESET, 1);
    io.write(SECURE_FIFO_RESET, 0);
    let controller = power::controller_off(io);
    core_on
        .and(engines)
        .and(core)
        .and(engine_bus)
        .and(processor_bus)
        .and(bridge)
        .and(controller)
}
