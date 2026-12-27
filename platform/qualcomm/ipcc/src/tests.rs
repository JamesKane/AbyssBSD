// SPDX-License-Identifier: BSD-2-Clause
//! A simulated controller, and shared memory laid out as the Radxa Dragon Q8B's boot firmware
//! lays it out.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::vec::Vec;

use regs::Mmio32;

use crate::doorbell::{Doorbells, Signal};
use crate::smem::{Error, Smem};

/// The controller: the signals that are up, those enabled, and what was rung.
#[derive(Default)]
struct Chip {
    up: Mutex<Vec<u32>>,
    enabled: Mutex<Vec<u32>>,
    rung: Mutex<Vec<u32>>,
}

impl Mmio32 for Chip {
    fn read32(&self, offset: usize) -> u32 {
        assert_eq!(offset, 0x10, "only the queue is read");
        let enabled = self.enabled.lock().unwrap();
        let up = self.up.lock().unwrap();
        up.iter()
            .find(|s| enabled.contains(s))
            .copied()
            .unwrap_or(u32::MAX)
    }
    fn write32(&self, offset: usize, v: u32) {
        match offset {
            0x0c => self.rung.lock().unwrap().push(v),
            0x14 => self.enabled.lock().unwrap().push(v),
            0x18 => self.enabled.lock().unwrap().retain(|s| *s != v),
            0x1c => self.up.lock().unwrap().retain(|s| *s != v),
            _ => panic!("write to {offset:#x}"),
        }
    }
}

const AUDIO: Signal = Signal { client: 3, id: 0 };

#[test]
fn a_ring_reaches_its_listener_alone() {
    let chip = Arc::new(Chip::default());
    // Firmware left another signal enabled.
    chip.enabled.lock().unwrap().push(0x6_0002);
    let bells = Doorbells::new(Arc::clone(&chip));
    let rings = Arc::new(AtomicU32::new(0));
    let r = Arc::clone(&rings);
    let count = Arc::new(move || {
        r.fetch_add(1, Ordering::Relaxed);
    });
    assert!(bells.listen(AUDIO, count.clone()));
    assert!(!bells.listen(AUDIO, count), "one listener");
    bells.ring(AUDIO);
    assert_eq!(*chip.rung.lock().unwrap(), [0x3_0000]);

    chip.up.lock().unwrap().extend([0x6_0002, 0x3_0000]);
    bells.interrupt();
    assert_eq!(rings.load(Ordering::Relaxed), 1);
    assert!(chip.up.lock().unwrap().is_empty());
    assert_eq!(*chip.enabled.lock().unwrap(), [0x3_0000]);

    bells.unlisten(AUDIO);
    assert!(chip.enabled.lock().unwrap().is_empty());
    chip.up.lock().unwrap().push(0x3_0000);
    bells.interrupt();
    assert_eq!(rings.load(Ordering::Relaxed), 1);
}

/// A signal that will not clear ends the interrupt all the same.
#[test]
fn a_stuck_signal_does_not_hang() {
    struct Stuck;
    impl Mmio32 for Stuck {
        fn read32(&self, _: usize) -> u32 {
            0x3_0000
        }
        fn write32(&self, _: usize, _: u32) {}
    }
    Doorbells::new(Stuck).interrupt();
}

const SIZE: usize = 0x20_0000;
const TABLE: usize = SIZE - 0x1000;
/// The partition's place and size.
const PART: usize = 0x4000;
const ROOM: usize = 0x1_0000;

#[derive(Debug)]
struct Words(Mutex<Vec<u32>>);

impl Mmio32 for Words {
    fn read32(&self, offset: usize) -> u32 {
        assert_eq!(offset % 4, 0);
        self.0.lock().unwrap()[offset / 4]
    }
    fn write32(&self, offset: usize, v: u32) {
        assert_eq!(offset % 4, 0);
        self.0.lock().unwrap()[offset / 4] = v;
    }
}

/// The hardware lock: a write is ignored while another holds it.
#[derive(Default)]
struct Lock(AtomicU32);

impl Mmio32 for Lock {
    fn read32(&self, _: usize) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
    fn write32(&self, _: usize, v: u32) {
        let held = self.0.load(Ordering::Relaxed);
        if v == 0 || held == 0 {
            self.0.store(v, Ordering::Relaxed);
        }
    }
}

fn memory() -> Arc<Words> {
    let m = Arc::new(Words(Mutex::new(std::vec![0; SIZE / 4])));
    let w = |at: usize, v: usize| m.write32(at, u32::try_from(v).unwrap());
    w(0x5c, 12 << 16);
    m.write32(TABLE, u32::from_le_bytes(*b"$TOC"));
    w(TABLE + 4, 1);
    w(TABLE + 8, 3);
    // Unused, then the DSP's own with another, then ours with it.
    for (n, (base, size, hosts)) in [
        (0, 0, 0xffff_ffff),
        (0x2000, 0x1000, 5 << 16 | 2),
        (PART, ROOM, 2 << 16),
    ]
    .into_iter()
    .enumerate()
    {
        let e = TABLE + 0x20 + n * 48;
        w(e, base);
        w(e + 4, size);
        w(e + 0xc, hosts);
        w(e + 0x10, 64);
    }
    m.write32(PART, u32::from_le_bytes(*b"$PRT"));
    w(PART + 4, 2 << 16);
    w(PART + 8, ROOM);
    w(PART + 0xc, 0x20);
    w(PART + 0x10, ROOM);
    m
}

fn smem(m: &Arc<Words>) -> Smem<Arc<Words>, Lock> {
    Smem::new(Arc::clone(m), SIZE, Lock::default())
}

fn pause() -> impl FnMut() {
    || panic!("nobody else holds the lock")
}

#[test]
fn items_are_allocated_once_and_found_again() {
    let m = memory();
    let s = smem(&m);
    assert_eq!(s.get(2, 478, &mut pause()).unwrap_err(), Error::NoItem);
    // What was there before shows whether it was cleared.
    m.write32(PART + 0x30, 0xdead_beef);
    let a = s.get_or_allocate(2, 478, 32, true, &mut pause()).unwrap();
    assert_eq!((a.len(), a.read32(0)), (32, 0));
    a.write32(28, 7);
    let b = s
        .get_or_allocate(2, 479, 0x4001, false, &mut pause())
        .unwrap();
    assert_eq!(b.len(), 0x4001);
    // The second is behind the first, which is found as it was left.
    assert_eq!(m.read32(PART + 0x20), 478 << 16 | 0xa5a5);
    assert_eq!(m.read32(PART + 0x50), 479 << 16 | 0xa5a5);
    assert_eq!(m.read32(PART + 0x54), 0x4008);
    assert_eq!(m.read32(PART + 0x58), 7);
    assert_eq!(m.read32(PART + 0xc), 0x60 + 0x4008);
    let again = s.get_or_allocate(2, 478, 32, true, &mut pause()).unwrap();
    assert_eq!(again.read32(28), 7);
    assert_eq!(
        s.get_or_allocate(2, 480, 0xc000, false, &mut pause())
            .unwrap_err(),
        Error::Full
    );
    assert_eq!(s.get(5, 478, &mut pause()).unwrap_err(), Error::NoPartition);
}

/// The other processor allocates from the other end.
#[test]
fn cached_items_are_found_from_the_end() {
    let m = memory();
    let first = ROOM - 64;
    let second = first - 0x40 - 64;
    for (at, item, size, padding) in [(first, 10, 0x40, 0), (second, 480, 0x80, 4)] {
        m.write32(PART + at, item << 16 | 0xa5a5);
        m.write32(PART + at + 4, size);
        m.write32(PART + at + 8, 48 << 16 | padding);
    }
    let free = second - 0x80;
    m.write32(PART + 0x10, u32::try_from(free).unwrap());
    m.write32(PART + free, 0x1234);
    let s = smem(&m);
    let i = s.get(2, 480, &mut pause()).unwrap();
    assert_eq!((i.len(), i.read32(0)), (0x7c, 0x1234));
    assert_eq!(s.get(2, 11, &mut pause()).unwrap_err(), Error::NoItem);
}

/// Whatever a word of the table or the partition says, a search ends, inside the memory.
#[test]
fn damaged_memory_is_refused() {
    let words = [0x5c, TABLE, TABLE + 4, TABLE + 8]
        .into_iter()
        .chain((0..12).map(|n| TABLE + 0x20 + 96 + n * 4))
        .chain((0..24).map(|n| PART + n * 4))
        .chain((0..4).map(|n| PART + ROOM - 64 + n * 4));
    for at in words {
        for v in [0, 1, 0x10, 0x3f, 0xffff, 0xa5a5, 0x8000_0000, u32::MAX] {
            let m = memory();
            let s = smem(&m);
            s.get_or_allocate(2, 478, 32, true, &mut pause()).unwrap();
            m.write32(PART + ROOM - 64, 10 << 16 | 0xa5a5);
            m.write32(PART + ROOM - 60, 0x40);
            m.write32(PART + 0x10, u32::try_from(ROOM - 128).unwrap());
            m.write32(at, v);
            // Panics outside the memory.
            let _ = s.get(2, 480, &mut pause());
            let _ = s.get_or_allocate(2, 479, 0x100, true, &mut pause());
        }
    }
    let m = memory();
    m.write32(PART + 0xc, 0x40);
    assert_eq!(
        smem(&m).get(2, 478, &mut pause()).unwrap_err(),
        Error::Corrupt
    );
}

#[test]
fn the_hardware_lock_is_waited_for_and_given_back() {
    let m = memory();
    let lock = Arc::new(Lock(AtomicU32::new(3)));
    let s = Smem::new(Arc::clone(&m), SIZE, Arc::clone(&lock));
    assert_eq!(s.get(2, 478, &mut || ()).unwrap_err(), Error::Locked);
    assert_eq!(lock.0.load(Ordering::Relaxed), 3, "another's lock");
    let mut waits = 0;
    let got = s.get_or_allocate(2, 478, 32, true, &mut || {
        waits += 1;
        if waits == 5 {
            lock.0.store(0, Ordering::Relaxed);
        }
    });
    assert!(got.is_ok());
    assert_eq!((waits, lock.0.load(Ordering::Relaxed)), (5, 0));
    // Given back after an error too.
    assert!(s.get(2, 1, &mut pause()).is_err());
    assert_eq!(lock.0.load(Ordering::Relaxed), 0);
}
