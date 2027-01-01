// SPDX-License-Identifier: BSD-2-Clause
//! What the 3D core needs of the host (03 §2, §3, §7): its microcode, the ring and the two
//! small buffers its command processor writes for the host, all in the upper table of the
//! core's bank of the SMMU; and the memory its zap shader is loaded to.

use adreno::core3d::Addresses;
use adreno::ring;
use adreno::smmu::{KERNEL_BASE, Map};
use bus::MmioGrant;
use qcom_scm::image;
use regs::Bytes;
use vm::dma::{DmaCoherent, DmaTag};

/// The microcode's name as `firmware(9)` finds it, and the most it may be.
pub(crate) const MICROCODE: &str = "qcom/a660_sqe.fw";
const MICROCODE_MAX: usize = 1 << 20;
/// What precedes the microcode in its file.
const MICROCODE_HEADER: usize = 4;

/// The core's addresses of the buffers: the microcode has the megabyte it may fill.
pub(crate) const AT: Addresses = Addresses {
    microcode: KERNEL_BASE + 0x0010_0000,
    ring: KERNEL_BASE + 0x0080_0000,
    shadow: KERNEL_BASE + 0x0081_0000,
};
pub(crate) const BOOKKEEPING_AT: u64 = KERNEL_BASE + 0x0082_0000;

const PAGE_WORDS: usize = 1024;
/// The word of the bookkeeping buffer the fence is in ([`ring::FENCE_AT`]).
const FENCE_WORD: usize = 1;
/// The words of the bookkeeping buffer a submission's statistics begin at, and a record's.
const STATISTICS_WORD: usize = 4;
const RECORD_WORDS: usize = 8;

/// The core's buffers, kept for the driver's life.
pub(crate) struct Memory {
    microcode: DmaCoherent<u8>,
    ring: DmaCoherent<u32>,
    shadow: DmaCoherent<u32>,
    bookkeeping: DmaCoherent<u32>,
}

impl Memory {
    /// The buffers, with the microcode of `file` in its own.
    pub(crate) fn new(tag: &DmaTag, file: &[u8]) -> Result<Self, &'static str> {
        let code = file
            .get(MICROCODE_HEADER..)
            .filter(|c| !c.is_empty() && c.len() <= MICROCODE_MAX && c.len().is_multiple_of(4))
            .ok_or("the microcode file is not one")?;
        let none = |_| "no memory for the core's buffers";
        let words = |n: usize| tag.coherent::<u32>(n).map_err(none);
        let m = Self {
            microcode: tag.coherent::<u8>(code.len()).map_err(none)?,
            ring: words(ring::WORDS as usize)?,
            shadow: words(PAGE_WORDS)?,
            bookkeeping: words(PAGE_WORDS)?,
        };
        m.microcode.copy_from_slice(0, code);
        for i in 0..PAGE_WORDS {
            m.shadow.write(i, 0);
            m.bookkeeping.write(i, 0);
        }
        Ok(m)
    }

    /// Each buffer: the core's address of it, its physical address, its length, and how the
    /// core reaches it. Only the microcode is read by an unprivileged master.
    pub(crate) fn mappings(&self) -> [(u64, u64, u64, Map); 4] {
        let privileged = |read_only| Map {
            privileged: true,
            read_only,
            cached: false,
        };
        let code = Map {
            privileged: false,
            read_only: true,
            cached: false,
        };
        [
            (
                AT.microcode,
                self.microcode.bus_addr(),
                self.microcode.len() as u64,
                code,
            ),
            (
                AT.ring,
                self.ring.bus_addr(),
                u64::from(ring::BYTES),
                privileged(true),
            ),
            (AT.shadow, self.shadow.bus_addr(), 0x1000, privileged(false)),
            (
                BOOKKEEPING_AT,
                self.bookkeeping.bus_addr(),
                0x1000,
                privileged(false),
            ),
        ]
    }

    /// The statistics the command processor stored for submission `seq`: its own cycle counter
    /// and the always-on counter, each at the start and at the end.
    pub(crate) fn statistics(&self, seq: u32) -> [u64; 4] {
        let at = STATISTICS_WORD + RECORD_WORDS * (seq as usize % 64);
        core::array::from_fn(|i| {
            let (low, high) = (
                self.bookkeeping.read(at + 2 * i),
                self.bookkeeping.read(at + 2 * i + 1),
            );
            u64::from(low) | u64::from(high) << 32
        })
    }
}

impl ring::Memory for Memory {
    fn write(&self, index: u32, value: u32) {
        if index < ring::WORDS {
            self.ring.write(index as usize, value);
        }
    }

    fn shadow(&self) -> u32 {
        self.shadow.read(0)
    }

    fn set_shadow(&self, value: u32) {
        self.shadow.write(0, value);
    }

    fn fence(&self) -> u32 {
        self.bookkeeping.read(FENCE_WORD)
    }

    fn set_fence(&self, value: u32) {
        self.bookkeeping.write(FENCE_WORD, value);
    }

    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }
}

/// The zap shader's memory, mapped until the image is in it.
pub(crate) struct Window(pub(crate) MmioGrant<Bytes>);

impl image::Memory for Window {
    fn write8(&self, at: usize, v: u8) {
        if at < self.0.len() {
            self.0.write8(at, v);
        }
    }

    fn write64(&self, at: usize, v: u64) {
        if at.checked_add(8).is_some_and(|end| end <= self.0.len()) {
            self.0.write64(at, v);
        }
    }
}
