// SPDX-License-Identifier: BSD-2-Clause
//! The 3D core's start (03 §6, §7.2): run after every start of the management unit, which holds
//! the core's power for the host while it lasts. The registers are written in the order the
//! driver that rendered on the Radxa Dragon Q8B wrote them.
//!
//! What the secure world must do on the way, opening the SMMU's table base to the command
//! processor and authenticating the zap shader, is the caller's ([`Secure`]).

use crate::gmu::{self, Hold, Io, Reg};
use crate::ring::{self, Memory, Ring};

/// A register of the core by its word index.
const fn core(word: u32) -> Reg {
    Reg::Core(word * 4)
}

const RBBM_GBIF_CLIENT_QOS_CNTL: u32 = 0x0011;
const RBBM_GBIF_HALT: u32 = 0x0016;
const RBBM_INTERFACE_HANG_INT_CNTL: u32 = 0x001F;
const RBBM_INT_CLEAR_CMD: u32 = 0x0037;
const RBBM_INT_0_MASK: u32 = 0x0038;
const RBBM_CLOCK_CNTL: u32 = 0x00AE;
const RBBM_CLOCK_CNTL_ON: u32 = 0x8AA8_AA82;
const RBBM_INT_0_STATUS: u32 = 0x0201;
const RBBM_STATUS: u32 = 0x0210;
const CP_RB_BASE: u32 = 0x0800;
const CP_RB_CNTL: u32 = 0x0802;
const CP_RB_RPTR_ADDR: u32 = 0x0804;
const CP_RB_WPTR: u32 = 0x0807;
const CP_SQE_CNTL: u32 = 0x0808;
const CP_HW_FAULT: u32 = 0x0821;
const CP_INTERRUPT_STATUS: u32 = 0x0823;
const CP_PROTECT_STATUS: u32 = 0x0824;
const CP_SQE_INSTR_BASE: u32 = 0x0830;
const CP_PROTECT_CNTL: u32 = 0x084F;
const CP_PROTECT: u32 = 0x0850;
const CP_PROTECT_LAST: u32 = 0x087F;
const GBIF_HALT: u32 = 0x3C45;

/// The interrupts the driver takes (03 §6 step 23), and those among them it acts on.
pub const INTERRUPTS: u32 = 0x03D0_E242;
pub const INT_BUS_ERROR: u32 = 1 << 1;
pub const INT_CP_ERROR: u32 = 1 << 9;
/// A submission stored its sequence number in the fence word.
pub const INT_FENCE: u32 = 1 << 20;
pub const INT_HANG: u32 = 1 << 23;
pub const INT_OUT_OF_BOUNDS: u32 = 1 << 24;

/// The unit's registers the core's start writes.
const SP_CLOCK_CONTROL: Reg = Reg::Unit(0x0_0200);
const POWER_COUNTER_ENABLE: Reg = Reg::Unit(0x1_4100);
const POWER_COUNTER_SELECT_0: Reg = Reg::Unit(0x1_4104);
const CGC_MODE: Reg = Reg::Unit(0x2_4C24);
const CGC_DELAY: Reg = Reg::Unit(0x2_4C28);
const CGC_HYST: Reg = Reg::Unit(0x2_4C2C);
const CX_BUSY: Reg = Reg::Unit(0x2_4C30);
const CX_BUSY_IGNORING_BUS: u32 = 1 << 23;
const CX_BUSY_MASK: Reg = Reg::Unit(0x2_4C38);

/// Steps 3 and 4: no protected video memory, and 64-bit addresses in every block.
const ADDRESSING: [(u32, u32); 16] = [
    (0xF803, 0),
    (0xF800, 0),
    (0xF801, 0),
    (0xF802, 0),
    (0x0842, 1),
    (0x0C01, 1),
    (0x8601, 1),
    (0x8E05, 1),
    (0x9E01, 1),
    (0xBE05, 1),
    (0xA601, 1),
    (0x9601, 1),
    (0x0E00, 1),
    (0xAE01, 1),
    (0xB601, 1),
    (0xF810, 1),
];

/// The clock gating of each block (03 §6.1 step 4), in its order.
const CLOCK_GATING: [(u32, u32); 50] = [
    (0x00B0, 0x0222_2222),
    (0x00B4, 0x0222_2220),
    (0x00B8, 0x0000_0080),
    (0x00BC, 0x0000_F3CF),
    (0x00C0, 0x2222_2222),
    (0x00C4, 0x2222_2222),
    (0x00C8, 0x2222_2222),
    (0x00CC, 0x0002_2222),
    (0x00D0, 0x1111_1111),
    (0x00D4, 0x1111_1111),
    (0x00D8, 0x1111_1111),
    (0x00DC, 0x0001_1111),
    (0x00E0, 0x7777_7777),
    (0x00E4, 0x7777_7777),
    (0x00E8, 0x7777_7777),
    (0x00EC, 0x0007_7777),
    (0x00F0, 0x2222_2222),
    (0x00F4, 0x0100_2222),
    (0x00F8, 0x0000_2220),
    (0x0100, 0x0004_0F00),
    (0x0104, 0x2522_2022),
    (0x0105, 0x0000_5555),
    (0x0106, 0x0000_0011),
    (0x0107, 0x0044_5044),
    (0x0108, 0x0422_2222),
    (0x0111, 0x0000_2222),
    (0x0114, 0x0022_2222),
    (0x0117, 0x0000_0002),
    (0x011B, 0x0000_2222),
    (0x0109, 0x0000_4000),
    (0x0112, 0x0000_2222),
    (0x0115, 0x0000_0200),
    (0x011C, 0x0000_0000),
    (0x010A, 0x0000_0000),
    (0x0113, 0x0000_0000),
    (0x0116, 0x0410_4004),
    (0x011D, 0x0000_0000),
    (0x0120, 0x0000_0222),
    (0x0121, 0x0000_0111),
    (0x0122, 0x0000_0000),
    (0x010B, 0x2222_2222),
    (0x0110, 0x0000_0004),
    (0x010F, 0x0000_0002),
    (RBBM_CLOCK_CNTL, RBBM_CLOCK_CNTL_ON),
    (0x0533, 0x0000_0182),
    (0x0044, 0x0000_0000),
    (0x0042, 0x0000_0000),
    (0x0118, 0x0000_0222),
    (0x0119, 0x0000_0111),
    (0x011A, 0x0000_0555),
];

/// Steps 6 to 17, in their order. The 64-bit ones are two words, low first.
const SETTINGS: [(u32, u32); 34] = [
    (0x3C03, 0x0007_1620),
    (0x3C04, 0x0007_1620),
    (0x3C05, 0x0007_1620),
    (0x3C06, 0x0007_1620),
    (RBBM_GBIF_CLIENT_QOS_CNTL, 3),
    (0x050B, 0xFFFF_FFFF),
    (0x0E05, 0xFFFF_FFC0),
    (0x0E06, 0x0001_FFFF),
    (0x0E09, 0xFFFF_F000),
    (0x0E0A, 0x0001_FFFF),
    (0x0E07, 0xFFFF_F000),
    (0x0E08, 0x0001_FFFF),
    (0x0E18, 0x804),
    (0x0E17, 4),
    (0x08C2, 0x0200_0140),
    (0x08C1, 0x8040_362C),
    (0x0B34, 0x20),
    (0x08C3, 128),
    (0x9E00, 0x0080_0200),
    (0x098D, 1),
    (0x0500, 1),
    (0x08D0, 0),
    (0x8E08, 0x0000_0816),
    (0xB604, 0x0000_0006),
    (0xAE02, 0x0000_0026),
    (0x0E01, 0x0060_0000),
    (0x0534, 1),
    (RBBM_INTERFACE_HANG_INT_CNTL, 0x404F_FFFF),
    (0x0E19, 0x81),
    (0xB608, 0),
    (0xB609, 0x3FE0_5FF4),
    (0xB60A, 0x3FA0_EBEE),
    (0xB60B, 0x3F51_93ED),
    (0xB60C, 0x3F02_43F0),
];

/// The register spans user space's commands may not write, or not read (03 §6.2): the first 34
/// entries, and the last, which is unbounded.
const PROTECTED: [u32; 34] = [
    0x13FC_0000,
    0x0004_0501,
    0x0BD0_050B,
    0x8000_050E,
    0x8000_0510,
    0x8000_0534,
    0x8208_0800,
    0x8020_08A0,
    0x8090_08AB,
    0x02B8_08DE,
    0x8134_0900,
    0x89C8_098D,
    0x8004_0E00,
    0x8030_0E03,
    0x830C_3C00,
    0x7FFC_3CC4,
    0x873C_8630,
    0x8000_8E00,
    0x801C_8E08,
    0x807C_8E50,
    0x89FC_8E80,
    0x876C_9624,
    0x8044_9E60,
    0x861C_9E78,
    0x873C_A630,
    0x8000_AE02,
    0x84BC_AE50,
    0x8000_B604,
    0x8018_B608,
    0x8004_BE02,
    0x857C_BE20,
    0x97FC_D000,
    0xAFFC_F000,
    0x7FFC_FC00,
];
const PROTECTED_LAST: u32 = 0x8001_1C00;

const STEP_US: u32 = 100;
const IDLE_US: u32 = 1_000_000;

/// The buffers the core is given, by their addresses in the upper half of its bank
/// ([`crate::smmu::KERNEL_BASE`] on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Addresses {
    pub microcode: u64,
    pub ring: u64,
    pub shadow: u64,
}

/// What the secure world does for a start.
pub trait Secure {
    /// Lets the command processor write the table base of SMMU bank `bank`. A failure is
    /// reported by the implementation; the start goes on.
    fn allow_table_switches(&mut self, bank: u8);
    /// Has the zap shader authenticated, if it was not yet since the driver was loaded.
    /// Whether it is cannot always be told: the start goes on, and whether the core then
    /// leaves secure mode decides.
    fn load_zap(&mut self);
}

/// Why the core did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The unit did not hold the core's power.
    Hold(gmu::Error),
    /// This did not happen within a second.
    Timeout(&'static str),
    /// The core's registers read as all ones.
    Absent,
}

fn w(io: &dyn Io, word: u32, v: u32) {
    io.write(core(word), v);
}

fn w64(io: &dyn Io, word: u32, v: u64) {
    let b = v.to_le_bytes();
    w(io, word, u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    w(io, word + 1, u32::from_le_bytes([b[4], b[5], b[6], b[7]]));
}

fn wait(io: &dyn Io, what: &'static str, done: &dyn Fn() -> bool) -> Result<(), Error> {
    let mut waited = 0;
    while !done() {
        if waited >= IDLE_US {
            return Err(Error::Timeout(what));
        }
        io.delay_us(STEP_US);
        waited += STEP_US;
    }
    Ok(())
}

/// Publishes the ring's write pointer (03 §3.2): the core's power is never collapsed while
/// the unit runs, so the write is not dropped.
pub fn kick(io: &dyn Io, ring: &Ring, m: &dyn Memory) {
    m.barrier();
    io.barrier();
    w(io, CP_RB_WPTR, ring.write_pointer());
}

/// Waits until the command processor has taken everything from the ring and the core rests
/// (03 §3.3).
///
/// # Errors
///
/// [`Error::Timeout`].
pub fn wait_idle(io: &dyn Io, ring: &Ring, m: &dyn Memory) -> Result<(), Error> {
    wait(io, "the ring to drain", &|| ring.drained(m))?;
    wait(io, "the core to rest", &|| {
        let (busy, status, ints) = (
            io.read(CX_BUSY),
            io.read(core(RBBM_STATUS)),
            io.read(core(RBBM_INT_0_STATUS)),
        );
        status != u32::MAX
            && busy & CX_BUSY_IGNORING_BUS == 0
            && status & !1 == 0
            && ints & INT_HANG == 0
    })
}

fn clock_gating(io: &dyn Io) {
    io.write(CGC_MODE, 0x0002_0200);
    io.write(CGC_DELAY, 0x0001_0111);
    io.write(CGC_HYST, 0x0000_5555);
    if io.read(core(RBBM_CLOCK_CNTL)) == RBBM_CLOCK_CNTL_ON {
        return;
    }
    io.write(SP_CLOCK_CONTROL, io.read(SP_CLOCK_CONTROL) & !1);
    for (word, v) in CLOCK_GATING {
        w(io, word, v);
    }
    io.write(SP_CLOCK_CONTROL, io.read(SP_CLOCK_CONTROL) | 1);
    w(io, RBBM_CLOCK_CNTL, RBBM_CLOCK_CNTL_ON);
}

/// Starts the core: the unit runs and has answered the request for a level, the buffers at
/// `at` are mapped, and the core's interrupt handler is installed.
///
/// # Errors
///
/// [`Error`]. The hold on the core's power is released whatever happens.
pub fn start(
    io: &dyn Io,
    ring: &mut Ring,
    m: &dyn Memory,
    at: &Addresses,
    secure: &mut dyn Secure,
) -> Result<(), Error> {
    gmu::hold(io, Hold::Core).map_err(Error::Hold)?;
    let r = start_held(io, ring, m, at, secure);
    gmu::release(io, Hold::Core);
    r
}

fn start_held(
    io: &dyn Io,
    ring: &mut Ring,
    m: &dyn Memory,
    at: &Addresses,
    secure: &mut dyn Secure,
) -> Result<(), Error> {
    w(io, GBIF_HALT, 0);
    if io.read(core(GBIF_HALT)) == u32::MAX {
        return Err(Error::Absent);
    }
    w(io, RBBM_GBIF_HALT, 0);
    let _ = io.read(core(RBBM_GBIF_HALT));
    for (word, v) in ADDRESSING {
        w(io, word, v);
    }
    clock_gating(io);
    for (word, v) in SETTINGS {
        w(io, word, v);
    }
    io.write(CX_BUSY_MASK, 0xFF00_0000);
    io.write(
        POWER_COUNTER_SELECT_0,
        io.read(POWER_COUNTER_SELECT_0) & !0xFF | 0x20,
    );
    io.write(POWER_COUNTER_ENABLE, 1);

    w(io, CP_PROTECT_CNTL, 0xB);
    for (i, span) in (0u32..).zip(PROTECTED) {
        w(io, CP_PROTECT + i, span);
    }
    w(io, CP_PROTECT_LAST, PROTECTED_LAST);

    w(io, 0x0841, 0x0002_8801);
    w(io, RBBM_GBIF_CLIENT_QOS_CNTL, 0);
    w(io, 0x0E3C, 0x90);
    // The command processor reaches its own structures as a privileged master.
    w(io, 0x0844, 0x6E);
    w(io, RBBM_INT_0_MASK, INTERRUPTS);
    secure.allow_table_switches(crate::smmu::CORE_BANK);

    ring.restart(m);
    w64(io, CP_SQE_INSTR_BASE, at.microcode);
    w64(io, CP_RB_BASE, at.ring);
    w(io, CP_RB_CNTL, ring::CONTROL);
    w64(io, CP_RB_RPTR_ADDR, at.shadow);
    w(io, CP_SQE_CNTL, 1);

    let mut run = |packets: &[u32], what| {
        ring.put(m, packets).map_err(|_| Error::Timeout(what))?;
        kick(io, ring, m);
        wait_idle(io, ring, m)
    };
    run(&ring::me_init(), "room for the first packet")?;
    secure.load_zap();
    run(&ring::leave_secure_mode(), "room to leave secure mode")
}

/// Where the command processor is in the command buffers it runs: two addresses and what is
/// left of each. A core that works on one long submission moves these (03 §8.1).
pub fn progress(io: &dyn Io) -> [u32; 6] {
    const CP_IB1_BASE: u32 = 0x0928;
    [0, 1, 2, 3, 4, 5].map(|i| io.read(core(CP_IB1_BASE + i)))
}

/// Masks the core's interrupts, before the unit is stopped.
pub fn quiet(io: &dyn Io) {
    w(io, RBBM_INT_0_MASK, 0);
}

/// Stops the command processor, before the core is reset.
pub fn halt(io: &dyn Io) {
    w(io, RBBM_INT_0_MASK, 0);
    w(io, CP_SQE_CNTL, 3);
}

/// The core's interrupts, acknowledged (03 §6.3); 0 from a core without power.
pub fn take_interrupts(io: &dyn Io) -> u32 {
    let v = io.read(core(RBBM_INT_0_STATUS));
    if v == u32::MAX || v == 0 {
        return 0;
    }
    w(io, RBBM_INT_CLEAR_CMD, v);
    v
}

/// What the command processor says of an error ([`INT_CP_ERROR`]): its status, the hardware
/// fault's, and the protected register's (bit 20: a read; bits 17:0: the register).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandError {
    pub status: u32,
    pub fault: u32,
    pub protect: u32,
}

/// Reads [`CommandError`].
pub fn command_error(io: &dyn Io) -> CommandError {
    CommandError {
        status: io.read(core(CP_INTERRUPT_STATUS)),
        fault: io.read(core(CP_HW_FAULT)),
        protect: io.read(core(CP_PROTECT_STATUS)),
    }
}
