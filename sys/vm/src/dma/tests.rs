// SPDX-License-Identifier: BSD-2-Clause
#![allow(clippy::cast_possible_truncation)] // test arena sizes and indices are small

extern crate std;

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

/// Fake physical memory: an arena whose byte `pa` is physical address `pa`,
/// with a first-fit page allocator and a log of cache operations.
struct Fake {
    base: usize,
    size: u64,
    used: Mutex<Vec<bool>>,
    log: Mutex<Vec<(&'static str, usize, usize)>>,
    uncaches: AtomicBool,
}

impl Fake {
    fn new(size: u64) -> &'static Self {
        let mem = vec![0u8; size as usize + PAGE_SIZE as usize].leak();
        let base = (mem.as_mut_ptr() as usize).next_multiple_of(PAGE_SIZE as usize);
        Box::leak(Box::new(Self {
            base,
            size,
            used: Mutex::new(vec![false; (size / PAGE_SIZE) as usize]),
            log: Mutex::new(Vec::new()),
            uncaches: AtomicBool::new(false),
        }))
    }

    fn pages_used(&self) -> usize {
        self.used.lock().unwrap().iter().filter(|&&u| u).count()
    }

    /// A buffer at physical address `pa` (pages already taken).
    fn buf_at(&'static self, pa: u64, len: usize) -> FakeBuf {
        FakeBuf { mem: self, pa, len }
    }

    fn take(&self, pa: u64, bytes: u64) {
        let mut used = self.used.lock().unwrap();
        for p in pa / PAGE_SIZE..(pa + bytes).div_ceil(PAGE_SIZE) {
            used[p as usize] = true;
        }
    }
}

// SAFETY: allocations are disjoint pages of the leaked arena.
unsafe impl DmaMemory for Fake {
    fn alloc(&self, bytes: u64, align: u64, below: u64) -> Option<u64> {
        self.alloc_within(bytes, align, 0, below)
    }

    fn alloc_within(&self, bytes: u64, align: u64, above: u64, below: u64) -> Option<u64> {
        let pages = (bytes / PAGE_SIZE) as usize;
        let step = (align / PAGE_SIZE).max(1) as usize;
        let mut used = self.used.lock().unwrap();
        let top = (below.min(self.size) / PAGE_SIZE) as usize;
        let low = above.div_ceil(PAGE_SIZE) as usize;
        let low = low.next_multiple_of(step);
        let first = (low..top.saturating_sub(pages - 1))
            .step_by(step)
            .find(|&p| p + pages <= top && used[p..p + pages].iter().all(|&u| !u))?;
        used[first..first + pages]
            .iter_mut()
            .for_each(|u| *u = true);
        Some(first as u64 * PAGE_SIZE)
    }

    unsafe fn free(&self, pa: u64, bytes: u64) {
        let mut used = self.used.lock().unwrap();
        for p in pa / PAGE_SIZE..(pa + bytes) / PAGE_SIZE {
            assert!(used[p as usize], "double free");
            used[p as usize] = false;
        }
    }

    fn virt(&self, pa: u64) -> NonNull<u8> {
        NonNull::new((self.base + pa as usize) as *mut u8).unwrap()
    }

    fn phys(&self, va: *const u8) -> Option<u64> {
        let va = va as usize;
        (self.base..self.base + self.size as usize)
            .contains(&va)
            .then(|| (va - self.base) as u64)
    }

    fn clean(&self, va: *const u8, len: usize) {
        self.log
            .lock()
            .unwrap()
            .push(("clean", va as usize - self.base, len));
    }

    fn invalidate(&self, va: *const u8, len: usize) {
        self.log
            .lock()
            .unwrap()
            .push(("invalidate", va as usize - self.base, len));
    }

    unsafe fn uncache(&self, pa: u64, bytes: u64) -> bool {
        let does = self.uncaches.load(Ordering::Relaxed);
        if does {
            let entry = ("uncache", pa as usize, bytes as usize);
            self.log.lock().unwrap().push(entry);
        }
        does
    }
}

/// A buffer living in fake physical memory.
struct FakeBuf {
    mem: &'static Fake,
    pa: u64,
    len: usize,
}

impl core::fmt::Debug for FakeBuf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "FakeBuf({:#x}, {})", self.pa, self.len)
    }
}

impl FakeBuf {
    fn bytes(&self) -> &[u8] {
        // SAFETY: the test reserved these bytes of the arena.
        unsafe { core::slice::from_raw_parts(self.mem.virt(self.pa).as_ptr(), self.len) }
    }
    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, exclusively.
        unsafe { core::slice::from_raw_parts_mut(self.mem.virt(self.pa).as_ptr(), self.len) }
    }
}

// SAFETY: the arena bytes the test reserved for this buffer.
unsafe impl DmaBuf for FakeBuf {
    fn range(&self, _: usize) -> (*mut u8, usize) {
        (self.mem.virt(self.pa).as_ptr(), self.len)
    }
}

const MIB: u64 = 1 << 20;

fn bits(addr_bits: u8) -> DmaConstraints {
    DmaConstraints {
        addr_bits,
        ..DmaConstraints::UNLIMITED
    }
}

regs::device_shared! {
    struct Entry { a: u32, b: u32 }
}

#[test]
fn constraints_combine() {
    let parent = DmaConstraints {
        addr_bits: 32,
        boundary: Some(1 << 32),
        ..DmaConstraints::UNLIMITED
    };
    let child = DmaConstraints {
        addr_bits: 64,
        align: 4096,
        boundary: Some(1 << 16),
        max_segments: 32,
        coherency: Coherency::NonCoherent,
        ..DmaConstraints::UNLIMITED
    };
    let c = parent.intersect(&child);
    assert_eq!(
        (c.addr_bits, c.align, c.boundary, c.max_segments),
        (32, 4096, Some(1 << 16), 32)
    );
    assert_eq!(c.coherency, Coherency::NonCoherent);
    assert_eq!(c.limit(), 1 << 32);
    assert_eq!(DmaConstraints::UNLIMITED.limit(), u64::MAX);
}

#[test]
fn backend_follows_reach() {
    let mem = Fake::new(8 * MIB);
    assert_eq!(
        DmaTag::new(mem, bits(32), 8 * MIB).backend(),
        Backend::Direct
    );
    assert_eq!(
        DmaTag::new(mem, bits(22), 8 * MIB).backend(),
        Backend::Bounce
    );
    let child = DmaTag::new(mem, bits(64), 8 * MIB).derive(&bits(20), 8 * MIB);
    assert_eq!(child.backend(), Backend::Bounce);
}

#[test]
fn coherent_memory() {
    let mem = Fake::new(8 * MIB);
    let tag = DmaTag::new(mem, bits(22), 8 * MIB);
    let before = mem.pages_used();
    {
        let ring: DmaCoherent<Entry> = tag.coherent(1024).unwrap();
        assert_eq!(ring.len(), 1024);
        assert!(ring.bus_addr() + 8 * 1024 <= 4 * MIB, "within reach");
        assert_eq!(ring.read(7).a, 0, "zeroed");
        ring.write(7, Entry { a: 1, b: 2 });
        assert_eq!(ring.read(7).b, 2);
        assert_eq!(mem.pages_used(), before + 2);
    }
    assert_eq!(mem.pages_used(), before, "freed on drop");
}

#[test]
#[should_panic(expected = "DMA index out of range")]
fn coherent_index_is_checked() {
    let mem = Fake::new(MIB);
    let ring: DmaCoherent<Entry> = DmaTag::new(mem, bits(64), MIB).coherent(4).unwrap();
    let _ = ring.read(4);
}

#[test]
fn coherent_byte_offsets() {
    let mem = Fake::new(MIB);
    let block: DmaCoherent<u8> = DmaTag::new(mem, bits(64), MIB).coherent(64).unwrap();
    block.write_at::<u64>(8, 0x1122_3344_5566_7788);
    block.write_at::<u16>(18, 0xabcd);
    assert_eq!(block.read_at::<u32>(8), 0x5566_7788);
    assert_eq!(block.read(18), 0xcd);
    assert_eq!(block.read_at::<u16>(18), 0xabcd);
    assert_eq!(block.read_at::<u64>(56), 0, "the last word is in range");
}

#[test]
#[should_panic(expected = "DMA offset out of range")]
fn coherent_offsets_are_checked() {
    let mem = Fake::new(MIB);
    let block: DmaCoherent<u8> = DmaTag::new(mem, bits(64), MIB).coherent(64).unwrap();
    let _ = block.read_at::<u32>(62);
}

#[test]
#[should_panic(expected = "DMA offset out of range")]
fn coherent_offsets_must_be_aligned() {
    let mem = Fake::new(MIB);
    let block: DmaCoherent<u8> = DmaTag::new(mem, bits(64), MIB).coherent(64).unwrap();
    block.write_at::<u16>(3, 1);
}

#[test]
fn direct_stream_segments() {
    let mem = Fake::new(8 * MIB);
    let c = DmaConstraints {
        max_segment: 4096,
        boundary: Some(8192),
        max_segments: 8,
        ..DmaConstraints::UNLIMITED
    };
    let tag = DmaTag::new(mem, c, 8 * MIB);
    // Three pages' worth starting mid-page: pieces of at most 4 KiB that
    // never cross an 8 KiB line (crossing a page line is fine).
    mem.take(MIB, 4 * PAGE_SIZE);
    let s = tag
        .map::<dir::ToDevice, _>(mem.buf_at(MIB + 512, 3 * 4096))
        .unwrap();
    assert!(!s.bounced());
    let total: u64 = s.segments().iter().map(|g| g.len).sum();
    assert_eq!(total, 3 * 4096);
    assert_eq!(
        s.segments()[0],
        Segment {
            bus: MIB + 512,
            len: 4096
        }
    );
    assert_eq!(
        s.segments()[1],
        Segment {
            bus: MIB + 4608,
            len: 8192 - 4608
        },
        "stops at 8 KiB"
    );
    assert!(
        s.segments()
            .iter()
            .all(|g| g.len <= 4096 && g.bus / 8192 == (g.bus + g.len - 1) / 8192)
    );
    let buf = s.unmap();
    // Too many segments: the buffer comes back.
    let few = DmaTag::new(
        mem,
        DmaConstraints {
            max_segments: 2,
            ..c
        },
        8 * MIB,
    );
    let (buf, e) = few.map::<dir::FromDevice, _>(buf).unwrap_err();
    assert_eq!(e, DmaError::TooManySegments);
    assert_eq!(buf.len, 3 * 4096);
}

#[test]
fn many_segments_spill() {
    let mem = Fake::new(8 * MIB);
    let c = DmaConstraints {
        max_segment: 512,
        ..DmaConstraints::UNLIMITED
    };
    let tag = DmaTag::new(mem, c, 8 * MIB);
    mem.take(MIB, 2 * PAGE_SIZE);
    let s = tag
        .map::<dir::FromDevice, _>(mem.buf_at(MIB, 2 * 4096))
        .unwrap();
    let want: Vec<Segment> = (0..16)
        .map(|i| Segment {
            bus: MIB + i * 512,
            len: 512,
        })
        .collect();
    assert_eq!(s.segments(), &want[..]);
    // Mapped again: the same segments.
    let s = tag.map::<dir::ToDevice, _>(s.unmap()).unwrap();
    assert_eq!(s.segments(), &want[..]);
    // A single page is one segment, kept without spilling.
    let one = DmaTag::new(mem, DmaConstraints::UNLIMITED, 8 * MIB)
        .map::<dir::ToDevice, _>(s.unmap())
        .unwrap();
    assert!(matches!(one.map, Map::One(_)));
    assert_eq!(
        one.segments(),
        [Segment {
            bus: MIB,
            len: 2 * 4096
        }]
    );
}

/// Several fake buffers as one, in order (a gather of pages).
#[derive(Debug)]
struct FakeGather(Vec<FakeBuf>);

// SAFETY: its buffers' ranges, in order.
unsafe impl DmaBuf for FakeGather {
    fn ranges(&self) -> usize {
        self.0.len()
    }
    fn range(&self, i: usize) -> (*mut u8, usize) {
        self.0[i].range(0)
    }
}

#[test]
fn gathered_ranges_join_when_adjacent() {
    let mem = Fake::new(8 * MIB);
    let tag = DmaTag::new(mem, bits(64), 8 * MIB);
    mem.take(MIB, 4 * PAGE_SIZE);
    mem.take(3 * MIB, PAGE_SIZE);
    // Two pages back to back, then one elsewhere.
    let g = FakeGather(vec![
        mem.buf_at(MIB, PAGE_SIZE as usize),
        mem.buf_at(MIB + PAGE_SIZE, PAGE_SIZE as usize),
        mem.buf_at(3 * MIB, 512),
    ]);
    let m = tag.map::<dir::ToDevice, _>(g).unwrap();
    assert!(!m.bounced());
    let segs: Vec<(u64, u64)> = m.segments().iter().map(|s| (s.bus, s.len)).collect();
    assert_eq!(segs, vec![(MIB, 2 * PAGE_SIZE), (3 * MIB, 512)]);
    assert_eq!(m.unmap().total(), 2 * PAGE_SIZE as usize + 512);
}

/// A buffer that counts its drops.
struct Counted(FakeBuf, std::sync::Arc<core::sync::atomic::AtomicUsize>);

// SAFETY: the inner buffer's.
unsafe impl DmaBuf for Counted {
    fn ranges(&self) -> usize {
        self.0.ranges()
    }
    fn range(&self, i: usize) -> (*mut u8, usize) {
        self.0.range(i)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.1.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Only `unmap` gives a buffer back: one the device may still use, or that
/// was dropped with whatever held it, is never used again.
#[test]
fn a_mapped_buffer_goes_back_only_by_unmap() {
    let mem = Fake::new(8 * MIB);
    let drops = std::sync::Arc::new(core::sync::atomic::AtomicUsize::new(0));
    let count = || drops.load(core::sync::atomic::Ordering::Relaxed);
    // In place, and bounced.
    for reach in [32, 22] {
        let tag = DmaTag::new(mem, bits(reach), 8 * MIB);
        let map = || {
            let buf = Counted(mem.buf_at(5 * MIB, 512), std::sync::Arc::clone(&drops));
            tag.map::<dir::FromDevice, _>(buf).ok().unwrap()
        };
        let (before, used) = (count(), mem.pages_used());
        drop(map());
        assert_eq!(count(), before);
        let quarantined = quarantined_bytes();
        map().keep();
        assert_eq!(count(), before);
        assert!(quarantined_bytes() >= quarantined + 512);
        let bounces = usize::from(reach == 22);
        assert_eq!(mem.pages_used(), used + 2 * bounces);
        drop(map().unmap());
        assert_eq!(count(), before + 1);
        assert_eq!(mem.pages_used(), used + 2 * bounces);
    }
}

#[test]
fn gathered_ranges_bounce_in_order() {
    let mem = Fake::new(8 * MIB);
    let tag = DmaTag::new(mem, bits(22), 8 * MIB);
    // Out of a 22-bit device's reach: bounced, ranges copied in order.
    mem.take(5 * MIB, PAGE_SIZE);
    mem.take(6 * MIB, PAGE_SIZE);
    let mut a = mem.buf_at(5 * MIB, 100);
    let mut b = mem.buf_at(6 * MIB, 50);
    a.bytes_mut().fill(1);
    b.bytes_mut().fill(2);
    let out = tag.map::<dir::ToDevice, _>(FakeGather(vec![a, b])).unwrap();
    assert!(out.bounced());
    let seg = out.segments()[0];
    // SAFETY: the bounce page the device would read.
    let seen = unsafe { core::slice::from_raw_parts(mem.virt(seg.bus).as_ptr(), 150) };
    assert!(seen[..100].iter().all(|&x| x == 1) && seen[100..].iter().all(|&x| x == 2));
    // And back, range by range.
    let g = out.unmap();
    let inn = tag.map::<dir::FromDevice, _>(g).unwrap();
    let seg = inn.segments()[0];
    // SAFETY: the device's write into the bounce page.
    unsafe {
        let p = mem.virt(seg.bus).as_ptr();
        p.write_bytes(3, 100);
        p.add(100).write_bytes(4, 50);
    }
    let g = inn.unmap();
    assert!(g.0[0].bytes().iter().all(|&x| x == 3) && g.0[1].bytes().iter().all(|&x| x == 4));
}

#[test]
fn bounced_stream_round_trip() {
    let mem = Fake::new(8 * MIB);
    let tag = DmaTag::new(mem, bits(22), 8 * MIB);
    let before = mem.pages_used();
    // A buffer at 6 MiB is out of a 22-bit device's reach.
    mem.take(6 * MIB, PAGE_SIZE);
    let mut buf = mem.buf_at(6 * MIB, 100);
    buf.bytes_mut().copy_from_slice(&[7u8; 100]);
    let out = tag.map::<dir::ToDevice, _>(buf).unwrap();
    assert!(out.bounced());
    let seg = out.segments()[0];
    assert!(seg.bus + seg.len <= 4 * MIB);
    // SAFETY: the bounce page the device would read.
    let seen = unsafe { core::slice::from_raw_parts(mem.virt(seg.bus).as_ptr(), 100) };
    assert!(seen.iter().all(|&b| b == 7), "data copied out");
    let buf = out.unmap();
    assert_eq!(mem.pages_used(), before + 1, "bounce page freed");

    // The device writes: data is copied back on unmap.
    let inn = tag.map::<dir::FromDevice, _>(buf).unwrap();
    let seg = inn.segments()[0];
    // SAFETY: the device's write into the bounce page.
    unsafe { mem.virt(seg.bus).as_ptr().write_bytes(9, 100) };
    let buf = inn.unmap();
    assert!(buf.bytes().iter().all(|&b| b == 9));
}

#[test]
fn non_coherent_syncs() {
    let mem = Fake::new(4 * MIB);
    let tag = DmaTag::new(
        mem,
        DmaConstraints {
            coherency: Coherency::NonCoherent,
            ..DmaConstraints::UNLIMITED
        },
        4 * MIB,
    );
    mem.take(MIB, PAGE_SIZE);
    mem.log.lock().unwrap().clear();
    let buf = tag
        .map::<dir::ToDevice, _>(mem.buf_at(MIB, 64))
        .unwrap()
        .unmap();
    let _ = tag.map::<dir::FromDevice, _>(buf).unwrap().unmap();
    let log = mem.log.lock().unwrap().clone();
    assert_eq!(
        log,
        [
            ("clean", MIB as usize, 64),
            ("invalidate", MIB as usize, 64),
            ("invalidate", MIB as usize, 64)
        ]
    );
}

/// A device that does not snoop never writes into a cache line that holds
/// anything else: the line's write-back would undo what it wrote.
#[test]
fn a_shared_cache_line_is_bounced_for_a_device_that_does_not_snoop() {
    let mem = Fake::new(4 * MIB);
    let tag = |coherency| {
        DmaTag::new(
            mem,
            DmaConstraints {
                coherency,
                ..DmaConstraints::UNLIMITED
            },
            4 * MIB,
        )
    };
    mem.take(MIB, PAGE_SIZE);
    let tag_nc = tag(Coherency::NonCoherent);
    for (at, len, bounced) in [
        (0, 64, false),
        (128, 512, false),
        (0, 2, true),
        (64, 65, true),
        (8, 64, true),
    ] {
        let buf = || mem.buf_at(MIB + at, len);
        let m = tag_nc.map::<dir::FromDevice, _>(buf()).unwrap();
        assert_eq!(m.bounced(), bounced, "{len} bytes at {at}");
        let _ = m.unmap();
        // Nothing to undo where the device only reads, or snoops.
        let m = tag_nc.map::<dir::ToDevice, _>(buf()).unwrap();
        assert!(!m.bounced());
        let _ = m.unmap();
        let m = tag(Coherency::Coherent)
            .map::<dir::FromDevice, _>(buf())
            .unwrap();
        assert!(!m.bounced());
        let _ = m.unmap();
    }

    // A short transfer: what the device wrote, then what was there.
    let mut buf = mem.buf_at(MIB, 4);
    buf.bytes_mut().copy_from_slice(&[1, 2, 3, 4]);
    let m = tag_nc.map::<dir::FromDevice, _>(buf).unwrap();
    // SAFETY: the bounce page, which nothing else uses during the transfer.
    unsafe { mem.virt(m.segments()[0].bus).as_ptr().write(9) };
    assert_eq!(m.unmap().bytes(), [9, 2, 3, 4]);
}

#[test]
fn pools_recycle() {
    let mem = Fake::new(4 * MIB);
    let tag = DmaTag::new(mem, bits(22), 4 * MIB);
    let pool = DmaPool::new(&tag, 512, 10).unwrap();
    assert_eq!(mem.pages_used(), 2, "8 per page");
    let mut held: Vec<_> = (0..10).map(|_| pool.take().unwrap()).collect();
    assert!(pool.take().is_none());
    for b in &held {
        assert_eq!(
            b.bus_addr() / PAGE_SIZE,
            (b.bus_addr() + 511) / PAGE_SIZE,
            "no page crossing"
        );
    }
    held[0].bytes_mut()[0] = 1;
    assert_eq!(held[0].bytes()[0], 1);
    held.pop();
    assert!(pool.take().is_some());
    drop(held);
    drop(pool);
    assert_eq!(mem.pages_used(), 0);
}

/// Shared memory for a device that does not snoop: each read drops the
/// element's cached lines first, each write is cleaned after; a coherent
/// device's accesses touch no cache.
#[test]
fn non_coherent_shared_memory_keeps_the_caches_right() {
    let mem = Fake::new(4 * MIB);
    let tag = DmaTag::new(
        mem,
        DmaConstraints {
            coherency: Coherency::NonCoherent,
            ..DmaConstraints::UNLIMITED
        },
        4 * MIB,
    );
    let ring = tag.coherent::<u32>(16).unwrap();
    let at = ring.bus_addr() as usize;
    mem.log.lock().unwrap().clear();
    ring.write(3, 7);
    assert_eq!(ring.read(3), 7);
    ring.write_at::<u64>(8, 1);
    let _ = ring.read_at::<u64>(8);
    assert_eq!(
        *mem.log.lock().unwrap(),
        [
            ("clean", at + 12, 4),
            ("invalidate", at + 12, 4),
            ("clean", at + 8, 8),
            ("invalidate", at + 8, 8),
        ]
    );
    let bytes = tag.coherent::<u8>(64).unwrap();
    let at = bytes.bus_addr() as usize;
    mem.log.lock().unwrap().clear();
    bytes.copy_from_slice(4, &[1, 2, 3]);
    let mut out = [0u8; 3];
    bytes.copy_to_slice(4, &mut out);
    assert_eq!(out, [1, 2, 3]);
    assert_eq!(
        *mem.log.lock().unwrap(),
        [("clean", at + 4, 3), ("invalidate", at + 4, 3)]
    );
    // Uncached, which the tag has to ask for, it needs none of that.
    mem.uncaches.store(true, Ordering::Relaxed);
    mem.log.lock().unwrap().clear();
    drop(tag.coherent::<u32>(16).unwrap());
    assert!(mem.log.lock().unwrap().iter().all(|l| l.0 != "uncache"));
    mem.log.lock().unwrap().clear();
    let tag = tag.nocache();
    let ring = tag.coherent::<u32>(16).unwrap();
    let at = ring.bus_addr() as usize;
    ring.write(3, 7);
    assert_eq!(ring.read(3), 7);
    assert_eq!(mem.log.lock().unwrap()[..], [("uncache", at, 4096)]);
    // Copies are whole wherever they begin and end.
    let bytes = tag.coherent::<u8>(64).unwrap();
    let from: Vec<u8> = (1..=64).collect();
    for off in 0..17 {
        for len in 0..=40 {
            bytes.copy_from_slice(0, &[0; 64]);
            bytes.copy_from_slice(off, &from[..len]);
            let mut all = [0xff; 64];
            bytes.copy_to_slice(0, &mut all);
            let mut want = [0; 64];
            want[off..off + len].copy_from_slice(&from[..len]);
            assert_eq!(all, want, "{len} at {off}");
            let mut part = vec![0; len];
            bytes.copy_to_slice(off, &mut part);
            assert_eq!(part, from[..len]);
        }
    }
    let plain = DmaTag::new(mem, DmaConstraints::UNLIMITED, 4 * MIB);
    let c = plain.coherent::<u32>(4).unwrap();
    mem.log.lock().unwrap().clear();
    c.write(0, 1);
    let _ = c.read(0);
    assert!(mem.log.lock().unwrap().is_empty());
}

#[test]
fn a_fixed_window_translates_and_bounds() {
    let w = FixedWindow {
        cpu: 2 * MIB,
        bus: 0,
        len: 4 * MIB,
    };
    assert_eq!(w.translate(2 * MIB, 4096), Some(0));
    assert_eq!(w.translate(3 * MIB, MIB), Some(MIB));
    assert_eq!(w.translate(6 * MIB - 4096, 4096), Some(4 * MIB - 4096));
    // Below the window, past its end, straddling either edge.
    assert_eq!(w.translate(MIB, 4096), None);
    assert_eq!(w.translate(6 * MIB, 4096), None);
    assert_eq!(w.translate(2 * MIB - 4096, 8192), None);
    assert_eq!(w.translate(6 * MIB - 4096, 8192), None);
    assert_eq!((w.floor(), w.reach()), (2 * MIB, 6 * MIB));
    // Mapping: one run, aligned as asked, below the device's limit.
    let c = DmaConstraints {
        addr_bits: 32,
        align: 128,
        ..DmaConstraints::UNLIMITED
    };
    let m = w.map(&[(3 * MIB, 4096), (3 * MIB + 4096, 100)], true, &c);
    assert_eq!(m.map(|m| (m.addr, m.len)), Ok((MIB, 4196)));
    assert_eq!(
        w.map(&[(3 * MIB, 4096), (4 * MIB, 4096)], true, &c),
        Err(DmaError::TooManySegments)
    );
    assert_eq!(w.map(&[(MIB, 4096)], true, &c), Err(DmaError::BadBuffer));
    assert_eq!(
        w.map(&[(3 * MIB + 64, 64)], true, &c),
        Err(DmaError::Unsatisfiable),
        "not 128-byte aligned at the bus"
    );
    assert_eq!(w.doorbell(0), Err(DmaError::Unsatisfiable));
    // A window past the top of the address space cannot be built, and
    // one at its top translates without wrapping.
    assert_eq!(FixedWindow::new(0, u64::MAX - 10, 4096), None);
    assert_eq!(FixedWindow::new(u64::MAX - 10, 0, 4096), None);
    let top = FixedWindow::new(0, u64::MAX - 4096, 4096).unwrap();
    assert_eq!(top.translate(4095, 1), Some(u64::MAX - 1));
    assert_eq!(top.translate(4096, 1), None);
}

#[test]
fn memory_for_a_window_comes_from_inside_it() {
    // The fake hands out its lowest free pages first, which lie below
    // the window.
    let mem = Fake::new(8 * MIB);
    let w = FixedWindow {
        cpu: 2 * MIB,
        bus: 0x100,
        len: 4 * MIB,
    };
    let tag = DmaTag::translated(mem, bits(32), Arc::new(w));
    let ring: DmaCoherent<u32> = tag.coherent(1024).unwrap();
    let pa = ring.phys_addr();
    assert!(
        (2 * MIB..6 * MIB).contains(&pa),
        "{pa:#x} inside the window"
    );
    assert_eq!(ring.bus_addr(), pa - 2 * MIB + 0x100);
    // Too big for the window: refused, nothing leaked.
    let before = mem.pages_used();
    assert!(tag.coherent::<u8>(8 * MIB as usize).is_err());
    assert_eq!(mem.pages_used(), before);
}

#[test]
fn a_memory_without_a_floor_refuses_one() {
    struct NoFloor(core::sync::atomic::AtomicBool);
    // SAFETY: never hands out memory (`alloc` refuses every request).
    unsafe impl DmaMemory for NoFloor {
        fn alloc(&self, _: u64, _: u64, _: u64) -> Option<u64> {
            self.0.store(true, core::sync::atomic::Ordering::Relaxed);
            None
        }
        unsafe fn free(&self, _: u64, _: u64) {}
        fn virt(&self, _: u64) -> NonNull<u8> {
            NonNull::dangling()
        }
        fn phys(&self, _: *const u8) -> Option<u64> {
            None
        }
        fn clean(&self, _: *const u8, _: usize) {}
        fn invalidate(&self, _: *const u8, _: usize) {}
    }
    let m = NoFloor(core::sync::atomic::AtomicBool::new(false));
    assert_eq!(m.alloc_within(4096, 4096, 4096, u64::MAX), None);
    assert!(
        !m.0.load(core::sync::atomic::Ordering::Relaxed),
        "a floor is refused"
    );
    assert_eq!(m.alloc_within(4096, 4096, 0, u64::MAX), None);
    assert!(
        m.0.load(core::sync::atomic::Ordering::Relaxed),
        "no floor is `alloc`"
    );
}

/// Memory given back while a binding attaches or stops waits to hear that
/// the device has stopped, and is freed only then.
#[test]
fn memory_waits_for_the_device_to_stop() {
    let mem = Fake::new(8 * MIB);
    let owner = Arc::new(DmaOwner::new());
    assert!(!owner.used());
    let tag = DmaTag::new(mem, bits(22), 8 * MIB).owned_by(Arc::clone(&owner));
    assert!(owner.used());
    let before = mem.pages_used();
    let ring = || tag.coherent::<Entry>(1024).unwrap();
    // Attaching: a ring and a pool dropped on the way out are held.
    drop(ring());
    drop(DmaPool::new(&tag, 2048, 4).unwrap());
    assert_eq!(mem.pages_used(), before + 4);
    // SAFETY: a test\'s owner, with no device.
    unsafe { owner.stopped() };
    assert_eq!(mem.pages_used(), before);
    // Running: at once.
    drop(ring());
    assert_eq!(mem.pages_used(), before);
    // Stopping: held again, a bounced buffer's pages with the rest, also of
    // a tag derived from the binding's.
    owner.stopping();
    drop(ring());
    let small = tag.derive(&bits(21), 8 * MIB);
    let far = mem.buf_at(5 * MIB, 4096);
    let far = small.map::<dir::FromDevice, _>(far).unwrap();
    assert!(far.bounced());
    let _ = far.unmap();
    assert_eq!(mem.pages_used(), before + 3);
    // SAFETY: a test\'s owner, with no device.
    unsafe { owner.stopped() };
    assert_eq!(mem.pages_used(), before);
}

/// What a device that did not stop was given is never used again, whenever
/// it is given back.
#[test]
fn memory_of_a_device_that_did_not_stop_is_kept() {
    let mem = Fake::new(8 * MIB);
    let owner = Arc::new(DmaOwner::new());
    let tag = DmaTag::new(mem, bits(22), 8 * MIB).owned_by(Arc::clone(&owner));
    // SAFETY: a test\'s owner, with no device.
    unsafe { owner.stopped() };
    let before = mem.pages_used();
    let (early, late) = (
        tag.coherent::<Entry>(1024).unwrap(),
        tag.coherent::<Entry>(1024).unwrap(),
    );
    owner.stopping();
    drop(early);
    let count = quarantined_bytes();
    assert_eq!(owner.not_stopped(), 2 * PAGE_SIZE);
    drop(late);
    // No later word takes it back.
    owner.stopping();
    // SAFETY: a test\'s owner, with no device.
    unsafe { owner.stopped() };
    assert_eq!(mem.pages_used(), before + 4);
    assert!(quarantined_bytes() >= count + 4 * PAGE_SIZE);
}

/// A domain whose unmapping says `Reach`.
struct Says(Reach);

impl IoDomain for Says {
    fn reach(&self) -> u64 {
        8 * MIB
    }
    fn map(
        &self,
        ranges: &[(u64, u64)],
        _: bool,
        _: &DmaConstraints,
    ) -> Result<IoMapping, DmaError> {
        let (addr, len) = ranges[0];
        Ok(IoMapping {
            start: addr,
            end: addr + len,
            addr,
            len,
        })
    }
    fn unmap(&self, _: &IoMapping) -> Reach {
        self.0
    }
    fn doorbell(&self, _: u64) -> Result<u64, DmaError> {
        Err(DmaError::Unsatisfiable)
    }
}

/// An IOMMU's word is enough either way; a window that isolates nothing
/// leaves it to the binding.
#[test]
fn a_domain_decides_where_it_isolates() {
    for (reach, while_attaching, once_stopped) in [
        (Reach::Gone, 0, 0),
        (Reach::Unconfirmed, 2, 2),
        (Reach::Remains, 2, 0),
    ] {
        let mem = Fake::new(8 * MIB);
        let owner = Arc::new(DmaOwner::new());
        let tag = DmaTag::new(mem, bits(22), 8 * MIB)
            .owned_by(Arc::clone(&owner))
            .through(Arc::new(Says(reach)));
        let before = mem.pages_used();
        drop(tag.coherent::<Entry>(1024).unwrap());
        assert_eq!(mem.pages_used(), before + while_attaching, "{reach:?}");
        // SAFETY: a test\'s owner, with no device.
        unsafe { owner.stopped() };
        assert_eq!(mem.pages_used(), before + once_stopped, "{reach:?}");
    }
}

/// A graphics buffer's pages are let go when the device cannot reach them,
/// and not when the IOMMU does not say so.
#[test]
fn lent_pages_are_kept_if_the_domain_does_not_confirm() {
    for (reach, holders) in [
        (Reach::Gone, 1),
        (Reach::Remains, 1),
        (Reach::Unconfirmed, 2),
    ] {
        let domain: Arc<dyn IoDomain> = Arc::new(Says(reach));
        let pages = Arc::new(());
        let lent = Lent::new(
            &domain,
            &[(MIB, PAGE_SIZE)],
            false,
            &DmaConstraints::UNLIMITED,
            Arc::clone(&pages) as _,
        )
        .unwrap();
        assert_eq!(lent.addr(), MIB);
        assert_eq!(Arc::strong_count(&pages), 2);
        drop(lent);
        assert_eq!(Arc::strong_count(&pages), holders, "{reach:?}");
    }
}

#[test]
fn few_mapped_bytes_across_a_page_boundary_are_two_ranges() {
    // Addresses only: "mapped" memory whose pages lie elsewhere, in no order.
    const MAPPED: usize = 0x7000_0000_0000;
    fn alias(p: *const u8) -> Option<*mut u8> {
        let at = p.addr().checked_sub(MAPPED).filter(|&at| at < 8 * 4096)?;
        let page = [5, 2, 7, 0, 3, 1, 6, 4][at / 4096];
        Some(core::ptr::without_provenance_mut(
            0x10_0000 + page * 4096 + at % 4096,
        ))
    }
    super::set_mapped_alias(alias);
    let at = |off: usize| core::ptr::without_provenance::<u8>(MAPPED + off);
    let ranges = |p, len| -> std::vec::Vec<(usize, usize)> {
        (0..super::heap_ranges(p, len))
            .map(|i| super::heap_range(p, len, i))
            .map(|(p, n)| (p.addr(), n))
            .collect()
    };
    // The third 1536-byte object of a slab begins 512 bytes before a page's end.
    assert_eq!(
        ranges(at(3584), 1536),
        [
            (0x10_0000 + 5 * 4096 + 3584, 512),
            (0x10_0000 + 2 * 4096, 1024)
        ]
    );
    // Within a page, and to its very end: one, translated by its own address.
    assert_eq!(ranges(at(4096), 4096), [(MAPPED + 4096, 4096)]);
    assert_eq!(ranges(at(100), 200), [(MAPPED + 100, 200)]);
    // Memory in the direct map is in a row wherever it begins.
    let plain = core::ptr::without_provenance::<u8>(0x2_0E00);
    assert_eq!(ranges(plain, 1536), [(0x2_0E00, 1536)]);
}

/// Memory with no block until it was reclaimed from `needs` times.
struct Short {
    needs: AtomicUsize,
    asked: AtomicUsize,
    /// Blocks there are, and none to spare for keeping.
    low: bool,
}

// SAFETY: blocks come from `std`'s allocator, zeroed and page-aligned, at their own addresses, for
// tags that reach any (`below` is not looked at) and ask for no more than a page's alignment.
unsafe impl DmaMemory for Short {
    fn alloc(&self, bytes: u64, align: u64, _below: u64) -> Option<u64> {
        if self.needs.load(Ordering::Relaxed) > 0 {
            return None;
        }
        let l = std::alloc::Layout::from_size_align(bytes as usize, align as usize).unwrap();
        // SAFETY: a size over zero.
        Some(unsafe { std::alloc::alloc_zeroed(l) } as u64)
    }
    fn to_spare(&self, _bytes: u64, _align: u64) -> bool {
        !self.low
    }
    fn reclaim(&self, _bytes: u64, _align: u64, tries: u32) -> bool {
        assert_eq!(self.asked.fetch_add(1, Ordering::Relaxed), tries as usize);
        self.needs
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok()
    }
    unsafe fn free(&self, pa: u64, bytes: u64) {
        let l = std::alloc::Layout::from_size_align(bytes as usize, 4096).unwrap();
        // SAFETY: from `alloc`, page-aligned as every test here asks.
        unsafe { std::alloc::dealloc(pa as *mut u8, l) };
    }
    fn virt(&self, pa: u64) -> NonNull<u8> {
        NonNull::new(pa as *mut u8).unwrap()
    }
    fn phys(&self, va: *const u8) -> Option<u64> {
        Some(va as u64)
    }
    fn clean(&self, _: *const u8, _: usize) {}
    fn invalidate(&self, _: *const u8, _: usize) {}
}

#[test]
fn memory_to_keep_is_reclaimed_for_and_a_bounce_is_not() {
    let short = |needs: usize| -> &'static Short {
        Box::leak(Box::new(Short {
            needs: needs.into(),
            asked: 0.into(),
            low: false,
        }))
    };
    for (needs, asked, found) in [(0, 0, true), (1, 1, true), (3, 3, true), (4, 3, false)] {
        let m = short(needs);
        let tag = DmaTag::new(m, DmaConstraints::UNLIMITED, u64::MAX);
        assert_eq!(tag.coherent::<u32>(4096).is_ok(), found, "{needs}");
        assert_eq!(m.asked.load(Ordering::Relaxed), asked);
    }
    // Out of the device's reach, so bounced: with no page for that, no.
    let m = short(1);
    let tag = DmaTag::new(m, bits(22), u64::MAX);
    assert!(tag.map::<dir::ToDevice, _>(vec![0u8; 100]).is_err());
    assert_eq!(m.asked.load(Ordering::Relaxed), 0);
}

#[test]
fn memory_kept_back_is_refused_to_keep_and_not_to_a_transfer() {
    let m: &'static Short = Box::leak(Box::new(Short {
        needs: 0.into(),
        asked: 0.into(),
        low: true,
    }));
    let any = DmaTag::new(m, DmaConstraints::UNLIMITED, u64::MAX);
    assert_eq!(any.coherent::<u32>(16).err(), Some(DmaError::NoMemory));
    // What a device that does not snoop writes to a small buffer goes by way of a page for the
    // transfer alone.
    let apart = DmaConstraints {
        coherency: Coherency::NonCoherent,
        ..DmaConstraints::UNLIMITED
    };
    let tag = DmaTag::new(m, apart, u64::MAX);
    let map = tag.map::<dir::FromDevice, _>(vec![0u8; 100]).unwrap();
    assert!(map.bounced());
    drop(map.unmap());
}
