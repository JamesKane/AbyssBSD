// SPDX-License-Identifier: BSD-2-Clause
//! Enumeration: every function under a host bridge, depth first by bus,
//! slot, and function, following bridges to the buses firmware gave them.

use alloc::vec::Vec;

use devtree::strings::PciAddress;

use crate::bar::{self, Bar, BarError, Map};
use crate::caps::{self, Capability, ExtCapability};
use crate::config::ConfigSpace;
use crate::header::{self, BridgeBuses, Header, HeaderType};

/// A function found by [`enumerate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Where it is.
    pub addr: PciAddress,
    /// Its header.
    pub header: Header,
    /// Its implemented BARs.
    pub bars: Vec<Bar>,
    /// BARs that failed validation, by number.
    pub bad_bars: Vec<(u8, BarError)>,
    /// Its BARs as FreeBSD records them, for `/dev/pci`.
    pub maps: Vec<Map>,
    /// Its standard capabilities.
    pub caps: Vec<Capability>,
    /// Its extended capabilities (PCIe functions).
    pub ext_caps: Vec<ExtCapability>,
    /// For a bridge: its bus numbers.
    pub bridge: Option<BridgeBuses>,
    /// How many bridges are above it (0 on the host bridge's root bus).
    pub depth: u8,
}

impl Function {
    /// Whether it has address registers and none has an address: a device
    /// that came after the firmware gave addresses out.
    #[must_use]
    pub fn lacks_addresses(&self) -> bool {
        self.bars.is_empty() && self.bad_bars.iter().any(|b| b.1 == BarError::Unassigned)
    }
}

/// Why a bridge's buses were not followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeProblem {
    /// Its secondary bus is outside the host bridge's range, not above its
    /// own bus, or already seen (a loop).
    BadBus(PciAddress),
}

/// The functions under a host bridge whose root bus is `buses.start()` in
/// `segment`, and any bridges whose bus numbers could not be followed.
pub fn enumerate(
    cfg: &dyn ConfigSpace,
    segment: u32,
    buses: core::ops::RangeInclusive<u8>,
) -> (Vec<Function>, Vec<BridgeProblem>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let mut seen = [0u64; 4];
    scan_bus(
        cfg,
        segment,
        *buses.start(),
        &buses,
        SLOT_MAX,
        0,
        &mut seen,
        &mut out,
        &mut problems,
    );
    (out, problems)
}

/// The highest slot a bus can have.
pub const SLOT_MAX: u8 = 31;

/// The highest slot to look at on the bus behind a bridge whose PCI Express
/// port type is `express` (`None`: not an Express port): a root port's or a
/// switch's downstream port's link has one device, in slot 0. Reading the
/// others is not harmless everywhere. FreeBSD's `pcib_maxslots`, which leaves
/// amd64 (`amd64`) out.
#[must_use]
pub fn last_slot(express: Option<u8>, amd64: bool) -> u8 {
    const ROOT_PORT: u8 = 4;
    const DOWNSTREAM_PORT: u8 = 6;
    match express {
        Some(ROOT_PORT | DOWNSTREAM_PORT) if !amd64 => 0,
        _ => SLOT_MAX,
    }
}

/// The functions on one bus, by slot and function, without following
/// bridges: a bridge's own driver scans the bus behind it, as FreeBSD's
/// `pcib`/`pci` pairs do.
///
/// `last_slot` is the highest slot to look at ([`last_slot`]).
pub fn scan(
    cfg: &dyn ConfigSpace,
    segment: u32,
    bus: u8,
    last_slot: u8,
    depth: u8,
) -> Vec<Function> {
    rescan(cfg, segment, bus, last_slot, depth, &[]).new
}

/// What [`rescan`] found.
#[derive(Clone, Debug, Default)]
pub struct Rescan {
    /// The known functions that are still there.
    pub kept: Vec<PciAddress>,
    /// Functions that were not known.
    pub new: Vec<Function>,
}

/// [`scan`] of a bus whose functions `known` may be in use: of those, only
/// the header is read.
pub fn rescan(
    cfg: &dyn ConfigSpace,
    segment: u32,
    bus: u8,
    last_slot: u8,
    depth: u8,
    known: &[PciAddress],
) -> Rescan {
    let mut out = Rescan::default();
    for slot in 0..=last_slot {
        let f0 = PciAddress {
            domain: segment,
            bus,
            slot,
            function: 0,
        };
        let Some(h0) = header::read(cfg, f0) else {
            continue;
        };
        let functions = if h0.multifunction { 8 } else { 1 };
        for function in 0..functions {
            let addr = PciAddress { function, ..f0 };
            let h = if function == 0 {
                h0
            } else {
                match header::read(cfg, addr) {
                    Some(h) => h,
                    None => continue,
                }
            };
            if known.contains(&addr) {
                out.kept.push(addr);
                continue;
            }
            if let HeaderType::Unknown(_) = h.kind {
                continue;
            }
            out.new.push(probe(cfg, addr, h, depth));
        }
    }
    out
}

/// Sizes a present function's BARs and reads its capabilities.
fn probe(cfg: &dyn ConfigSpace, addr: PciAddress, h: Header, depth: u8) -> Function {
    let mut bars = Vec::new();
    let mut bad_bars = Vec::new();
    let (sized, maps) = bar::read_all(cfg, addr, h.kind.bars());
    for b in sized {
        match b {
            Ok(b) => bars.push(b),
            Err(e) => bad_bars.push(e),
        }
    }
    let caps = caps::list(cfg, addr);
    let ext_caps = if caps::find(&caps, caps::id::PCIE).is_some() {
        caps::ext_list(cfg, addr)
    } else {
        Vec::new()
    };
    let bridge = (h.kind == HeaderType::Bridge).then(|| header::bridge_buses(cfg, addr));
    // A bridge's subsystem IDs are in its subsystem capability, as
    // FreeBSD's `pci_read_cap` (PCIY_SUBVENDOR) takes them.
    let mut h = h;
    if h.kind == HeaderType::Bridge
        && let Some(c) = caps::find(&caps, caps::id::SUBVENDOR)
    {
        let s = cfg.read32(addr, u16::from(c.offset) + 4);
        h.ident.subvendor = s as u16;
        h.ident.subdevice = (s >> 16) as u16;
    }
    Function {
        addr,
        header: h,
        bars,
        bad_bars,
        maps,
        caps,
        ext_caps,
        bridge,
        depth,
    }
}

#[allow(clippy::too_many_arguments)]
fn scan_bus(
    cfg: &dyn ConfigSpace,
    segment: u32,
    bus: u8,
    range: &core::ops::RangeInclusive<u8>,
    slots: u8,
    depth: u8,
    seen: &mut [u64; 4],
    out: &mut Vec<Function>,
    problems: &mut Vec<BridgeProblem>,
) {
    seen[usize::from(bus / 64)] |= 1 << (bus % 64);
    for f in scan(cfg, segment, bus, slots, depth) {
        let bridge = f.bridge;
        let express = crate::requester::express_type(cfg, f.addr, &f.caps);
        let addr = f.addr;
        out.push(f);
        if let Some(b) = bridge {
            let next = b.secondary;
            let fresh = seen[usize::from(next / 64)] & (1 << (next % 64)) == 0;
            if next > bus && range.contains(&next) && fresh {
                let slots = last_slot(express, cfg!(target_arch = "x86_64"));
                scan_bus(
                    cfg,
                    segment,
                    next,
                    range,
                    slots,
                    depth + 1,
                    seen,
                    out,
                    problems,
                );
            } else if next != 0 {
                // Secondary 0: firmware left the bridge unconfigured.
                problems.push(BridgeProblem::BadBus(addr));
            }
        }
    }
}
