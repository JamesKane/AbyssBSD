// SPDX-License-Identifier: BSD-2-Clause
//! Memory the DSP shares with this side, and the check that it reaches it.
//!
//! The DSP's accesses go through an IOMMU, in a stream of its own, and the DSP wants to be told
//! which: its low four bits go above the 32 bits of the address. An address without them, or one
//! the IOMMU does not translate, stops the whole machine (docs/hardware/radxa-dragon-q8b/README.md
//! §2.3). So a [`DspAddress`] is only made here, from memory that is translated.

use alloc::vec::Vec;
use core::mem::ManuallyDrop;

use bus::AttachCx;
use bus::iommu::Translation;
use vm::dma::{Backend, DmaCoherent, DmaConstraints, DmaTag};

use crate::bytes;
use crate::gpr::{Error, MANAGER, RESULT};
use crate::word;

/// The size and alignment of what the DSP maps.
pub const PAGE: u32 = 4096;

/// Memory mapped into the DSP, and its answer: a handle that later commands name it by.
pub const MAP: (u32, u32) = (0x0100_100c, 0x0200_1001);
pub const UNMAP: u32 = 0x0100_100d;
/// The only pool there is, and one region.
const POOL: u32 = 3 | 1 << 16;
/// Cached by the DSP, and commands give addresses, not offsets.
const PLAIN: u32 = 0;

/// Hands a block of sound to a graph, and says that it was played.
pub const PLAY: u32 = 0x0400_100a;
pub const PLAYED: u32 = 0x0500_1004;

/// Stops the graphs a list names, and the list.
pub const STOP_GRAPHS: u32 = 0x0100_1003;
const GRAPHS: u32 = 0x0800_1005;
/// What the DSP says of an empty list.
const BAD_PARAMETER: u32 = 2;
/// Where in a parameter's header the DSP leaves its verdict.
const VERDICT: usize = 12;
const NO_VERDICT: u32 = u32::MAX;

/// An address in shared memory, as the DSP takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DspAddress {
    low: u32,
    stream: u32,
}

impl DspAddress {
    pub(crate) fn new(bus: u64, stream: u32) -> Option<Self> {
        let low = u32::try_from(bus).ok()?;
        Some(Self { low, stream })
    }

    /// The address `by` bytes on.
    fn after(self, by: u32) -> Option<Self> {
        let low = self.low.checked_add(by)?;
        Some(Self { low, ..self })
    }

    /// Its low and high halves.
    fn halves(self) -> [u32; 2] {
        [self.low, self.stream & 0xf]
    }
}

/// Where the DSP's shared memory comes from.
#[derive(Debug)]
pub struct Memory {
    tag: DmaTag,
    stream: u32,
}

/// Whole pages the DSP can reach.
#[derive(Debug)]
pub struct Shared {
    memory: DmaCoherent<u8>,
    address: DspAddress,
    size: u32,
}

impl Memory {
    /// For the device being attached, if an IOMMU translates its one stream.
    pub fn new(cx: &mut AttachCx<'_>) -> Result<Self, &'static str> {
        let of = bus::manager().dma_translation(cx.sleepable(), cx.node());
        let Some(Translation::Named { streams, .. }) = of else {
            return Err("firmware names no stream");
        };
        let [only] = streams.as_slice() else {
            return Err("it has several streams");
        };
        if only.start() != only.end() {
            return Err("it has several streams");
        }
        let tag = cx.dma_tag(DmaConstraints {
            addr_bits: 32,
            align: u64::from(PAGE),
            ..DmaConstraints::UNLIMITED
        });
        let tag = tag.map_err(|_| "its stream could not be translated")?;
        Self::of(tag, *only.start()).ok_or("its stream is not translated")
    }

    /// Memory from `tag`, which `stream` goes through.
    pub(crate) fn of(tag: DmaTag, stream: u32) -> Option<Self> {
        (tag.backend() == Backend::Iommu).then_some(Self { tag, stream })
    }

    /// `pages` of zeroes.
    pub fn share(&self, pages: u32) -> Result<Shared, Error> {
        let size = pages.checked_mul(PAGE).ok_or(Error::NoMemory)?;
        let n = usize::try_from(size).map_err(|_| Error::NoMemory)?;
        let memory = self.tag.coherent(n).map_err(|_| Error::NoMemory)?;
        let address = DspAddress::new(memory.bus_addr(), self.stream).ok_or(Error::NoMemory)?;
        Ok(Shared {
            memory,
            address,
            size,
        })
    }
}

/// Memory the DSP has mapped. It stays allocated when this is dropped, as the DSP may still use
/// it; [`crate::Spf::unmap`] gives it back.
#[derive(Debug)]
pub struct Mapped {
    pub(crate) shared: ManuallyDrop<Shared>,
    /// The DSP's name for it.
    pub(crate) handle: u32,
}

impl Mapped {
    pub(crate) fn new(shared: Shared, handle: u32) -> Self {
        Self {
            shared: ManuallyDrop::new(shared),
            handle,
        }
    }

    /// Puts `sound` at `at` and gives the payload of [`PLAY`] for it, if it fits.
    #[must_use]
    pub fn block(&self, at: u32, sound: &[u8]) -> Option<Vec<u8>> {
        let size = u32::try_from(sound.len()).ok()?;
        let end = at.checked_add(size)?;
        if end > self.shared.size {
            return None;
        }
        self.shared.memory.copy_from_slice(at as usize, sound);
        Some(play(self.shared.address.after(at)?, self.handle, size))
    }
}

/// The payload of [`PLAY`]: the block, no time to play it at, and no notes about it.
pub(crate) fn play(at: DspAddress, handle: u32, size: u32) -> Vec<u8> {
    let [low, high] = at.halves();
    bytes(&[low, high, handle, size, 0, 0, 0, 0, 0, 0, 0])
}

/// What the DSP says of a block it was sent, from the opcode and payload of its packet: nothing
/// yet, or whether the block was played.
#[must_use]
pub fn played(opcode: u32, payload: &[u8]) -> Option<Result<(), Error>> {
    let status = match opcode {
        PLAYED => word(payload, 12),
        RESULT => word(payload, 4),
        _ => return None,
    };
    match status {
        Some(0) if opcode == PLAYED => Some(Ok(())),
        Some(0) => None,
        Some(e) => Some(Err(Error::Refused(e))),
        None => Some(Err(Error::Malformed)),
    }
}

impl Shared {
    /// The payload of [`MAP`].
    #[must_use]
    pub fn map(&self) -> Vec<u8> {
        map(self.address, self.size)
    }

    /// Puts a request in it that names no graph, and gives the command's payload: `handle` is
    /// what [`MAP`] answered.
    pub fn ask(&self, handle: u32) -> Vec<u8> {
        let request = request();
        self.memory.copy_from_slice(0, &request);
        data(self.address, handle, request.len())
    }

    /// Whether the DSP read that request and wrote its verdict to it.
    #[must_use]
    pub fn reached(&self, answer: &Result<Vec<u8>, Error>) -> bool {
        let mut left = [0; 4];
        self.memory.copy_to_slice(VERDICT, &mut left);
        verdict(answer, u32::from_le_bytes(left))
    }
}

/// The payload of [`MAP`] for `size` bytes at `at`.
pub(crate) fn map(at: DspAddress, size: u32) -> Vec<u8> {
    let [low, high] = at.halves();
    bytes(&[POOL, PLAIN, low, high, size])
}

/// The manager's parameter, eight bytes long: how many graphs, and nothing.
pub(crate) fn request() -> Vec<u8> {
    bytes(&[MANAGER, GRAPHS, 8, NO_VERDICT, 0, 0])
}

/// The payload of a command whose data are the `size` bytes at `at`, in what `handle` names.
pub(crate) fn data(at: DspAddress, handle: u32, size: usize) -> Vec<u8> {
    let [low, high] = at.halves();
    bytes(&[low, high, handle, u32::try_from(size).unwrap_or(0)])
}

/// Whether the DSP read [`request`] and wrote to it: had it read zeroes, they would have been a
/// request for nothing, which goes well.
pub(crate) fn verdict(answer: &Result<Vec<u8>, Error>, left: u32) -> bool {
    *answer == Err(Error::Refused(BAD_PARAMETER)) && left == BAD_PARAMETER
}
