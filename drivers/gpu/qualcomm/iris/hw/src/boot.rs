// SPDX-License-Identifier: BSD-2-Clause
//! The codec's own processor: the registers that start its firmware once the secure world has
//! loaded it, and those that say what it wants (01 §5, §6.1 steps 4 to 8, §6.2). Taking its
//! power again needs the secure world's shutdown call first (§6.5), which nothing here makes.
//!
//! Everything here is for a codec whose power [`crate::power::up`] gave.

use crate::power::{self, Io, Reg};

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
/// Written after the start.
const STARTED_BY_HOST: Reg = Reg::Video(0xA_0058);
const FAILURE_ADDRESS: Reg = Reg::Video(0xA_005C);
const SHARED_ADDRESS: Reg = Reg::Video(0xA_0064);
const SHARED_SIZE: Reg = Reg::Video(0xA_0068);
const HOST_INTERRUPT_ENABLE: Reg = Reg::Video(0xA_0148);
const DOORBELL: Reg = Reg::Video(0xA_0150);
const POWER_MANAGER_HANDSHAKE: Reg = Reg::Video(0xA_0168);
// The wrapper.
/// The bridge to the core: bit 0 resets it, bit 1 keeps the hardware from resetting it.
const BRIDGE: Reg = Reg::Video(0xA_0160);
const BRIDGE_RESET: [u32; 3] = [3, 2, 0];
const INTERRUPT_STATUS: Reg = Reg::Video(0xB_000C);
const INTERRUPT_MASK: Reg = Reg::Video(0xB_0010);
const CORE_CLOCK_RUN: Reg = Reg::Video(0xB_0088);
// The secure wrapper.
// The engines' bus, and the part that is always on.

/// In the status: the field that says why the firmware did not start.
const FAILED: u32 = 0xFE;
/// In that field: the shared memory it was told of is refused.
const REFUSED: u32 = 0x4;
/// The failure buffer's size, and what the shared memory's size is a multiple of.
const FAILURE_BYTES: u32 = 0x1000;
const REGION_STEP: u32 = 0x10_0000;
/// The interrupts: a message from the firmware, and its watchdog.
const MESSAGE: u32 = 1 << 2;
const WATCHDOG: u32 = 1 << 3;
/// The doorbell's bit for the host.
const RING: u32 = 1;
/// In the failure buffer's address: the kind of the host's processors.
const HOST_KIND: u32 = 1;

/// How long the firmware may take to start, and how often it is looked at, in microseconds.
const START_US: u32 = 100_000;
const START_STEP_US: u32 = 100;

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
    io.write(CORE_CLOCK_RUN, 0);
    let mask = io.read(INTERRUPT_MASK);
    io.write(INTERRUPT_MASK, mask & !(MESSAGE | WATCHDOG));
    // The size it is told is the queues' and the failure buffer's together, in whole
    // megabytes: another is refused.
    let region = (m.queues_bytes + FAILURE_BYTES).next_multiple_of(REGION_STEP);
    io.write(SHARED_ADDRESS, m.queues);
    io.write(SHARED_SIZE, region);
    io.write(QUEUES_ADDRESS, m.queues);
    io.write(QUEUES_VALID, 1);
    io.write(FAILURE_ADDRESS, m.failure | HOST_KIND);
    io.barrier();
    io.write(INIT, 1);
    io.write(STARTED_BY_HOST, 1);
    let mut status = 0;
    for _ in 0..START_US / START_STEP_US {
        status = io.read(STATUS);
        if status & FAILED == REFUSED {
            return Err(Failed::Status(status));
        }
        // Any other word says that it runs.
        if status != 0 {
            io.write(HOST_INTERRUPT_ENABLE, 1);
            io.write(POWER_MANAGER_HANDSHAKE, 0);
            return Ok(());
        }
        io.delay_us(START_STEP_US);
    }
    Err(Failed::Silent(status))
}

/// Leaves the core's domain to the firmware, which switches it as it has work, and resets the
/// bridge to the core with the hardware's own reset of it off: after [`start`]. Without the
/// reset the firmware of the Radxa Dragon Q8B fails when it first switches the core on
/// (`Err_Fatal - venusCoreController.c`), which is at a session's first buffer.
pub fn hand_over(io: &dyn Io) {
    power::core_by_hardware(io, true);
    for v in BRIDGE_RESET {
        io.write(BRIDGE, v);
    }
}

/// The firmware's status word and the interrupts that are waiting: for a report.
#[must_use]
pub fn status(io: &dyn Io) -> (u32, u32) {
    (io.read(STATUS), io.read(INTERRUPT_STATUS))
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
    Interrupt {
        messages: status & MESSAGE != 0,
        failed: status & WATCHDOG != 0,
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
