// SPDX-License-Identifier: BSD-2-Clause

extern crate std;

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use super::*;
use crate::bar::BarKind;
use crate::header::{CMD_MEMORY, COMMAND, HeaderType};

/// One fake function: config dwords, and per-BAR size masks (the bits
/// that read back after writing all-ones).
#[derive(Clone, Default)]
struct FakeFn {
    regs: BTreeMap<u16, u32>,
    bar_masks: BTreeMap<u16, u32>,
    /// Set if a BAR was written while its decoding was on.
    sized_while_decoding: bool,
    /// Writes to the command register (each is costly under a hypervisor).
    command_writes: u32,
}

#[derive(Default)]
struct Fake {
    fns: RefCell<BTreeMap<(u8, u8, u8), FakeFn>>,
    /// `decoding_paused` calls, with the command register at the time.
    pauses: RefCell<Vec<(bool, u16)>>,
}

impl Fake {
    fn add(&self, bus: u8, slot: u8, function: u8, f: FakeFn) {
        self.fns.borrow_mut().insert((bus, slot, function), f);
    }
}

impl ConfigSpace for Fake {
    fn decoding_paused(&self, a: PciAddress, paused: bool) {
        let cmd = self.read16(a, COMMAND);
        self.pauses.borrow_mut().push((paused, cmd));
    }

    fn read32(&self, a: PciAddress, offset: u16) -> u32 {
        self.fns
            .borrow()
            .get(&(a.bus, a.slot, a.function))
            .map_or(u32::MAX, |f| *f.regs.get(&offset).unwrap_or(&0))
    }

    fn write32(&self, a: PciAddress, offset: u16, v: u32) {
        let mut fns = self.fns.borrow_mut();
        let Some(f) = fns.get_mut(&(a.bus, a.slot, a.function)) else {
            return;
        };
        if offset == COMMAND {
            f.command_writes += 1;
        }
        if let Some(&mask) = f.bar_masks.get(&offset) {
            let cmd = *f.regs.get(&COMMAND).unwrap_or(&0) as u16;
            let io = f.regs.get(&offset).is_some_and(|r| r & 1 != 0);
            let decoding = if io {
                crate::header::CMD_IO
            } else {
                CMD_MEMORY
            };
            if v == u32::MAX && cmd & decoding != 0 {
                f.sized_while_decoding = true;
            }
            // Writable address bits, plus read-only flag bits kept.
            let flags = f.regs.get(&offset).copied().unwrap_or(0) & !mask;
            f.regs.insert(offset, (v & mask) | (flags & 0xf));
        } else if (0x10..=0x24).contains(&offset)
            && f.regs.get(&0xc).is_some_and(|h| (h >> 16) & 0x7f == 0)
        {
            // An unimplemented BAR is hardwired to zero, except the upper
            // half of a 64-bit BAR, which is fully writable.
            if f.regs.contains_key(&offset) && f.bar_masks.contains_key(&(offset - 4)) {
                f.regs.insert(offset, v);
            }
        } else {
            f.regs.insert(offset, v);
        }
    }
}

fn device(vendor: u16, device: u16, class: u32, header: u8) -> FakeFn {
    let mut f = FakeFn::default();
    f.regs
        .insert(0, u32::from(vendor) | (u32::from(device) << 16));
    f.regs.insert(8, (class << 8) | 1);
    f.regs.insert(0xc, u32::from(header) << 16);
    f.regs.insert(COMMAND, u32::from(CMD_MEMORY));
    f
}

fn addr(bus: u8, slot: u8, function: u8) -> PciAddress {
    PciAddress {
        domain: 0,
        bus,
        slot,
        function,
    }
}

#[test]
fn bars_are_sized_with_decoding_off_and_restored() {
    let fake = Fake::default();
    let mut f = device(0x1af4, 0x1042, 0x01_00_00, 0);
    // BAR0: 32-bit memory, 16 KiB at 0xfe00_0000.
    f.regs.insert(0x10, 0xfe00_0000);
    f.bar_masks.insert(0x10, 0xffff_c000);
    // BAR2/3: 64-bit prefetchable, 1 MiB at 0x8_0000_0000.
    f.regs.insert(0x18, 0x0000_000c);
    f.regs.insert(0x1c, 0x8);
    f.bar_masks.insert(0x18, 0xfff0_0000);
    f.bar_masks.insert(0x1c, 0xffff_ffff);
    // BAR4: I/O, 32 ports at 0xc000, decoding 16 bits.
    f.regs.insert(0x20, 0xc001);
    f.bar_masks.insert(0x20, 0x0000_ffe0);
    fake.add(0, 3, 0, f);
    let (bars, maps) = bar::read_all(&fake, addr(0, 3, 0), 6);
    // FreeBSD's records: value with type bits, log2 size.
    let m = |reg, value, size_log2| bar::Map {
        reg,
        value,
        size_log2,
    };
    assert_eq!(
        maps,
        [
            m(0x10, 0xfe00_0000, 14),
            m(0x18, 0x8_0000_000c, 20),
            m(0x20, 0xc001, 5)
        ]
    );
    assert_eq!((maps[1].base(), maps[1].size()), (0x8_0000_0000, 0x10_0000));
    assert_eq!((maps[2].base(), maps[2].is_memory()), (0xc000, false));
    assert_eq!(
        bars,
        vec![
            Ok(Bar {
                index: 0,
                kind: BarKind::Memory32,
                base: 0xfe00_0000,
                size: 0x4000,
                prefetchable: false
            }),
            Ok(Bar {
                index: 2,
                kind: BarKind::Memory64,
                base: 0x8_0000_0000,
                size: 0x10_0000,
                prefetchable: true
            }),
            Ok(Bar {
                index: 4,
                kind: BarKind::Io,
                base: 0xc000,
                size: 0x20,
                prefetchable: false
            }),
        ]
    );
    let fns = fake.fns.borrow();
    let f = &fns[&(0, 3, 0)];
    assert!(!f.sized_while_decoding);
    assert_eq!(f.regs[&0x10], 0xfe00_0000, "BAR restored");
    assert_eq!(f.regs[&0x1c], 0x8, "upper half restored");
    assert_eq!(f.regs[&COMMAND] as u16, CMD_MEMORY, "decoding restored");
    // Decoding goes off and back on once for all six slots.
    assert_eq!(f.command_writes, 2);
    // The window is announced while decoding is still on, and closed once
    // it is back on.
    assert_eq!(
        *fake.pauses.borrow(),
        [(true, CMD_MEMORY), (false, CMD_MEMORY)]
    );
}

#[test]
fn hostile_bars_are_rejected() {
    let fake = Fake::default();
    let mut f = device(0x8086, 0x1234, 0x02_00_00, 0);
    // A 64-bit BAR in slot 5: truncated.
    f.regs.insert(0x24, 0x4);
    // A non-power-of-two size.
    f.regs.insert(0x10, 0xfe00_0000);
    f.bar_masks.insert(0x10, 0xffff_a000);
    // Reserved memory type.
    f.regs.insert(0x14, 0x6);
    fake.add(0, 1, 0, f);
    let (bars, maps) = bar::read_all(&fake, addr(0, 1, 0), 6);
    // FreeBSD records the odd-sized BAR by its lowest bit, nothing else.
    assert_eq!(
        maps,
        [bar::Map {
            reg: 0x10,
            value: 0xfe00_0000,
            size_log2: 13
        }]
    );
    assert_eq!(
        bars,
        vec![
            Err((0, BarError::BadSize)),
            Err((1, BarError::ReservedType)),
            Err((5, BarError::Truncated)),
        ]
    );
}

#[test]
fn capability_loops_are_bounded() {
    let fake = Fake::default();
    let mut f = device(0x1b36, 0x0010, 0x01_08_02, 0);
    f.regs.insert(COMMAND, u32::from(CMD_MEMORY) | (0x10 << 16));
    f.regs.insert(0x34, 0x40);
    // 0x40 (PCIe) -> 0x50 (MSI-X) -> 0x40: a loop.
    f.regs.insert(0x40, 0x5010);
    f.regs.insert(0x50, 0x4011);
    // Extended: 0x100 (AER, v1) -> 0x100: a loop.
    f.regs.insert(0x100, 0x1001_0001);
    fake.add(0, 4, 0, f);
    let caps = caps::list(&fake, addr(0, 4, 0));
    assert_eq!(
        caps,
        vec![
            Capability {
                id: 0x10,
                offset: 0x40
            },
            Capability {
                id: 0x11,
                offset: 0x50
            }
        ]
    );
    let ext = caps::ext_list(&fake, addr(0, 4, 0));
    assert_eq!(
        ext,
        vec![ExtCapability {
            id: 1,
            version: 1,
            offset: 0x100
        }]
    );
}

/// The Dragon Q8B's NVMe bridge: its 32-bit window is at another address on
/// the CPU's side, its 64-bit one is not.
#[test]
fn bars_are_at_the_cpus_addresses() {
    use crate::bus::{Aperture, cpu_address};
    let a = |pci_min, pci_max, cpu_min| Aperture {
        pci_min,
        pci_max,
        cpu_min,
    };
    let q8b = [
        a(0x4000_0000, 0x4fff_ffff, 0x5_1000_0000),
        a(0x5_2000_0000, 0x5_3fff_ffff, 0x5_2000_0000),
    ];
    assert_eq!(cpu_address(&q8b, 0x4000_0000, 0x4000), Some(0x5_1000_0000));
    assert_eq!(cpu_address(&q8b, 0x4010_0000, 0x1000), Some(0x5_1010_0000));
    assert_eq!(
        cpu_address(&q8b, 0x5_2000_0000, 0x1000),
        Some(0x5_2000_0000)
    );
    // In no window, or across the end of one: nowhere the CPU can reach.
    assert_eq!(cpu_address(&q8b, 0, 0x1000), None);
    assert_eq!(cpu_address(&q8b, 0x4fff_f000, 0x2000), None);
    // The same addresses on both sides, or a bridge that gives no ranges.
    let same = [a(0x4000_0000, 0x4fff_ffff, 0x4000_0000)];
    assert_eq!(cpu_address(&same, 0x9000_0000, 0x1000), Some(0x9000_0000));
    assert_eq!(cpu_address(&[], 0x9000_0000, 0x1000), Some(0x9000_0000));
}

/// Behind a root port or a switch's downstream port only slot 0 is read, but
/// on amd64 (FreeBSD's `pcib_maxslots`).
#[test]
fn a_ports_link_has_one_slot() {
    struct Slots(RefCell<Vec<u8>>);
    impl ConfigSpace for Slots {
        fn read32(&self, a: PciAddress, _: u16) -> u32 {
            self.0.borrow_mut().push(a.slot);
            u32::MAX
        }
        fn write32(&self, _: PciAddress, _: u16, _: u32) {}
    }
    use enumerate::{last_slot, scan};
    for (express, amd64, last) in [
        (Some(4), false, 0),
        (Some(6), false, 0),
        (Some(5), false, 31),
        (Some(7), false, 31),
        (None, false, 31),
        (Some(4), true, 31),
    ] {
        assert_eq!(last_slot(express, amd64), last, "{express:?} {amd64}");
        let cfg = Slots(RefCell::default());
        assert!(scan(&cfg, 0, 1, last, 1).is_empty());
        let mut read = cfg.0.into_inner();
        read.dedup();
        assert_eq!(read, (0..=last).collect::<Vec<u8>>());
    }
}

#[test]
fn enumeration_is_depth_first_and_follows_bridges() {
    let fake = Fake::default();
    // Bus 0: host bridge at 0:0.0, a multifunction device at 0:1 with
    // functions 0 and 2, a bridge at 0:2.0 to bus 1..2, and a device at
    // 0:3.0.
    fake.add(0, 0, 0, device(0x8086, 0x29c0, 0x06_00_00, 0));
    fake.add(0, 1, 0, device(0x8086, 0x2918, 0x06_01_00, 0x80));
    fake.add(0, 1, 2, device(0x8086, 0x2922, 0x01_06_01, 0));
    let mut br = device(0x1b36, 0x000c, 0x06_04_00, 1);
    br.regs.insert(0x18, 0x0002_0100);
    fake.add(0, 2, 0, br);
    fake.add(0, 3, 0, device(0x1af4, 0x1041, 0x02_00_00, 0));
    // Bus 1: a device, and a bridge whose secondary bus loops to its own.
    fake.add(1, 0, 0, device(0x1b36, 0x0010, 0x01_08_02, 0));
    let mut bad = device(0x1b36, 0x000c, 0x06_04_00, 1);
    bad.regs.insert(0x18, 0x0001_0101);
    fake.add(1, 1, 0, bad);
    // A device on bus 5, outside every bridge: never found.
    fake.add(5, 0, 0, device(0x1234, 0x1111, 0x03_00_00, 0));

    let (fns, problems) = enumerate(&fake, 0, 0..=255);
    let found: alloc::vec::Vec<(u8, u8, u8, u8)> = fns
        .iter()
        .map(|f| (f.addr.bus, f.addr.slot, f.addr.function, f.depth))
        .collect();
    assert_eq!(
        found,
        vec![
            (0, 0, 0, 0),
            (0, 1, 0, 0),
            (0, 1, 2, 0),
            (0, 2, 0, 0),
            (1, 0, 0, 1),
            (1, 1, 0, 1),
            (0, 3, 0, 0),
        ]
    );
    assert_eq!(
        problems,
        vec![enumerate::BridgeProblem::BadBus(addr(1, 1, 0))]
    );
    assert_eq!(fns[3].header.kind, HeaderType::Bridge);
    assert_eq!(fns[3].bridge.unwrap().secondary, 1);
    assert_eq!(fns[2].header.ident.class, 0x01_06_01);
    assert_eq!(fns[2].header.ident.revision, 1);
    // A range that excludes bus 1 stops at the bridge.
    let (fns, problems) = enumerate(&fake, 0, 0..=0);
    assert_eq!(fns.len(), 5);
    assert_eq!(problems.len(), 1);
}

#[test]
fn ecam_rejects_out_of_range_addresses() {
    let mut window = vec![0u32; 2 * (1 << 20) / 4];
    window[(1 << 20) / 4 + (3 << 15) / 4] = 0x1234_5678;
    // SAFETY: a 2 MiB buffer standing in for buses 4 and 5.
    let ecam = unsafe { Ecam::new(window.as_mut_ptr().expose_provenance(), 0, 4, 5) };
    let a = PciAddress {
        domain: 0,
        bus: 5,
        slot: 3,
        function: 0,
    };
    assert_eq!(ecam.read32(a, 0), 0x1234_5678);
    assert_eq!(ecam.read16(a, 2), 0x1234);
    assert_eq!(ecam.read8(a, 1), 0x56);
    assert_eq!(ecam.read32(PciAddress { bus: 6, ..a }, 0), u32::MAX);
    assert_eq!(ecam.read32(PciAddress { domain: 1, ..a }, 0), u32::MAX);
    assert_eq!(ecam.read32(a, 4096), u32::MAX);
    ecam.write32(PciAddress { bus: 3, ..a }, 0, 0);
}

#[test]
fn interrupts_swizzle_through_bridges() {
    use ::bus::Resource;
    use alloc::vec::Vec;
    let line = |hw| Resource::Irq {
        domain: &irq_test::NONE,
        hw,
        trigger: irq::Trigger::Level,
        polarity: irq::Polarity::Low,
    };
    // A bridge in slot 2 whose four pins reach lines 10..13.
    let parent: Vec<(u8, u8, Resource)> = (0..4).map(|p| (2, p, line(10 + u32::from(p)))).collect();
    let routes = crate::bridge::swizzle(&parent, 2);
    assert_eq!(routes.len(), 32 * 4);
    let hw = |slot: u8, pin: u8| {
        routes
            .iter()
            .find(|(s, p, _)| *s == slot && *p == pin)
            .map(|(_, _, r)| match r {
                Resource::Irq { hw, .. } => *hw,
                _ => unreachable!(),
            })
    };
    // Slot 0 INTA arrives at the bridge's INTA; slot 1 INTA at its INTB;
    // slot 3 INTD at INTC ((3 + 3) % 4 = 2).
    assert_eq!(hw(0, 0), Some(10));
    assert_eq!(hw(1, 0), Some(11));
    assert_eq!(hw(3, 3), Some(12));
    // A bridge with no routes of its own passes none on.
    assert!(crate::bridge::swizzle(&parent, 5).is_empty());
}

mod irq_test {
    /// A domain for resources that are never installed.
    pub(super) struct None;

    impl irq::IrqDomain for None {
        fn name(&self) -> &'static str {
            "none"
        }
        fn connect(
            &self,
            _: u32,
            _: irq::Trigger,
            _: irq::Polarity,
            _: hal::CpuId,
        ) -> Result<u32, irq::IrqError> {
            Err(irq::IrqError::NoSuchInput)
        }
        fn disconnect(&self, _: u32, _: hal::CpuId, _: u32) {}
        fn mask(&self, _: u32) {}
        fn unmask(&self, _: u32) {}
    }

    pub(super) static NONE: None = None;
}

/// Configuration space a `PciChild` can hold: one function's dwords.
struct Shared(std::sync::Mutex<[u32; 1024]>);

impl ConfigSpace for Shared {
    fn read32(&self, _: PciAddress, offset: u16) -> u32 {
        self.0.lock().unwrap()[usize::from(offset / 4)]
    }

    fn write32(&self, _: PciAddress, offset: u16, v: u32) {
        self.0.lock().unwrap()[usize::from(offset / 4)] = v;
    }
}

#[test]
fn drivers_write_only_device_registers() {
    use crate::bus::{PciBusData, PciChild, Protected};
    use crate::header::{CMD_BUS_MASTER, CMD_IO};
    use alloc::sync::Arc;
    use alloc::vec::Vec;

    let cfg: &'static Shared = alloc::boxed::Box::leak(alloc::boxed::Box::new(Shared(
        std::sync::Mutex::new([0; 1024]),
    )));
    let addr = PciAddress {
        domain: 0,
        bus: 0,
        slot: 4,
        function: 0,
    };
    let function = Function {
        addr,
        header: header::read(
            &{
                let f = Fake::default();
                f.add(0, 4, 0, device(0x1af4, 0x1041, 0x02_00_00, 0));
                f
            },
            addr,
        )
        .unwrap(),
        bars: vec![Bar {
            index: 0,
            kind: BarKind::Io,
            base: 0x1000,
            size: 0x40,
            prefetchable: false,
        }],
        bad_bars: Vec::new(),
        maps: Vec::new(),
        caps: vec![
            Capability {
                id: caps::id::MSIX,
                offset: 0x40,
            },
            Capability {
                id: caps::id::VENDOR,
                offset: 0x50,
            },
            Capability {
                id: caps::id::MSI,
                offset: 0x60,
            },
        ],
        ext_caps: vec![ExtCapability {
            id: 1,
            version: 1,
            offset: 0x100,
        }],
        bridge: None,
        depth: 0,
    };
    let child = PciChild {
        vpd: sync::Once::new(),
        saved: sync::SpinLock::new(None),
        away: false.into(),
        unlinked: false.into(),
        cfg,
        function,
        bus: Arc::new(PciBusData {
            cfg,
            adr_paths: Vec::new(),
            intx: Vec::new(),
            depth: 0,
            upstream: crate::requester::Upstream::Host,
            port: None,
            apertures: Vec::new(),
        }),
    };
    // The header: command, BARs, bus numbers, the interrupt line.
    for off in [0x04, 0x10, 0x18, 0x3c] {
        assert_eq!(child.write32(off, 0), Err(Protected), "{off:#x}");
    }
    // Another function of the bus: its header is the bus's too.
    let other = child.neighbor(31, 1);
    for off in [0x04, 0x3f, 0x1000] {
        assert_eq!(other.write8(off, 0), Err(Protected), "{off:#x}");
    }
    assert_eq!(other.write8(0xe1, 1), Ok(()));
    assert_eq!(other.read32(0xe0), 0x100);
    assert_eq!(other.write8(0xe1, 0), Ok(()));
    // MSI-X and MSI capabilities whole (this one 64-bit with per-vector
    // masking); other capabilities' links.
    child.cfg.write16(addr, 0x62, 0x0180);
    assert_eq!(child.write32(0x48, 0), Err(Protected));
    assert_eq!(child.write32(0x4c, 1), Ok(()));
    assert_eq!(child.write16(0x50, 0), Err(Protected));
    assert_eq!(child.write16(0x52, 7), Ok(()));
    assert_eq!(child.write32(0x74, 0), Err(Protected));
    assert_eq!(child.write32(0x78, 2), Ok(()));
    // The capability is as long as its message control says: the BCM57762
    // (0x0086 as captured from the Mac Pro: 8 messages, 64-bit, no masking)
    // has its own registers from 16 bytes after its start.
    for (ctl, len) in [(0x0086, 14), (0x0006, 10), (0x0106, 20), (0x0186, 24)] {
        child.cfg.write16(addr, 0x62, ctl);
        for at in (0x60..0x7c).step_by(2) {
            let want = if at < 0x60 + len {
                Err(Protected)
            } else {
                Ok(())
            };
            let v = child.read16(at);
            assert_eq!(child.write16(at, v), want, "{ctl:#x} {at:#x}");
        }
    }
    // What a chip's own reset clears is put back, and nothing else.
    child.cfg.write16(addr, COMMAND, 0x0006);
    child.cfg.write32(addr, 0x0c, 0x10);
    child.cfg.write32(addr, 0x80, 1);
    let saved = child.save_header();
    child.cfg.write16(addr, COMMAND, 0);
    child.cfg.write32(addr, 0x0c, 0);
    child.cfg.write32(addr, 0x80, 2);
    child.restore_header(saved);
    assert_eq!(child.read16(COMMAND), 0x0006);
    assert_eq!((child.read32(0x0c), child.read32(0x80)), (0x10, 2));
    assert_eq!(child.write32(0x100, 0), Err(Protected));
    assert_eq!(child.write32(0x104, 3), Ok(()));
    // Alignment and the end of the space.
    assert_eq!(child.write16(0x53, 0), Err(Protected));
    assert_eq!(child.write16(0xffe, 4), Ok(()));
    assert_eq!(child.write32(0xffe, 0), Err(Protected));
    // A byte write changes only its byte.
    child.write32(0x80, 0x1122_3344).unwrap();
    child.write8(0x82, 0xaa).unwrap();
    assert_eq!(child.read32(0x80), 0x11aa_3344);
    // Decoding and bus mastering go through the bus. As in FreeBSD, a
    // driver that maps only memory leaves its I/O BAR's decoding off
    // (the Orange Pi's rge: `bar [10] = type I/O Port, ..., disabled`),
    // and each space is turned on only when its BAR is used.
    child.cfg.write16(addr, COMMAND, 0);
    child.enable_memory();
    child.set_bus_master(true);
    assert_eq!(child.read16(COMMAND), CMD_MEMORY | CMD_BUS_MASTER);
    child.cfg.write16(addr, COMMAND, 0);
    child.enable_io();
    assert_eq!(child.read16(COMMAND), CMD_IO);
    child.enable_memory();
    assert_eq!(child.read16(COMMAND), CMD_MEMORY | CMD_IO);
    child.set_bus_master(false);
    assert_eq!(child.read16(COMMAND), CMD_MEMORY | CMD_IO);
    // Made sure of: mastering off, and nothing else.
    child.set_bus_master(true);
    assert_eq!(::bus::Quiesce::quiesce(&child), Ok(()));
    assert_eq!(child.read16(COMMAND), CMD_MEMORY | CMD_IO);
    // What firmware turned on stays on.
    child.cfg.write16(addr, COMMAND, CMD_IO);
    child.enable_memory();
    assert_eq!(child.read16(COMMAND), CMD_MEMORY | CMD_IO);
}

/// A device in a FreeBSD `sysctl` listing: its `dev.<class>.<unit>`, its
/// address, and its `%iommu`.
type Recorded = (alloc::string::String, PciAddress, alloc::string::String);

/// `%iommu` and `%location` per device in a FreeBSD `sysctl` listing, for
/// the PCI functions (those with `dbsf=`).
fn recorded_rids(listing: &str) -> Vec<Recorded> {
    let mut iommu: BTreeMap<&str, &str> = BTreeMap::new();
    let mut at: BTreeMap<&str, PciAddress> = BTreeMap::new();
    for line in listing.lines() {
        if let Some((dev, v)) = line.split_once(".%iommu:") {
            iommu.insert(dev, v.trim());
        } else if let Some((dev, v)) = line.split_once(".%location: ")
            && let Some(d) = v
                .split_whitespace()
                .find_map(|w| w.strip_prefix("dbsf=pci"))
        {
            let n: Vec<u32> = d.split(':').map(|x| x.parse().unwrap()).collect();
            at.insert(
                dev,
                PciAddress {
                    domain: n[0],
                    bus: u8::try_from(n[1]).unwrap(),
                    slot: u8::try_from(n[2]).unwrap(),
                    function: u8::try_from(n[3]).unwrap(),
                },
            );
        }
    }
    at.into_iter()
        .map(|(dev, a)| (dev.into(), a, iommu.get(dev).copied().unwrap_or("").into()))
        .collect()
}

/// `%iommu` against FreeBSD's: bhyve's functions, all on the root bus,
/// and the Orange Pi 6 Plus's root ports with a PCIe device behind each.
#[test]
fn requester_ids_match_freebsd() {
    use crate::requester::Upstream;
    let show = |rid: Option<u16>| {
        let mut s = alloc::string::String::new();
        devtree::strings::iommu_rid(&mut s, rid).unwrap();
        s
    };
    let bhyve = recorded_rids(include_str!(
        "../../../tests/corpus/freebsd/bhyve/sysctl-dev.txt"
    ));
    assert!(bhyve.len() >= 12, "{bhyve:?}");
    for (dev, a, want) in &bhyve {
        assert_eq!(a.bus, 0, "{dev}");
        assert_eq!(&show(Upstream::Host.requester(*a, false)), want, "{dev}");
    }
    let opi6p = recorded_rids(include_str!(
        "../../../tests/corpus/opi6p/freebsd/sysctl-a.txt"
    ));
    assert_eq!(opi6p.len(), 8, "{opi6p:?}");
    let root_buses = [48, 96, 144, 192];
    for (dev, a, want) in &opi6p {
        let up = if root_buses.contains(&a.bus) {
            Upstream::Host
        } else {
            let port = PciAddress {
                bus: a.bus - 1,
                slot: 0,
                function: 0,
                ..*a
            };
            Upstream::Host.behind(port, Some(0x4))
        };
        assert_eq!(&show(up.requester(*a, true)), want, "{dev}");
    }
}

/// The ITS's `GITS_TRANSLATER` in the tests below.
const TRANSLATER: u64 = 0x0808_0000 + 0x1_0040;
/// Where the fake domain maps the doorbell page.
const DOORBELL_IOVA: u64 = 0x7000;

/// The platform's composer, as the ITS: every message is a write to
/// `GITS_TRANSLATER`. The MSI-X table "mapping" is host memory.
struct FakeIts;

// SAFETY: `map` returns a leaked array of 64 dwords, more than any table
// these tests enable (16 bytes an entry), and never unmaps it.
unsafe impl msi::MsiPlatform for FakeIts {
    fn compose(&self, _: PciAddress, _: hal::CpuId) -> Option<(u64, u32, u32)> {
        Some((TRANSLATER, 7, 8192))
    }
    fn release(&self, _: PciAddress, _: hal::CpuId, _: u32) {}
    /// As an ITS from CPU 0 to 1, and with a message for each CPU beyond.
    fn move_to(&self, _: PciAddress, _: irq::Place, cpu: hal::CpuId) -> Option<msi::Moved> {
        Some(match cpu.0 {
            0 | 1 => msi::Moved::Behind,
            n => msi::Moved::Message {
                addr: TRANSLATER + 4,
                data: 7 + n,
                root: 8192 + n,
            },
        })
    }
    fn doorbell(&self, _: PciAddress) -> Option<u64> {
        Some(TRANSLATER)
    }
    fn map(&self, _: u64, _: u64) -> Option<usize> {
        let table: &'static mut [u32; 64] =
            alloc::boxed::Box::leak(alloc::boxed::Box::new([0; 64]));
        Some((&raw mut *table).expose_provenance())
    }
    fn unmap(&self, _: usize, _: u64) {}
    fn raise(&self, at: irq::Place) {
        RAISED.store(at.root, core::sync::atomic::Ordering::Relaxed);
    }
}

/// The root id [`FakeIts`] was last asked to raise.
static RAISED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

static FAKE_ITS: FakeIts = FakeIts;

/// Held by each test with inputs in [`msi::PCI_MSI`]: their functions have one
/// address, and one put to sleep takes the others along.
static MSI_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn msi_test() -> std::sync::MutexGuard<'static, ()> {
    msi::set_platform(&FAKE_ITS);
    MSI_TEST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An IOMMU domain that maps one doorbell page, as `sys/iommu`'s does
/// (the real one is tested against the SMMU model in `drivers/iommu/smmu`).
#[derive(Default)]
struct FakeDomain {
    page: std::sync::Mutex<Option<u64>>,
    maps: core::sync::atomic::AtomicUsize,
    fail: bool,
}

impl vm::dma::IoDomain for FakeDomain {
    fn reach(&self) -> u64 {
        1 << 40
    }
    fn map(
        &self,
        _: &[(u64, u64)],
        _: bool,
        _: &vm::dma::DmaConstraints,
    ) -> Result<vm::dma::IoMapping, vm::dma::DmaError> {
        unreachable!()
    }
    fn unmap(&self, _: &vm::dma::IoMapping) -> vm::dma::Reach {
        vm::dma::Reach::Gone
    }
    fn doorbell(&self, pa: u64) -> Result<u64, vm::dma::DmaError> {
        if self.fail {
            return Err(vm::dma::DmaError::NoMemory);
        }
        let mut g = self.page.lock().unwrap();
        match *g {
            Some(p) if p != pa & !0xfff => Err(vm::dma::DmaError::Unsatisfiable),
            Some(_) => Ok(DOORBELL_IOVA + pa % 0x1000),
            None => {
                *g = Some(pa & !0xfff);
                self.maps
                    .fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                Ok(DOORBELL_IOVA + pa % 0x1000)
            }
        }
    }
}

/// A function with an MSI-X capability at 0x40 (four entries, table at
/// BAR 0) and a 64-bit MSI one at 0x60.
fn msi_function() -> crate::bus::PciChild {
    let bar = Bar {
        index: 0,
        kind: BarKind::Memory64,
        base: 0x1000_0000,
        size: 0x4000,
        prefetchable: false,
    };
    msix_function(3, 0, vec![bar])
}

/// The same with `last + 1` entries, the table where `table` (the
/// capability's word: an offset, and the BAR in the low three bits) says
/// among `bars`.
fn msix_function(last: u32, table: u32, bars: Vec<Bar>) -> crate::bus::PciChild {
    use crate::bus::{PciBusData, PciChild};
    use alloc::sync::Arc;

    let cfg: &'static Shared = alloc::boxed::Box::leak(alloc::boxed::Box::new(Shared(
        std::sync::Mutex::new([0; 1024]),
    )));
    let a = addr(0, 3, 0);
    cfg.write32(a, 0x40, 0x11 | (0x60 << 8) | (last << 16));
    cfg.write32(a, 0x44, table);
    cfg.write32(a, 0x60, 0x05 | (1 << 7) << 16);
    let function = Function {
        addr: a,
        header: header::read(
            &{
                let f = Fake::default();
                f.add(0, 3, 0, device(0x1b36, 0x0010, 0x01_08_02, 0));
                f
            },
            a,
        )
        .unwrap(),
        bars,
        bad_bars: Vec::new(),
        maps: Vec::new(),
        caps: vec![
            Capability {
                id: caps::id::MSIX,
                offset: 0x40,
            },
            Capability {
                id: caps::id::MSI,
                offset: 0x60,
            },
        ],
        ext_caps: Vec::new(),
        bridge: None,
        depth: 0,
    };
    PciChild {
        vpd: sync::Once::new(),
        saved: sync::SpinLock::new(None),
        away: false.into(),
        unlinked: false.into(),
        cfg,
        function,
        bus: Arc::new(PciBusData {
            cfg,
            adr_paths: Vec::new(),
            intx: Vec::new(),
            depth: 0,
            upstream: crate::requester::Upstream::Host,
            port: None,
            apertures: Vec::new(),
        }),
    }
}

/// docs/drivers/iommu.md §4.8: a translated function's messages are written to
/// the doorbell's mapping in its domain (FreeBSD's `iommu_map_msi` when
/// they are enabled, `iommu_translate_msi` when each is composed); a
/// pass-through context or none keeps the physical address; a domain that
/// cannot map the doorbell fails the allocation and leaves the function
/// as it was.
#[test]
fn messages_go_through_the_functions_domain() {
    use ::bus::iommu::Context;
    use alloc::sync::Arc;
    use core::sync::atomic::Ordering::Relaxed;
    use irq::IrqDomain;

    let _one = msi_test();
    let child = msi_function();
    let cpu = hal::CpuId::BOOT;
    let (edge, high) = (irq::Trigger::Edge, irq::Polarity::High);

    // MSI-X, translated: the doorbell is mapped once, at enable.
    let domain = Arc::new(FakeDomain::default());
    let ctx = Context::Translated(Arc::clone(&domain) as _);
    let hws = msi::enable_msix(&child, 2, Some(&ctx)).unwrap();
    assert_eq!(hws.len(), 2);
    assert_eq!(domain.maps.load(Relaxed), 1);
    assert_eq!(*domain.page.lock().unwrap(), Some(TRANSLATER & !0xfff));
    // The inputs hold the domain (the window lives while they do).
    assert_eq!(Arc::strong_count(&domain), 4);
    let table = msi::PCI_MSI.table_of(hws[0]).expect("an MSI-X input");
    let read = |entry: usize, dword: usize| {
        // SAFETY: the fake platform's table, 64 dwords, leaked.
        unsafe { core::ptr::with_exposed_provenance::<u32>(table + entry * 16 + dword * 4).read() }
    };
    for (i, &hw) in hws.iter().enumerate() {
        assert_eq!(msi::PCI_MSI.connect(hw, edge, high, cpu), Ok(8192));
        let addr = u64::from(read(i, 0)) | u64::from(read(i, 1)) << 32;
        assert_eq!(addr, DOORBELL_IOVA + 0x40, "entry {i}");
        assert_eq!(read(i, 2), 7);
    }
    assert_eq!(domain.maps.load(Relaxed), 1);
    msi::PCI_MSI.remove(&hws);
    msi::disable_msix(&child);
    assert_eq!(Arc::strong_count(&domain), 2);

    // MSI, pass-through (a virtio device without ACCESS_PLATFORM) and
    // without a context (no IOMMU): the physical address.
    for ctx in [Some(Context::PassThrough), None] {
        let hw = msi::enable_msi(&child, ctx.as_ref()).unwrap();
        assert_eq!(msi::PCI_MSI.connect(hw, edge, high, cpu), Ok(8192));
        let addr = u64::from(child.read32(0x64)) | u64::from(child.read32(0x68)) << 32;
        assert_eq!(addr, TRANSLATER);
        assert_eq!(child.read16(0x6c), 7);
        msi::PCI_MSI.remove(&[hw]);
        msi::disable_msi(&child);
    }

    // A domain that cannot map the doorbell: no messages, nothing enabled.
    let broken = Arc::new(FakeDomain {
        fail: true,
        ..FakeDomain::default()
    });
    let ctx = Context::Translated(Arc::clone(&broken) as _);
    let before = (
        child.read32(0x40),
        child.read32(0x60),
        child.read16(COMMAND),
    );
    assert_eq!(
        msi::enable_msix(&child, 2, Some(&ctx)),
        Err(msi::MsiError::Iommu)
    );
    assert_eq!(
        msi::enable_msi(&child, Some(&ctx)),
        Err(msi::MsiError::Iommu)
    );
    assert_eq!(
        (
            child.read32(0x40),
            child.read32(0x60),
            child.read16(COMMAND)
        ),
        before
    );
    assert_eq!(Arc::strong_count(&broken), 2);
}

/// Moving a message's interrupt to another CPU (`pci_remap_intr_method`): the
/// function gets the new message, through its domain, once its root id is
/// published; or keeps the one it has if the platform moved what is behind
/// it, or if publishing failed.
#[test]
fn a_moved_message_is_rewritten_when_it_changes() {
    use ::bus::iommu::Context;
    use alloc::sync::Arc;
    use irq::{IrqDomain, IrqError, Place};

    let _one = msi_test();
    let child = msi_function();
    let (edge, high) = (irq::Trigger::Edge, irq::Polarity::High);
    let at = Place {
        cpu: hal::CpuId::BOOT,
        root: 8192,
    };
    let domain = Arc::new(FakeDomain::default());
    let ctx = Context::Translated(Arc::clone(&domain) as _);

    let hws = msi::enable_msix(&child, 1, Some(&ctx)).unwrap();
    let table = msi::PCI_MSI.table_of(hws[0]).expect("an MSI-X input");
    let msix = || {
        [0, 1, 2, 3].map(|dword| {
            // SAFETY: the fake platform's table, 64 dwords, leaked.
            unsafe { core::ptr::with_exposed_provenance::<u32>(table + dword * 4).read() }
        })
    };
    let msi_child = msi_function();
    let hw = msi::enable_msi(&msi_child, None).unwrap();
    let msi_regs = || {
        (
            msi_child.read16(0x62) & 1,
            msi_child.read32(0x64),
            msi_child.read16(0x6c),
        )
    };
    for hw in [hws[0], hw] {
        assert_eq!(
            msi::PCI_MSI.connect(hw, edge, high, hal::CpuId::BOOT),
            Ok(8192)
        );
    }
    let before = (msix(), msi_regs());
    for hw in [hws[0], hw] {
        let mut unused = |_| panic!("the root id stays");
        let moved = msi::PCI_MSI.retarget(hw, at, hal::CpuId(1), &mut unused);
        assert_eq!(moved, Ok(8192));
        let mut fails = |_| Err(IrqError::Busy);
        let moved = msi::PCI_MSI.retarget(hw, at, hal::CpuId(2), &mut fails);
        assert_eq!(moved, Err(IrqError::Busy));
    }
    assert_eq!((msix(), msi_regs()), before);
    for hw in [hws[0], hw] {
        let mut published = None;
        let moved = msi::PCI_MSI.retarget(hw, at, hal::CpuId(2), &mut |root| {
            assert_eq!(msi_regs(), before.1, "written before it is published");
            published = Some(root);
            Ok(())
        });
        assert_eq!((moved, published), (Ok(8194), Some(8194)));
        if hw == hws[0] {
            // Still masked, and at the doorbell's mapping.
            assert_eq!(msix(), [(DOORBELL_IOVA + 0x44) as u32, 0, 9, 1]);
        }
    }
    // After a move each is raised once, the one with a mask too: some
    // functions forget what came while it was set.
    for (hw, root) in [(hws[0], 8194), (hw, 8195)] {
        let cpu = hal::CpuId(2);
        msi::PCI_MSI.raise(hw, Place { cpu, root });
        assert_eq!(RAISED.load(core::sync::atomic::Ordering::Relaxed), root);
    }
    // Off, having no mask, until it is unmasked.
    assert_eq!(msi_regs(), (0, (TRANSLATER + 4) as u32, 9));
    msi::PCI_MSI.unmask(hw);
    assert_eq!(msi_regs(), (1, (TRANSLATER + 4) as u32, 9));
    msi::PCI_MSI.remove(&hws);
    msi::PCI_MSI.remove(&[hw]);
}

/// The MSI-X table is in the BAR whose register the capability names, not
/// the BAR of that position: the Dell OptiPlex 3060's network and disk
/// controllers, whose tables are away from their registers and after or
/// before 64-bit and I/O ones (tests/corpus/opt3060, `pciconf -lvbc`).
#[test]
fn an_msix_table_is_found_by_its_bars_register() {
    let bar = |index, kind, base, size| Bar {
        index,
        kind,
        base,
        size,
        prefetchable: false,
    };
    use BarKind::{Io, Memory32, Memory64};
    let re0 = vec![
        bar(0, Io, 0x3000, 0x100),
        bar(2, Memory64, 0xd130_4000, 0x1000),
        bar(4, Memory64, 0xd130_0000, 0x4000),
    ];
    let ahci0 = vec![
        bar(0, Memory32, 0xd149_0000, 0x8000),
        bar(1, Memory32, 0xd149_f000, 0x100),
        bar(2, Io, 0x4090, 8),
        bar(3, Io, 0x4080, 4),
        bar(4, Io, 0x4060, 0x20),
        bar(5, Memory32, 0xd140_0000, 0x8_0000),
    ];
    for (last, table, bars, want) in [(3, 4, re0, 0xd130_0000), (0, 0, ahci0, 0xd149_0000)] {
        let child = msix_function(last, table, bars);
        let table = msi::msix_table(&child, 1);
        assert_eq!(table, Ok((want, 16)));
    }
}

mod dev_pci;
mod ordering;
mod slot;

/// A bridge's windows as FreeBSD's `pcib_probe_windows` reads them: QEMU's
/// root port (I/O implemented but closed, a 32-bit memory window, a
/// 64-bit prefetchable one), and a bridge whose I/O and prefetchable base
/// registers are hardwired to zero (the Sky1's root ports have no I/O
/// window).
#[test]
fn bridge_windows() {
    use crate::bridge::{Window, windows};
    /// Header type 1 registers; writes to `fixed` offsets' low half are
    /// lost.
    struct Bridge {
        regs: RefCell<BTreeMap<u16, u32>>,
        fixed: Vec<u16>,
    }
    impl ConfigSpace for Bridge {
        fn read32(&self, _: PciAddress, offset: u16) -> u32 {
            *self.regs.borrow().get(&offset).unwrap_or(&0)
        }
        fn write32(&self, _: PciAddress, offset: u16, v: u32) {
            let mut regs = self.regs.borrow_mut();
            let old = *regs.get(&offset).unwrap_or(&0);
            let keep = if self.fixed.contains(&offset) {
                0xffff
            } else {
                0
            };
            regs.insert(offset, (v & !keep) | (old & keep));
        }
    }
    let qemu = Bridge {
        regs: RefCell::new(BTreeMap::from([
            // I/O base 0xf1 (32-bit), limit 0x01: closed.
            (0x1c, 0x0000_01f1),
            // Memory 0x8100_0000-0x811f_ffff.
            (0x20, 0x8110_8100),
            // Prefetchable 64-bit, 0xc0_0000_0000-0xc0_01ff_ffff.
            (0x24, 0x01f1_0001),
            (0x28, 0xc0),
            (0x2c, 0xc0),
        ])),
        fixed: Vec::new(),
    };
    let w = windows(&qemu, addr(0, 3, 0));
    assert_eq!(
        w.io,
        Some(Window {
            base: 0xf000,
            limit: 0x0fff,
            max: 0xffff_ffff
        })
    );
    assert!(!w.io.unwrap().is_open());
    assert_eq!(
        w.mem,
        Window {
            base: 0x8100_0000,
            limit: 0x811f_ffff,
            max: 0xffff_ffff
        }
    );
    assert_eq!(
        w.pmem,
        Some(Window {
            base: 0xc0_0000_0000,
            limit: 0xc0_01ff_ffff,
            max: u64::MAX
        })
    );
    let sky1 = Bridge {
        regs: RefCell::new(BTreeMap::from([(0x20, 0x6000_6000)])),
        fixed: vec![0x1c, 0x24],
    };
    let w = windows(&sky1, addr(192, 0, 0));
    assert_eq!((w.io, w.pmem), (None, None));
    assert_eq!((w.mem.base, w.mem.limit), (0x6000_0000, 0x600f_ffff));
    assert!(w.mem.is_open());
    // The probe put back what it wrote.
    assert_eq!(*sky1.regs.borrow().get(&0x1c).unwrap(), 0);
}

/// A function on `cfg` for a driver, with those extended capabilities.
fn child_on(
    cfg: &'static (dyn ConfigSpace + Sync),
    ext_caps: Vec<ExtCapability>,
) -> crate::bus::PciChild {
    use crate::bus::{PciBusData, PciChild};
    use alloc::sync::Arc;
    let addr = PciAddress {
        domain: 0,
        bus: 0,
        slot: 4,
        function: 0,
    };
    let function = Function {
        addr,
        header: header::read(
            &{
                let f = Fake::default();
                f.add(0, 4, 0, device(0x1002, 0x164e, 0x03_00_00, 0));
                f
            },
            addr,
        )
        .unwrap(),
        bars: Vec::new(),
        bad_bars: Vec::new(),
        maps: Vec::new(),
        caps: Vec::new(),
        ext_caps,
        bridge: None,
        depth: 0,
    };
    PciChild {
        vpd: sync::Once::new(),
        saved: sync::SpinLock::new(None),
        away: false.into(),
        unlinked: false.into(),
        cfg,
        function,
        bus: Arc::new(PciBusData {
            cfg,
            adr_paths: Vec::new(),
            intx: Vec::new(),
            depth: 0,
            upstream: crate::requester::Upstream::Host,
            port: None,
            apertures: Vec::new(),
        }),
    }
}

#[test]
fn a_functions_configuration_space_is_saved_and_put_back_after_a_reset() {
    let cfg: &'static Shared = alloc::boxed::Box::leak(alloc::boxed::Box::new(Shared(
        std::sync::Mutex::new([0; 1024]),
    )));
    let child = child_on(cfg, Vec::new());
    {
        let mut c = cfg.0.lock().unwrap();
        // Memory decoding and bus mastering on, status bits set.
        c[1] = 0x0210_0006;
        // A base address register, the message-signalled interrupt's
        // address and data, an extended capability's body.
        c[4] = 0xe000_000c;
        c[0x68 / 4] = 0xfee0_0000;
        c[0x6c / 4] = 0x0000_4041;
        c[0x108 / 4] = 0x1234_5678;
    }
    let saved = child.save_state();
    assert_eq!(saved.dword(0x10), Some(0xe000_000c));
    // The reset clears everything.
    cfg.0.lock().unwrap().fill(0);
    child.restore_state(&saved);
    let c = cfg.0.lock().unwrap();
    assert_eq!(c[4], 0xe000_000c, "the base address register");
    assert_eq!(c[0x68 / 4], 0xfee0_0000, "the interrupt's address");
    assert_eq!(c[0x6c / 4], 0x0000_4041, "its data");
    assert_eq!(c[0x108 / 4], 0x1234_5678, "an extended capability");
    // The command register is back, without the status half.
    assert_eq!(c[1], 0x0000_0006);
}

/// A function with one resizable base address register, 64 bits wide: it
/// takes the address bits above its size, and a new size clears it.
struct Resizable(Shared);

impl ConfigSpace for Resizable {
    fn read32(&self, a: PciAddress, offset: u16) -> u32 {
        self.0.read32(a, offset)
    }

    fn write32(&self, a: PciAddress, offset: u16, v: u32) {
        let mib = 1u64 << ((self.read32(a, 0x208) >> 8) & 0x3f);
        let mask = !((mib << 20) - 1);
        #[allow(clippy::cast_possible_truncation, reason = "the halves of the mask")]
        let v = match offset {
            0x10 => v & mask as u32 | 0xc,
            0x14 => v & (mask >> 32) as u32,
            0x208 => {
                assert_eq!(
                    self.read16(a, COMMAND) & CMD_MEMORY,
                    0,
                    "resized while decoding"
                );
                self.0.write32(a, 0x10, 0xc);
                self.0.write32(a, 0x14, 0);
                v
            }
            _ => v,
        };
        self.0.write32(a, offset, v);
    }
}

#[test]
fn a_reset_that_resizes_a_window_leaves_it_where_it_was() {
    let cfg: &'static Resizable = alloc::boxed::Box::leak(alloc::boxed::Box::new(Resizable(
        Shared(std::sync::Mutex::new([0; 1024])),
    )));
    let child = child_on(
        cfg,
        alloc::vec![ExtCapability {
            id: crate::caps::id::RESIZABLE_BAR,
            version: 1,
            offset: 0x200,
        }],
    );
    let set = |at: usize, v: u32| cfg.0.0.lock().unwrap()[at / 4] = v;
    // The Navi 22 in the build server: 256 MiB at 0x5000_0000.
    set(0x04, 0x0010_0006);
    set(0x10, 0x5000_000c);
    set(0x208, 0x0000_0820);
    let saved = child.save_state();
    // The reset: 16 GiB, and decoding was left on.
    set(0x04, 0x0010_0002);
    set(0x10, 0x0000_000c);
    set(0x208, 0x0000_0e20);
    child.restore_state(&saved);
    let c = cfg.0.0.lock().unwrap();
    assert_eq!((c[4], c[5]), (0x5000_000c, 0));
    assert_eq!(c[0x208 / 4], 0x0000_0820);
    assert_eq!(c[1], 0x0000_0006);
}

#[test]
fn a_rescan_reads_only_the_header_of_what_is_known() {
    let fake = Fake::default();
    let with_bar = |d: u16, header: u8, base: u32| {
        let mut f = device(0x1af4, d, 0x01_00_00, header);
        f.regs.insert(0x10, base);
        f.bar_masks.insert(0x10, 0xffff_c000);
        f
    };
    fake.add(0, 3, 0, with_bar(0x1042, 0x80, 0xfe00_0000));
    fake.add(0, 3, 2, with_bar(0x1043, 0, 0xfe00_4000));
    fake.add(0, 5, 0, with_bar(0x1044, 0, 0));
    // Known: one that is still there, and one that has gone.
    let known = [addr(0, 3, 0), addr(0, 4, 0)];
    let r = crate::enumerate::rescan(&fake, 0, 0, 31, 0, &known);
    assert_eq!(r.kept, [addr(0, 3, 0)]);
    let new: Vec<_> = r
        .new
        .iter()
        .map(|f| (f.addr, f.lacks_addresses()))
        .collect();
    assert_eq!(new, [(addr(0, 3, 2), false), (addr(0, 5, 0), true)]);
    // Sizing a function turns its decoding off: not of one in use.
    let writes = |s, f| fake.fns.borrow()[&(0, s, f)].command_writes;
    assert_eq!((writes(3, 0), writes(3, 2)), (0, 2));
}

/// A function with capabilities at 0x40 (PCI Express, an endpoint with a
/// function level reset or not) and 0x80 (power management), whose registers
/// a reset puts back as after power on.
struct Resets {
    regs: std::sync::Mutex<[u32; 1024]>,
    fresh: [u32; 1024],
    /// Resets so far.
    count: core::sync::atomic::AtomicU32,
    /// Reads of the vendor to answer with all ones after one.
    silent: core::sync::atomic::AtomicU32,
}

impl Resets {
    fn new(flr: bool, keeps_in_d3: bool) -> &'static Self {
        let mut r = [0; 1024];
        r[0] = 0x1042_1af4;
        r[0x40 / 4] = 0x0002_8010;
        r[0x44 / 4] = u32::from(flr) << 28;
        r[0x80 / 4] = 0x0003_0001;
        r[0x84 / 4] = u32::from(keeps_in_d3) << 3;
        alloc::boxed::Box::leak(alloc::boxed::Box::new(Self {
            regs: std::sync::Mutex::new(r),
            fresh: r,
            count: 0.into(),
            silent: 0.into(),
        }))
    }

    fn child(&'static self) -> crate::bus::PciChild {
        let mut c = child_on(self, Vec::new());
        c.function.caps = vec![
            Capability {
                id: caps::id::PCIE,
                offset: 0x40,
            },
            Capability {
                id: caps::id::PM,
                offset: 0x80,
            },
        ];
        c
    }
}

impl ConfigSpace for Resets {
    fn read32(&self, _: PciAddress, offset: u16) -> u32 {
        use core::sync::atomic::Ordering::Relaxed;
        if offset == 0 && self.silent.load(Relaxed) > 0 {
            self.silent.fetch_sub(1, Relaxed);
            return u32::MAX;
        }
        self.regs.lock().unwrap()[usize::from(offset) / 4]
    }

    fn write32(&self, _: PciAddress, offset: u16, v: u32) {
        use core::sync::atomic::Ordering::Relaxed;
        let mut r = self.regs.lock().unwrap();
        let i = usize::from(offset) / 4;
        let flr = offset == 0x48 && v & 1 << 15 != 0 && r[0x44 / 4] & 1 << 28 != 0;
        let wakes = offset == 0x84 && r[i] & 3 == 3 && v & 3 == 0 && v & 8 == 0;
        if flr || wakes {
            *r = self.fresh;
            self.count.fetch_add(1, Relaxed);
            self.silent.fetch_max(3, Relaxed);
        } else if offset != 0 {
            r[i] = v;
        }
    }
}

#[test]
fn a_reset_function_gets_its_registers_back() {
    use core::sync::atomic::Ordering::Relaxed;
    let pause = |_| {};
    for (flr, keeps, resets) in [
        (true, true, true),
        (false, false, true),
        (true, false, true),
        (false, true, false),
    ] {
        let cfg = Resets::new(flr, keeps);
        let child = cfg.child();
        let a = child.function.addr;
        assert_eq!(child.can_reset(), resets);
        cfg.write32(a, 0x10, 0xfe00_0000);
        cfg.write32(a, 0x3c, 0x0000_000b);
        cfg.write32(a, 0x48, 0x2810);
        cfg.write16(a, COMMAND, 0x0406);
        let before = *cfg.regs.lock().unwrap();
        child.save();
        let done = child.reset_alone(&pause);
        if !resets {
            assert_eq!(done, Err(abi::errno::Errno::EOPNOTSUPP));
            assert_eq!(
                (cfg.count.load(Relaxed), *cfg.regs.lock().unwrap()),
                (0, before)
            );
            continue;
        }
        assert_eq!((done, cfg.count.load(Relaxed)), (Ok(()), 1));
        assert_eq!(*cfg.regs.lock().unwrap(), cfg.fresh);
        child.restore();
        assert_eq!(*cfg.regs.lock().unwrap(), before, "flr {flr}");
        // One that never answers again.
        cfg.silent.store(u32::MAX, Relaxed);
        assert_eq!(child.reset_alone(&pause), Err(abi::errno::Errno::ETIMEDOUT));
    }
}

/// A function asleep comes out of a reset, its own or one of what is above
/// it, awake and as it was; and is left alone if that did not end.
#[test]
fn a_sleeping_function_is_reset() {
    use core::sync::atomic::Ordering::Relaxed;
    let pause = |_| {};
    for (flr, keeps) in [(true, true), (true, false), (false, false), (false, true)] {
        let cfg = Resets::new(flr, keeps);
        let child = alloc::sync::Arc::new(cfg.child());
        let a = child.function.addr;
        cfg.write32(a, 0x10, 0xfe00_0000);
        cfg.write16(a, COMMAND, 0x0406);
        let before = *cfg.regs.lock().unwrap();
        let sleep = || {
            child.save();
            child.put_to_sleep(&pause);
            assert_eq!(child.read16(0x84) & 3, 3);
        };
        if child.can_reset() {
            sleep();
            assert_eq!(child.reset_alone(&pause), Ok(()));
            child.restore();
            assert_eq!(*cfg.regs.lock().unwrap(), before);
            // Nothing is left to do for its resume.
            cfg.write16(a, COMMAND, 0x0400);
            assert_eq!(child.wake_up(&pause), Ok(()));
            assert_eq!(child.read16(COMMAND), 0x0400);
            cfg.write16(a, COMMAND, 0x0406);
        }
        // What is above it is reset, and it only wakes.
        let below = [alloc::sync::Arc::clone(&child)];
        sleep();
        assert_eq!(crate::power::around(&below, &pause, || Ok(())), Ok(()));
        assert_eq!(*cfg.regs.lock().unwrap(), before);
        // The link did not come back.
        sleep();
        let asleep = *cfg.regs.lock().unwrap();
        let resets = cfg.count.load(Relaxed);
        let lost = Err(abi::errno::Errno::ETIMEDOUT);
        assert_eq!(crate::power::around(&below, &pause, || lost), lost);
        assert_eq!(child.wake_up(&pause), Err(abi::errno::Errno::ENXIO));
        assert_eq!(*cfg.regs.lock().unwrap(), asleep);
        assert_eq!(cfg.count.load(Relaxed), resets);
        // A later one brings it.
        assert_eq!(crate::power::around(&below, &pause, || Ok(())), Ok(()));
        assert_eq!(*cfg.regs.lock().unwrap(), before);
    }
}

/// An interrupt moved, masked or unmasked while its function sleeps changes
/// nothing there, and is right once the function is back.
#[test]
fn messages_changed_in_a_functions_sleep_are_written_after_it() {
    use irq::{IrqDomain, Place};

    let _one = msi_test();
    let child = msi_function();
    let (edge, high) = (irq::Trigger::Edge, irq::Polarity::High);
    let boot = hal::CpuId::BOOT;
    let hws = msi::enable_msix(&child, 2, None).unwrap();
    let table = msi::PCI_MSI.table_of(hws[0]).expect("an MSI-X input");
    let at = |entry: usize, dword: usize| {
        core::ptr::with_exposed_provenance_mut::<u32>(table + entry * 16 + dword * 4)
    };
    let read = |entry| {
        [0, 2, 3].map(|dword| {
            // SAFETY: the fake platform's table, 64 dwords, leaked.
            unsafe { at(entry, dword).read() }
        })
    };
    for &hw in &hws {
        msi::PCI_MSI.connect(hw, edge, high, boot).unwrap();
        msi::PCI_MSI.unmask(hw);
    }
    let control = child.read16(0x42);
    msi::sleep(child.function.addr);
    child.save();
    // It loses its table, and its message control.
    for entry in 0..2 {
        for (dword, v) in [(0, 0), (2, 0), (3, 1)] {
            // SAFETY: as in `read`.
            unsafe { at(entry, dword).write(v) }
        }
    }
    child.cfg.write16(child.function.addr, 0x42, 3);
    msi::PCI_MSI.mask(hws[0]);
    let from = Place {
        cpu: boot,
        root: 8192,
    };
    let moved = msi::PCI_MSI.retarget(hws[1], from, hal::CpuId(2), &mut |_| Ok(()));
    assert_eq!(moved, Ok(8194));
    assert_eq!((read(0), read(1)), ([0, 0, 1], [0, 0, 1]), "asleep");
    child.restore();
    assert_eq!(read(0), [TRANSLATER as u32, 7, 1]);
    assert_eq!(read(1), [(TRANSLATER + 4) as u32, 9, 0]);
    assert_eq!(child.read16(0x42), control);
    // Awake, changes reach it again.
    msi::PCI_MSI.unmask(hws[0]);
    assert_eq!(read(0)[2], 0);
    msi::PCI_MSI.remove(&hws);
}
