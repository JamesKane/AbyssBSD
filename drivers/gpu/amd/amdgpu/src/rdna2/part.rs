// SPDX-License-Identifier: MIT
// Copyright 2018-2024 Advanced Micro Devices, Inc. All rights reserved.
// Copyright (c) 2026 The AbyssBSD Project
//! Which chip of the generation it is, and what differs between them where
//! the same steps are taken.

use crate::rdna2::gmc::Hub;
use crate::regs::Window;

/// The chips driven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The graphics of the Ryzen 7000 desktop processors, with video memory
    /// carved out of the system's.
    Raphael,
    /// The Radeon RX 6750 XT and its relatives, with memory of their own.
    Navi22,
}

impl Part {
    /// The part with PCI device ID `device`.
    #[must_use]
    pub fn of(device: u16) -> Self {
        if crate::navi::is_navi22(device) {
            Self::Navi22
        } else {
            Self::Raphael
        }
    }

    /// Its multimedia translation hub.
    #[must_use]
    pub const fn memory_hub(self) -> Hub {
        match self {
            Self::Raphael => Hub::Mm,
            Self::Navi22 => Hub::Mm2,
        }
    }

    /// Both translation hubs.
    #[must_use]
    pub const fn hubs(self) -> [Hub; 2] {
        [Hub::Gfx, self.memory_hub()]
    }

    /// The GPU address of video memory's first byte, as the display has it
    /// (`DCN_VM_FB_LOCATION_BASE`).
    pub fn video_memory<W: Window + ?Sized>(self, w: &W) -> u64 {
        let at = match self {
            Self::Raphael => crate::rdna2::flip::FB_LOCATION_BASE,
            Self::Navi22 => 0xe54c,
        };
        u64::from(w.read32(at) & 0xffff) << 24
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;
    impl Window for Fixed {
        fn read32(&self, o: usize) -> u32 {
            match o {
                0xe4d4 => 0xf400,
                0xe54c => 0xabcd_8000,
                _ => panic!("{o:#x}"),
            }
        }
        fn write32(&self, _: usize, _: u32) {}
    }

    #[test]
    fn each_part_has_its_own_hub_and_memory_base() {
        assert_eq!(Part::of(0x73df), Part::Navi22);
        assert_eq!(Part::of(0x164e), Part::Raphael);
        assert_eq!(Part::Raphael.hubs(), [Hub::Gfx, Hub::Mm]);
        assert_eq!(Part::Navi22.hubs(), [Hub::Gfx, Hub::Mm2]);
        assert_eq!(Part::Raphael.video_memory(&Fixed), 0xf4_0000_0000);
        assert_eq!(Part::Navi22.video_memory(&Fixed), 0x80_0000_0000);
    }
}
