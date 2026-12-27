// SPDX-License-Identifier: BSD-2-Clause
//! A function that does not answer is stopped if the port above it says that
//! it is cut off, and otherwise may still be running.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use ::bus::Quiesce;

use super::std::sync::Mutex;
use crate::PciAddress;
use crate::bus::{PciBusData, PciChild};
use crate::caps::{Capability, id};
use crate::config::ConfigSpace;
use crate::header::{CMD_BUS_MASTER, COMMAND};
use crate::slot::Port;

/// Functions' registers by bus and offset; what is not there reads all ones.
struct Machine(Mutex<BTreeMap<u8, BTreeMap<u16, u32>>>);

impl ConfigSpace for Machine {
    fn read32(&self, a: PciAddress, offset: u16) -> u32 {
        let m = self.0.lock().unwrap();
        m.get(&a.bus)
            .map_or(u32::MAX, |f| *f.get(&offset).unwrap_or(&0))
    }

    fn write32(&self, a: PciAddress, offset: u16, v: u32) {
        if let Some(f) = self.0.lock().unwrap().get_mut(&a.bus) {
            f.insert(offset, v);
        }
    }
}

const CAP: u16 = 0x40;
const ROOT_PORT: u32 = 0x4;
const UPSTREAM: u32 = 0x5;
const DOWNSTREAM: u32 = 0x6;

/// What a port's registers say.
#[derive(Clone, Copy)]
struct Says {
    kind: u32,
    /// Its slot is hot-pluggable, and whether a card is in it.
    slot: Option<bool>,
    /// It reports its link, and whether that is up.
    link: Option<bool>,
}

impl Says {
    fn registers(self) -> BTreeMap<u16, u32> {
        let slot = u32::from(self.slot.is_some());
        BTreeMap::from([
            (COMMAND, 0x7),
            (CAP, 0x10 | (self.kind << 4 | slot << 8) << 16),
            (CAP + 0x0c, u32::from(self.link.is_some()) << 20),
            (CAP + 0x10, u32::from(self.link == Some(true)) << (13 + 16)),
            (CAP + 0x14, slot << 6),
            (CAP + 0x18, u32::from(self.slot == Some(true)) << (6 + 16)),
        ])
    }
}

fn at(bus: u8) -> PciAddress {
    PciAddress {
        domain: 0,
        bus,
        slot: 0,
        function: 0,
    }
}

/// A function on bus `ports.len()`, behind a chain of ports from bus 0 down,
/// of which each may be missing by now; whether it is there; and how it
/// stops.
fn stops(ports: &[Option<Says>], there: bool) -> bool {
    function(ports, there).quiesce().is_ok()
}

/// The function [`stops`] is about.
fn function(ports: &[Option<Says>], there: bool) -> PciChild {
    let cfg: &'static Machine = Box::leak(Box::new(Machine(Mutex::new(BTreeMap::new()))));
    let below = |port, depth| {
        Arc::new(PciBusData {
            cfg,
            adr_paths: Vec::new(),
            intx: Vec::new(),
            depth,
            upstream: crate::requester::Upstream::Host,
            port,
            apertures: Vec::new(),
        })
    };
    let mut bus = below(None, 0);
    for (n, says) in (0u8..).zip(ports) {
        if let Some(s) = says {
            cfg.0.lock().unwrap().insert(n, s.registers());
        }
        let caps = [Capability {
            id: id::PCIE,
            offset: CAP.to_le_bytes()[0],
        }];
        bus = below(Some(Port::new(at(n), &caps, &bus)), n + 1);
    }
    let addr = at(u8::try_from(ports.len()).unwrap());
    let fake = super::Fake::default();
    fake.add(0, 0, 0, super::device(0x8086, 0x1533, 0x02_00_00, 0));
    let mut function = crate::enumerate::scan(&fake, 0, 0, 31, 0).remove(0);
    function.addr = addr;
    if there {
        let regs = BTreeMap::from([(COMMAND, u32::from(CMD_BUS_MASTER))]);
        cfg.0.lock().unwrap().insert(addr.bus, regs);
    }
    PciChild {
        vpd: sync::Once::new(),
        cfg,
        function,
        bus,
    }
}

#[test]
fn a_function_is_gone_only_if_it_is_silent_and_its_port_says_so() {
    use ::bus::ChildOps;
    let port = |up| {
        Some(Says {
            kind: ROOT_PORT,
            slot: Some(up),
            link: Some(up),
        })
    };
    assert!(!function(&[port(false)], false).present());
    assert!(function(&[port(false)], true).present());
    assert!(function(&[port(true)], false).present());
    assert!(function(&[], false).present());
}

#[test]
fn a_silent_function_is_stopped_only_if_its_port_says_so() {
    let says = |kind, slot, link| Some(Says { kind, slot, link });
    let full = says(ROOT_PORT, Some(true), Some(true));
    let empty = says(ROOT_PORT, Some(false), Some(false));
    // One that answers is stopped by its own word, whatever the port says.
    assert!(stops(&[full], true));
    assert!(stops(&[], true));
    // One that does not: pulled out, or its link down, which resets it.
    assert!(stops(&[empty], false));
    assert!(stops(&[says(ROOT_PORT, Some(false), None)], false));
    assert!(stops(&[says(ROOT_PORT, Some(true), Some(false))], false));
    assert!(stops(&[says(DOWNSTREAM, None, Some(false))], false));
    // It is there, and hides; or nobody can tell.
    assert!(!stops(&[full], false));
    assert!(!stops(&[says(ROOT_PORT, Some(false), Some(true))], false));
    assert!(!stops(&[says(ROOT_PORT, None, None)], false));
    assert!(!stops(&[], false));
    // An upstream port's link and slot are not those of what is behind it.
    assert!(!stops(&[says(UPSTREAM, Some(false), Some(false))], false));
    // Pulled out with the switch it is behind: the first port that answers
    // tells. If none does, nobody can.
    assert!(stops(&[empty, None, None], false));
    assert!(!stops(&[full, None, None], false));
    assert!(!stops(&[None, None], false));
}
