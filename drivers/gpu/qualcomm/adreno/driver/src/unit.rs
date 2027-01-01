// SPDX-License-Identifier: BSD-2-Clause
//! What the management unit needs of the host (02 §3): its registers, the five buffers it
//! reaches through its bank of the SMMU, the message queues in one of them, and the levels it
//! is told.

use alloc::vec::Vec;

use adreno::gmu::{self, Reg, UNIT_AT};
use adreno::gmu_fw::{self, Buffer};
use adreno::hfi::{self, BusResources, Level};
use adreno::votes;
use bus::MmioGrant;
use regs::Bytes;
use vm::dma::{DmaCoherent, DmaTag};

/// The unit's addresses of the two buffers that may be anywhere above its scratch buffer.
pub(crate) const LOG_AT: u32 = 0x6001_0000;
pub(crate) const QUEUES_AT: u32 = 0x6002_0000;

/// The Command DB: where firmware leaves it, and how much of it there is.
pub(crate) const COMMAND_DB: (u64, u64) = (0x8086_0000, 0x2000);

/// The unit's buffers, kept for the driver's life.
pub(crate) struct Memory {
    icache: DmaCoherent<u8>,
    dummy: DmaCoherent<u8>,
    debug: DmaCoherent<u8>,
    log: DmaCoherent<u8>,
    pub(crate) queues: DmaCoherent<u32>,
}

impl Memory {
    pub(crate) fn new(tag: &DmaTag) -> Option<Self> {
        let bytes = |n: u32| tag.coherent::<u8>(n as usize).ok();
        Some(Self {
            icache: bytes(gmu_fw::ICACHE.1)?,
            dummy: bytes(gmu_fw::DUMMY.1)?,
            debug: bytes(gmu_fw::DEBUG.1)?,
            log: bytes(gmu_fw::LOG_LEN)?,
            queues: tag.coherent::<u32>(hfi::BYTES / 4).ok()?,
        })
    }

    /// Each buffer: the unit's address of it, its physical address, its length, and whether
    /// the unit reaches it as a privileged master only.
    pub(crate) fn mappings(&self) -> [(u32, u64, u32, bool); 5] {
        [
            (
                gmu_fw::ICACHE.0,
                self.icache.bus_addr(),
                gmu_fw::ICACHE.1,
                true,
            ),
            (
                gmu_fw::DUMMY.0,
                self.dummy.bus_addr(),
                gmu_fw::DUMMY.1,
                true,
            ),
            (
                gmu_fw::DEBUG.0,
                self.debug.bus_addr(),
                gmu_fw::DEBUG.1,
                true,
            ),
            (LOG_AT, self.log.bus_addr(), gmu_fw::LOG_LEN, false),
            (QUEUES_AT, self.queues.bus_addr(), gmu_fw::LOG_LEN, false),
        ]
    }

    /// Empties the message buffer, for [`hfi::init`].
    pub(crate) fn clear_queues(&self) {
        for i in 0..self.queues.len() {
            self.queues.write(i, 0);
        }
    }

    /// The first bytes of the unit's log, as text where they are text.
    pub(crate) fn log_head(&self, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate().take(self.log.len()) {
            *b = self.log.read(i);
        }
    }
}

impl gmu::Buffers for Memory {
    fn copy(&self, which: Buffer, at: u32, data: &[u8]) {
        let to = match which {
            Buffer::Icache => &self.icache,
            Buffer::Dummy => &self.dummy,
        };
        // Inside the buffer: the image parser said so. Checked again, as a copy beyond it
        // would be refused loudly.
        if (at as usize)
            .checked_add(data.len())
            .is_some_and(|end| end <= to.len())
        {
            to.copy_from_slice(at as usize, data);
        }
    }
}

/// The message buffer as the queues' code reads it.
pub(crate) struct Queues<'a>(pub(crate) &'a DmaCoherent<u32>);

impl hfi::Shared for Queues<'_> {
    fn read(&self, word: usize) -> u32 {
        if word < self.0.len() {
            self.0.read(word)
        } else {
            0
        }
    }

    fn write(&self, word: usize, value: u32) {
        if word < self.0.len() {
            self.0.write(word, value);
        }
    }

    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }
}

/// The registers the unit's sequences use.
pub(crate) struct Regs<'a> {
    /// The device's memory resource 3, which the unit's registers lie in.
    pub(crate) window: &'a MmioGrant<Bytes>,
    pub(crate) sequencer: &'a MmioGrant<Bytes>,
    pub(crate) domains: &'a MmioGrant<Bytes>,
    pub(crate) core: &'a MmioGrant<Bytes>,
}

impl Regs<'_> {
    fn place(&self, r: Reg) -> Option<(&MmioGrant<Bytes>, usize)> {
        let (grant, at) = match r {
            Reg::Unit(o) => (self.window, UNIT_AT.checked_add(o)?),
            Reg::Sequencer(o) => (self.sequencer, o),
            Reg::Domains(o) => (self.domains, o),
            Reg::Core(o) => (self.core, o),
        };
        let at = at as usize;
        (at.is_multiple_of(4) && at + 4 <= grant.len()).then_some((grant, at))
    }
}

impl gmu::Io for Regs<'_> {
    fn read(&self, r: Reg) -> u32 {
        // A register outside its window is not there.
        self.place(r).map_or(u32::MAX, |(g, at)| g.read32(at))
    }

    fn write(&self, r: Reg, v: u32) {
        if let Some((g, at)) = self.place(r) {
            g.write32(at, v);
        }
    }

    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

/// The levels and bus resources the unit is told, and where they are from.
pub(crate) struct Told {
    pub(crate) core: Vec<Level>,
    pub(crate) unit: Vec<Level>,
    pub(crate) bus: BusResources,
    pub(crate) from: &'static str,
}

fn from_command_db(db: &MmioGrant<Bytes>) -> Option<Told> {
    let bytes: Vec<u8> = (0..db.len()).map(|i| db.read8(i)).collect();
    let table = qcom_cmddb::Table::new(&bytes).ok()?;
    let rail = |name| table.find(name).map(|r| r.levels());
    let (gfx, cx, mx) = (
        rail(votes::GX_RAIL)?,
        rail(votes::CX_RAIL)?,
        rail(votes::GX_FOLLOWER)?,
    );
    let addr = |name| table.find(name).map(|r| r.addr);
    Some(Told {
        core: votes::levels(&votes::SC8280XP_GX, gfx.as_slice(), mx.as_slice()).ok()?,
        unit: votes::levels(&votes::SC8280XP_CX, cx.as_slice(), mx.as_slice()).ok()?,
        bus: BusResources {
            memory: [addr("SH0")?, addr("MC0")?, addr("ACV")?],
            config: addr("CN0")?,
        },
        from: "the Command DB",
    })
}

/// What to tell the unit: computed from the Command DB where that can be read, and otherwise
/// from the levels read on the Radxa Dragon Q8B.
pub(crate) fn told(db: Option<&MmioGrant<Bytes>>) -> Option<Told> {
    if let Some(t) = db.and_then(from_command_db) {
        return Some(t);
    }
    let (gfx, cx, mx) = (&votes::Q8B_GFX, &votes::Q8B_CX, &votes::Q8B_MX);
    Some(Told {
        core: votes::levels(&votes::SC8280XP_GX, gfx, mx).ok()?,
        unit: votes::levels(&votes::SC8280XP_CX, cx, mx).ok()?,
        bus: votes::Q8B_BUS,
        from: "the levels read on the Radxa Dragon Q8B",
    })
}
