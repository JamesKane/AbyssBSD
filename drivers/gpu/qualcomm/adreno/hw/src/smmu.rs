// SPDX-License-Identifier: BSD-2-Clause
//! The graphics SMMU (01 §4): an Arm MMU-500 that serves the graphics core and the management
//! unit alone, in the always-on domain, and so without power until [`crate::power::up`] has run.
//!
//! The graphics driver programs it itself. What it needs is not what a device's DMA needs: the
//! management unit's memory at addresses its firmware was linked for, pages the unit executes
//! from as a privileged master, and for the core a bank with two tables, one of the driver's own
//! buffers and one per process that the core's command processor switches.
//!
//! A hypervisor polices every write and resets the machine for one it does not accept, so each
//! value written here is one the specification gives, and the global configuration register is
//! only read.
//!
//! Page tables are [`pt::indirect`]'s, with [`page`]'s descriptors.

/// The unit's registers, by offset, and time.
pub trait Io {
    fn read(&self, at: u32) -> u32;
    fn write(&self, at: u32, v: u32);
    /// One access of 64 bits: the table bases and the fault address are never read or written
    /// by halves.
    fn read64(&self, at: u32) -> u64;
    fn write64(&self, at: u32, v: u64);
    fn delay_us(&self, us: u32);
}

/// Where the unit is.
pub const BASE: u64 = 0x03DA_0000;

/// The bank of the graphics core, which the secure world is told, and the management unit's.
pub const CORE_BANK: u8 = 0;
pub const UNIT_BANK: u8 = 1;

/// The bits of an address a table is indexed by.
pub const VA_BITS: u8 = 48;
/// The first address of the core bank's upper half, the driver's own buffers: bit 48, which the
/// unit extends upward. The table is indexed by the bits below it.
pub const KERNEL_BASE: u64 = 1 << 48;
/// The first physical address the unit cannot put out (36 bits): tables lie below it.
pub const REACH: u64 = 1 << 36;

const CR0: u32 = 0x000;
const CR0_CLIENTS_BYPASS: u32 = 1 << 0;
const ID0: u32 = 0x020;
const ID0_STREAM_MATCHING: u32 = 1 << 27;
const ID0_STAGE1: u32 = 1 << 30;
const ID1: u32 = 0x024;
const GLOBAL_FAULT: u32 = 0x048;
const INVALIDATE_ALL: u32 = 0x068;
const SYNC: u32 = 0x070;
const SYNC_STATUS: u32 = 0x074;
const SYNC_ACTIVE: u32 = 1 << 0;
const MATCH: u32 = 0x800;
const MATCH_VALID: u32 = 1 << 31;
const TO_CONTEXT: u32 = 0xC00;
const TO_CONTEXT_FAULT: u32 = 0x0002_0000;

/// In the second register page.
const ATTRIBUTES: u32 = 0x000;
const ATTRIBUTES_STAGE1: u32 = 0x0001_F300;
const STREAM_SYNDROME: u32 = 0x400;
const ATTRIBUTES2: u32 = 0x800;
const ATTRIBUTES2_LONG: u32 = 1;

/// In a bank's page.
const CONTROL: u32 = 0x000;
const CONTROL_ON: u32 = 0x0000_1027;
const CONTROL_FAULT_INTERRUPT: u32 = 1 << 6;
const TCR2: u32 = 0x010;
const TCR2_VALUE: u32 = 0x0003_8001;
const TTBR0: u32 = 0x020;
const TTBR1: u32 = 0x028;
const TCR: u32 = 0x030;
const TCR_SINGLE: u32 = 0x0080_3510;
const TCR_SPLIT: u32 = 0xB510_3510;
/// No walks of the lower half.
const TCR_NO_LOWER: u32 = 1 << 7;
const CONTEXT_ID: u32 = 0x034;
const MAIR0: u32 = 0x038;
const MAIR1: u32 = 0x03C;
/// Attribute 1 normal memory that is not cached, attribute 2 normal write-back memory: the two
/// the tables use. The rest is what the driver that ran on the board had there, the attributes
/// of its own processor.
const MAIR0_VALUE: u32 = 0xBBFF_4400;
const MAIR1_VALUE: u32 = 0x0044_F004;
const FAULT_STATUS: u32 = 0x058;
const FAULTS: u32 = 0xC000_01FE;
const FAULT_ADDRESS: u32 = 0x060;
const FAULT_SYNDROME0: u32 = 0x068;
const FAULT_SYNDROME0_WRITE: u32 = 1 << 4;
const FAULT_SYNDROME1: u32 = 0x06C;
const INVALIDATE_ID: u32 = 0x610;
const BANK_SYNC: u32 = 0x7F0;
const BANK_SYNC_STATUS: u32 = 0x7F4;

/// How long an invalidation may take, and how often it is asked.
const SYNC_LIMIT_US: u32 = 10_000;
const SYNC_STEP_US: u32 = 10;

/// The rounds of reading a bank's faults before it is silenced.
const FAULT_ROUNDS: usize = 16;

/// The streams, in the order their match registers are taken: stream, mask, bank. These three
/// are all the hypervisor accepts.
pub const STREAMS: [(u16, u16, u8); 3] = [
    (0x000, 0xC00, CORE_BANK),
    (0x001, 0xC00, CORE_BANK),
    (0x005, 0xC00, UNIT_BANK),
];

/// Why the unit was not programmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// It reads as all ones: it has no power, or is not there.
    Absent,
    /// It is not the unit the specification describes: what differs.
    Unexpected(&'static str),
    /// An invalidation did not end.
    Timeout,
    /// A match register the streams need is in use.
    Busy,
}

/// The unit's shape, from its identification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Stream match registers.
    pub matches: u8,
    /// Context banks.
    pub banks: u8,
    /// The offset of the first bank's registers.
    pub banks_at: u32,
    page: u32,
}

impl Unit {
    /// The bytes of registers the unit has, which the driver maps.
    #[must_use]
    pub fn span(&self) -> u32 {
        self.banks_at + u32::from(self.banks) * self.page
    }

    fn bank(&self, n: u8) -> u32 {
        self.banks_at + u32::from(n) * self.page
    }

    fn second_page(&self) -> u32 {
        self.page
    }
}

/// Reads what the unit is. Only the first register page is read, so a window of
/// [`IDENTIFY_SPAN`] bytes is enough.
///
/// # Errors
///
/// [`Error::Absent`], or [`Error::Unexpected`] for a unit that differs from the one the rest of
/// this module is written for in a way that would make its writes wrong.
pub fn identify(io: &dyn Io) -> Result<Unit, Error> {
    let (cr0, id0, id1) = (io.read(CR0), io.read(ID0), io.read(ID1));
    if id0 == u32::MAX && id1 == u32::MAX {
        return Err(Error::Absent);
    }
    if cr0 & CR0_CLIENTS_BYPASS != 0 {
        // Firmware leaves it translating, and the host may not write this register.
        return Err(Error::Unexpected("the unit is not enabled"));
    }
    if id0 & ID0_STREAM_MATCHING == 0 || id0 & ID0_STAGE1 == 0 {
        return Err(Error::Unexpected("no stream matching or no first stage"));
    }
    if id1 & 1 << 31 != 0 {
        return Err(Error::Unexpected("64 KiB register pages"));
    }
    // Both counts are eight-bit fields.
    let matches = id0.to_le_bytes()[0];
    let banks = id1.to_le_bytes()[0];
    if usize::from(matches) < STREAMS.len() || matches > 128 {
        return Err(Error::Unexpected("too few stream match registers"));
    }
    if banks <= UNIT_BANK {
        return Err(Error::Unexpected("too few context banks"));
    }
    let page = 0x1000;
    // The global registers take `2^(n + 1)` pages, and the banks follow them (Arm IHI 0062,
    // `SMMU_IDR1.NUMPAGENDXB`).
    let global_pages = 2 << (id1 >> 28 & 7);
    Ok(Unit {
        matches,
        banks,
        banks_at: global_pages * page,
        page,
    })
}

/// The bytes [`identify`] reads within.
pub const IDENTIFY_SPAN: u32 = 0x1000;

fn wait(io: &dyn Io, status: u32) -> Result<(), Error> {
    let mut waited = 0;
    while io.read(status) & SYNC_ACTIVE != 0 {
        if waited >= SYNC_LIMIT_US {
            return Err(Error::Timeout);
        }
        io.delay_us(SYNC_STEP_US);
        waited += SYNC_STEP_US;
    }
    Ok(())
}

/// Takes every stream and every bank out of use, and forgets every cached translation: the
/// first step after identification, and the last before the unit is left (01 §4.3).
///
/// # Errors
///
/// [`Error::Timeout`]. Everything else was still done.
pub fn reset(io: &dyn Io, u: &Unit) -> Result<(), Error> {
    for n in 0..u32::from(u.matches) {
        io.write(MATCH + 4 * n, 0);
        io.write(TO_CONTEXT + 4 * n, TO_CONTEXT_FAULT);
    }
    for n in 0..u.banks {
        io.write(u.bank(n) + CONTROL, 0);
        io.write(u.bank(n) + FAULT_STATUS, FAULTS);
    }
    io.write(GLOBAL_FAULT, io.read(GLOBAL_FAULT));
    io.write(INVALIDATE_ALL, 0);
    io.write(SYNC, 0);
    wait(io, SYNC_STATUS)
}

/// The tables a bank walks, by the physical addresses of their roots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tables {
    /// One table for addresses below 2^48: the management unit's bank.
    Single(u64),
    /// The driver's own table for the upper half, and no table yet for the lower: the core's.
    Split { kernel: u64 },
}

/// A table root with the bank's identifier above it.
fn tagged(bank: u8, root: u64) -> u64 {
    u64::from(bank) << 48 | root
}

/// Programs bank `bank` to translate through `tables`, in the specification's order (01 §4.4).
/// Its streams are attached afterwards ([`attach_streams`]).
///
/// # Errors
///
/// [`Error::Unexpected`] for a bank the unit lacks or a root it cannot reach, before anything is
/// written; [`Error::Timeout`].
pub fn program(io: &dyn Io, u: &Unit, bank: u8, tables: Tables) -> Result<(), Error> {
    let (Tables::Single(root) | Tables::Split { kernel: root }) = tables;
    if bank >= u.banks {
        return Err(Error::Unexpected("no such bank"));
    }
    if root == 0 || root & 0xFFF != 0 || root >= REACH {
        return Err(Error::Unexpected("a table root the unit cannot reach"));
    }
    let b = u.bank(bank);
    let n = u32::from(bank);
    io.write(b + CONTROL, 0);
    io.write(u.second_page() + ATTRIBUTES2 + 4 * n, ATTRIBUTES2_LONG);
    io.write(u.second_page() + ATTRIBUTES + 4 * n, ATTRIBUTES_STAGE1);
    io.write(b + TCR2, TCR2_VALUE);
    match tables {
        Tables::Single(root) => {
            io.write(b + TCR, TCR_SINGLE);
            io.write(b + CONTEXT_ID, n);
            io.write64(b + TTBR0, tagged(bank, root));
        }
        Tables::Split { kernel } => {
            io.write(b + TCR, TCR_SPLIT | TCR_NO_LOWER);
            io.write(b + CONTEXT_ID, n);
            io.write64(b + TTBR0, tagged(bank, 0));
            io.write64(b + TTBR1, kernel);
        }
    }
    io.write(b + MAIR0, MAIR0_VALUE);
    io.write(b + MAIR1, MAIR1_VALUE);
    io.write(b + FAULT_STATUS, FAULTS);
    io.write(b + CONTROL, CONTROL_ON);
    invalidate(io, u, bank)
}

/// Gives a split bank its lower table, the first process's, or takes the last away (01 §4.8).
/// Between the two the command processor switches the table itself.
///
/// # Errors
///
/// As [`program`].
pub fn set_process_table(io: &dyn Io, u: &Unit, bank: u8, root: Option<u64>) -> Result<(), Error> {
    if bank >= u.banks {
        return Err(Error::Unexpected("no such bank"));
    }
    if root.is_some_and(|r| r == 0 || r & 0xFFF != 0 || r >= REACH) {
        return Err(Error::Unexpected("a table root the unit cannot reach"));
    }
    let b = u.bank(bank);
    io.write64(b + TTBR0, tagged(bank, root.unwrap_or(0)));
    io.write(
        b + TCR,
        TCR_SPLIT | if root.is_some() { 0 } else { TCR_NO_LOWER },
    );
    invalidate(io, u, bank)
}

/// Points the three streams at their banks, which must be programmed. Each takes the first
/// free match register; after [`reset`] those are registers 0 to 2.
///
/// # Errors
///
/// [`Error::Busy`] if the free registers run out; what was attached stays.
pub fn attach_streams(io: &dyn Io, u: &Unit) -> Result<(), Error> {
    let mut next = 0;
    for (id, mask, bank) in STREAMS {
        let m = (next..u32::from(u.matches))
            .find(|&m| io.read(MATCH + 4 * m) & MATCH_VALID == 0)
            .ok_or(Error::Busy)?;
        // The bank first: a valid match must never lead nowhere.
        io.write(TO_CONTEXT + 4 * m, u32::from(bank));
        io.write(
            MATCH + 4 * m,
            MATCH_VALID | u32::from(mask) << 16 | u32::from(id),
        );
        next = m + 1;
    }
    Ok(())
}

/// Forgets the translations bank `bank` has cached: after every unmapping in any of its tables,
/// and after its table or its control changes (01 §4.6).
///
/// # Errors
///
/// [`Error::Timeout`]: memory unmapped before it must not be reused.
pub fn invalidate(io: &dyn Io, u: &Unit, bank: u8) -> Result<(), Error> {
    let b = u.bank(bank);
    io.write(b + INVALIDATE_ID, u32::from(bank));
    io.write(b + BANK_SYNC, 0);
    wait(io, b + BANK_SYNC_STATUS)
}

/// Has bank `bank` interrupt for a fault. Its handler must be installed.
pub fn report_faults(io: &dyn Io, u: &Unit, bank: u8) {
    let b = u.bank(bank);
    io.write(b + FAULT_STATUS, FAULTS);
    io.write(b + CONTROL, CONTROL_ON | CONTROL_FAULT_INTERRUPT);
}

/// An access the unit refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub status: u32,
    pub address: u64,
    pub write: bool,
    /// The block of the core that made it, as the unit numbers them.
    pub source: u8,
    pub stream: u16,
    /// The table the access was walked through.
    pub table: u64,
}

impl Fault {
    /// What kind it was.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self.status {
            s if s & 1 << 1 != 0 => "no translation",
            s if s & 1 << 3 != 0 => "permission",
            s if s & 1 << 2 != 0 => "access flag",
            s if s & 1 << 4 != 0 => "external",
            _ => "unknown",
        }
    }
}

/// Reads and acknowledges bank `bank`'s faults, giving each to `report`: the bank's interrupt
/// handler (01 §4.9). The interrupt is an edge, so a status bit left set would lose every later
/// fault; after sixteen rounds the status is cleared whatever it holds.
pub fn take_faults(io: &dyn Io, u: &Unit, bank: u8, report: &mut dyn FnMut(Fault)) {
    let b = u.bank(bank);
    for _ in 0..FAULT_ROUNDS {
        let status = io.read(b + FAULT_STATUS);
        if status == u32::MAX || status & FAULTS == 0 {
            return;
        }
        let s0 = io.read(b + FAULT_SYNDROME0);
        report(Fault {
            status: status & FAULTS,
            address: io.read64(b + FAULT_ADDRESS),
            write: s0 & FAULT_SYNDROME0_WRITE != 0,
            source: io.read(b + FAULT_SYNDROME1).to_le_bytes()[0],
            stream: {
                let s = io
                    .read(u.second_page() + STREAM_SYNDROME + 4 * u32::from(bank))
                    .to_le_bytes();
                u16::from_le_bytes([s[0], s[1]])
            },
            table: io.read64(b + TTBR0) & pt::indirect::ADDRESS,
        });
        io.write(b + FAULT_STATUS, status);
    }
    io.write(b + FAULT_STATUS, FAULTS);
}

/// How a page is mapped (01 §4.7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Map {
    /// Reached only by a privileged master, which may then execute from it: the management
    /// unit's code, the command processor's microcode.
    pub privileged: bool,
    pub read_only: bool,
    /// Write-back memory; otherwise not cached, as the CPU's write-combining mapping of it is.
    pub cached: bool,
}

/// A page descriptor's bits for [`pt::indirect::map`]. No execute-never bit is set.
#[must_use]
pub fn page(m: Map) -> u64 {
    const PAGE: u64 = 0b11;
    const UNPRIVILEGED: u64 = 1 << 6;
    const READ_ONLY: u64 = 1 << 7;
    const INNER_SHAREABLE: u64 = 3 << 8;
    const ACCESSED: u64 = 1 << 10;
    const NOT_GLOBAL: u64 = 1 << 11;
    let attribute: u64 = if m.cached { 2 } else { 1 };
    PAGE | attribute << 2
        | if m.privileged { 0 } else { UNPRIVILEGED }
        | if m.read_only { READ_ONLY } else { 0 }
        | INNER_SHAREABLE
        | ACCESSED
        | NOT_GLOBAL
}
