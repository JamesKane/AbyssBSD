// SPDX-License-Identifier: BSD-2-Clause
//! Entries in the GART for the card's own system-memory buffers (the fence
//! words, the interrupt handler's ring): memory the processor reads from its
//! cache in a few nanoseconds, where a read of video memory across the bus
//! takes most of a microsecond.
//!
//! The GART is a flat table in video memory, shared by the two translation
//! hubs (`Amd::gmc`), covering the first gigabyte of the engines' address
//! space. These addresses are above the two scan-out slots (`kms.rs`).

use alloc::sync::Arc;

use amdgpu::rdna2::gmc;
use amdgpu::rdna2::vm::{Flags, MemoryType};
use vgapci::Aperture;

use crate::amd::rdna2::{Bar5, GART_AT};

/// The fence words' page.
pub(crate) const FENCES: u64 = 0x3000_0000;
/// The interrupt handler's ring and its write-back word.
pub(crate) const INTERRUPT_RING: u64 = 0x3100_0000;
/// The pages the DMA engine copies video memory to, and how many.
pub(crate) const COPY: u64 = 0x3200_0000;
pub(crate) const COPY_PAGES: usize = 512;

/// Enters the pages at bus addresses `first`, `first + 4096`, ... (`pages`
/// of them, contiguous) in the GART at GPU address `at`: readable and
/// writeable, snooped (the processor's cache sees what an engine writes), and
/// empties the hubs' translation caches. The hubs must be set up.
pub(crate) fn map_system(gpu: &Arc<Aperture>, at: u64, first: u64, pages: usize) {
    map_pages(gpu, at, (0..pages).map(|i| Some(first + 4096 * i as u64)));
}

/// The same for pages anywhere; `None` takes an entry away.
pub(crate) fn map_pages(gpu: &Arc<Aperture>, at: u64, pages: impl Iterator<Item = Option<u64>>) {
    let flags = Flags {
        readable: true,
        writeable: true,
        executable: false,
        system: true,
        snooped: true,
        memory_type: MemoryType::Uc,
    };
    let index = usize::try_from(at >> 12).unwrap_or(0);
    for (i, page) in pages.enumerate() {
        let entry = page.map_or(0, |page| amdgpu::rdna2::vm::pte(page, flags));
        let off = GART_AT + (index + i) * 8;
        crate::amd::rdna2::gcring::write_entry(gpu, off, entry);
    }
    // The table is in video memory: the writes complete and are made
    // visible, and the hubs forget what they had translated.
    let _ = gpu.vram_read32(GART_AT + index * 8);
    let w = Bar5(gpu);
    amdgpu::rdna2::flip::hdp_flush(&w);
    for hub in crate::amd::rdna2::part(gpu).hubs() {
        let _ = gmc::invalidate(&w, hub, 0, 1000, &|| bus::manager().delay_us(10));
    }
}
