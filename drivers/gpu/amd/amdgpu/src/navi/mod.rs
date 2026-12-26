// SPDX-License-Identifier: MIT
// Copyright 2018-2024 Advanced Micro Devices, Inc. All rights reserved.
// Copyright (c) 2026 The AbyssBSD Project
//! Navi 22 (the Radeon RX 6750 XT), without hardware: which chips it is,
//! where its registers are, and reading them as the firmware left them.
//!
//! It is of the [`crate::rdna2`] generation: its discovery table, graphics,
//! compute and DMA engines, graphics translation hub, interrupt handler and
//! most display registers are the ones there. What is its own is a memory of
//! its own, the multimedia translation hub (2.x), and the security processor
//! and power firmware (11.0.11).
//!
//! Every register list was computed from fixed segment bases, so a group is
//! read only if the chip's own discovery table gives those bases.

use alloc::vec::Vec;

use crate::rdna2::discovery::{Discovery, hw};
use crate::regs::Window;

pub mod clocks;
pub mod device;
mod fresh;
pub mod graphics;
pub mod kept;
pub mod link;
pub mod outputs;
pub mod pipe;
pub mod power;
pub mod registers;
pub mod secure_os;
mod sound;
pub mod training;

/// The PCI device IDs of Navi 22 (the reference's `CHIP_NAVY_FLOUNDER`).
pub const DEVICE_IDS: [u16; 7] = [0x73c3, 0x73da, 0x73db, 0x73dc, 0x73dd, 0x73de, 0x73df];

/// Whether `device` (vendor `0x1002`) is a Navi 22.
#[must_use]
pub fn is_navi22(device: u16) -> bool {
    DEVICE_IDS.contains(&device)
}

/// The register window: BAR5, 1 MiB.
pub const WINDOW_BYTES: usize = 1 << 20;

/// The registers read together, from the least to the most intrusive block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// The bus interface.
    Bus,
    /// The host data path.
    HostPath,
    /// The interrupt handler.
    Interrupts,
    /// The security processor's mailbox.
    Security,
    /// The power firmware's mailbox.
    Power,
    /// The multimedia translation hub.
    MemoryHub,
    /// The display.
    Display,
    /// The graphics hub and engines.
    Graphics,
}

/// A block a register list was computed for: its ID and the leading segment
/// bases the list needs.
type Block = (u16, &'static [u64]);

impl Group {
    /// Every group, in the order to read them.
    pub const ALL: [Self; 8] = [
        Self::Bus,
        Self::HostPath,
        Self::Interrupts,
        Self::Security,
        Self::Power,
        Self::MemoryHub,
        Self::Display,
        Self::Graphics,
    ];

    /// Its name, which its sysctl has too.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Bus => "bus",
            Self::HostPath => "host_path",
            Self::Interrupts => "interrupts",
            Self::Security => "security",
            Self::Power => "power",
            Self::MemoryHub => "memory_hub",
            Self::Display => "display",
            Self::Graphics => "graphics",
        }
    }

    /// The block, and the bases its list was computed from
    /// (`sienna_cichlid_ip_offset.h`).
    const fn block(self) -> Block {
        match self {
            Self::Bus => (hw::NBIF, &[0, 0x14, 0xd20]),
            Self::HostPath => (hw::HDP, &[0xf20]),
            Self::Interrupts => (hw::OSSSYS, &[0x10a0]),
            Self::Security => (hw::MP0, &[0x1_6000]),
            Self::Power => (hw::MP1, &[0x1_6000]),
            Self::MemoryHub => (hw::MMHUB, &[0x1_a000]),
            Self::Display => (hw::DMU, &[0x12, 0xc0, 0x34c0, 0x9000]),
            Self::Graphics => (hw::GC, &[0x1260, 0xa000]),
        }
    }

    const fn registers(self) -> &'static [(&'static str, usize)] {
        match self {
            Self::Bus => registers::BUS,
            Self::HostPath => registers::HOST_PATH,
            Self::Interrupts => registers::INTERRUPTS,
            Self::Security => registers::SECURITY,
            Self::Power => registers::POWER,
            Self::MemoryHub => registers::MEMORY_HUB,
            Self::Display => registers::DISPLAY,
            Self::Graphics => registers::GRAPHICS,
        }
    }
}

/// Why a group was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The table lists no such block, or lists it as fused off.
    NoBlock,
    /// The block's segment bases are not those the list was computed from.
    OtherBases(Vec<u64>),
}

/// One register read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// Its name.
    pub name: &'static str,
    /// Its byte offset.
    pub offset: usize,
    /// What it read.
    pub value: u32,
}

/// `CC_DC_PIPE_DIS`: a bit for each display pipe that is fused off.
pub const PIPE_FUSES: usize = (0x34c0 + 0xca) * 4;

/// Reads `group` with plain reads, giving each to `found` as it is read, so
/// that a log shows how far it came. A fused-off display pipe is left out.
///
/// # Errors
///
/// [`Skip`]; nothing was read.
pub fn read<W: Window + ?Sized>(
    w: &W,
    d: &Discovery,
    group: Group,
    found: &mut dyn FnMut(Reading),
) -> Result<(), Skip> {
    let (id, bases) = group.block();
    let ip = d.ip(id, 0).ok_or(Skip::NoBlock)?;
    if d.harvested(id, 0) {
        return Err(Skip::NoBlock);
    }
    if ip.bases.get(..bases.len()) != Some(bases) {
        return Err(Skip::OtherBases(ip.bases.clone()));
    }
    let mut one = |name, offset| {
        found(Reading {
            name,
            offset,
            value: w.read32(offset),
        });
    };
    for &(name, offset) in group.registers() {
        one(name, offset);
    }
    if group == Group::Display {
        let fuses = w.read32(PIPE_FUSES);
        for &(pipe, name, offset) in registers::DISPLAY_PIPES {
            if fuses >> pipe & 1 == 0 {
                one(name, offset);
            }
        }
        for &(_, name, offset) in registers::DISPLAY_LINKS {
            one(name, offset);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdna2::discovery::{Die, Harvested, Ip};
    use alloc::vec;
    use core::cell::RefCell;

    struct Reads {
        log: RefCell<Vec<usize>>,
        fuses: u32,
    }

    impl Window for Reads {
        fn read32(&self, offset: usize) -> u32 {
            self.log.borrow_mut().push(offset);
            if offset == PIPE_FUSES { self.fuses } else { 0 }
        }
        fn write32(&self, _: usize, _: u32) {
            panic!("the survey writes nothing");
        }
    }

    fn reads(fuses: u32) -> Reads {
        Reads {
            log: RefCell::new(Vec::new()),
            fuses,
        }
    }

    /// A table with every group's block at the bases the lists need.
    fn table() -> Discovery {
        let ips = Group::ALL
            .iter()
            .map(|g| {
                let (hw_id, bases) = g.block();
                let mut bases = bases.to_vec();
                bases.push(0x240_0000);
                Ip {
                    hw_id,
                    instance: 0,
                    major: 0,
                    minor: 0,
                    revision: 0,
                    flags: 0,
                    bases,
                }
            })
            .collect();
        Discovery {
            version: (1, 0),
            dies: vec![Die { id: 0, ips }],
            harvest: Vec::new(),
            gc: None,
        }
    }

    #[test]
    fn every_register_is_in_the_window_and_listed_once() {
        let w = reads(0);
        for g in Group::ALL {
            read(&w, &table(), g, &mut |_| {}).unwrap();
        }
        let mut log = w.log.into_inner();
        assert!(log.len() > 700, "{}", log.len());
        assert!(log.iter().all(|o| o % 4 == 0 && o + 4 <= WINDOW_BYTES));
        log.sort_unstable();
        // The fuses are read once more, to choose the pipes.
        let twice: Vec<_> = log.windows(2).filter(|p| p[0] == p[1]).collect();
        assert_eq!(twice, [[PIPE_FUSES, PIPE_FUSES]]);
    }

    #[test]
    fn no_semaphore_is_read() {
        let hub = |at: usize| (0x6_9b44..0x6_9b8c).contains(&at) || (0xa1b4..0xa1fc).contains(&at);
        for g in Group::ALL {
            assert!(g.registers().iter().all(|&(_, at)| !hub(at)), "{g:?}");
        }
    }

    #[test]
    fn the_registers_the_two_chips_share_are_where_the_x870es_are() {
        let find = |l: &[(&str, usize)], n: &str| l.iter().find(|(m, _)| *m == n).unwrap().1;
        assert_eq!(
            find(registers::SECURITY, "MP0_SMN_C2PMSG_33"),
            crate::rdna2::regs::MP0_C2PMSG_33
        );
        assert_eq!(
            find(registers::BUS, "RCC_DEV0_EPF0_RCC_CONFIG_MEMSIZE"),
            crate::rdna2::regs::RCC_CONFIG_MEMSIZE
        );
        for (name, at) in crate::rdna2::memory::REGISTERS {
            if name.starts_with("GC") {
                assert_eq!(find(registers::GRAPHICS, name), at[0], "{name}");
            }
        }
    }

    #[test]
    fn a_block_at_other_bases_or_fused_off_is_not_read() {
        let w = reads(0);
        let mut d = table();
        d.dies[0].ips[0].bases[2] += 4;
        assert!(matches!(
            read(&w, &d, Group::Bus, &mut |_| {}),
            Err(Skip::OtherBases(_))
        ));
        d.harvest.push(Harvested {
            hw_id: hw::DMU,
            instance: 0,
        });
        assert_eq!(
            read(&w, &d, Group::Display, &mut |_| {}),
            Err(Skip::NoBlock)
        );
        d.dies[0].ips.clear();
        assert_eq!(
            read(&w, &d, Group::Graphics, &mut |_| {}),
            Err(Skip::NoBlock)
        );
        assert!(w.log.borrow().is_empty());
    }

    #[test]
    fn a_fused_off_pipe_is_left_out() {
        let mut names = Vec::new();
        read(&reads(1 << 5), &table(), Group::Display, &mut |r| {
            names.push(r.name);
        })
        .unwrap();
        assert!(names.contains(&"OTG4_OTG_CONTROL"));
        assert!(!names.contains(&"OTG5_OTG_CONTROL"));
        assert!(names.contains(&"DIG5_DIG_BE_CNTL"));
    }
}
