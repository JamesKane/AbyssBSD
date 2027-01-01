// SPDX-License-Identifier: BSD-2-Clause
//! Translation from end to end: `vm::dma`'s tags over `sys/iommu`'s domains over this driver,
//! over a unit in the state the SC8280XP's firmware leaves it in
//! (docs/hardware/radxa-dragon-q8b/dumps/freebsd/smmuv2-state.txt), with its hypervisor: a write
//! not known to be harmless ends the test, as it would the machine. The unit walks the very
//! tables the domains write, and keeps what it found until it is told to forget it.

extern crate std;

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;
use core::ptr::NonNull;
use std::sync::Mutex;

use bus::iommu::{Context, ContextRequest, Iommu, IommuError, Want};
use vm::dma::{Backend, Coherency, DmaConstraints, DmaMemory, DmaTag};

use crate::context::Write;
use crate::hw::{Features, Registers};
use crate::{Provider, Shared};

const PAGE: u64 = 4096;
/// Where RAM starts on the board, and the arena in it.
const BASE: u64 = 0x8_0000_0000;
const PAGES: usize = 256;
const SIZE: usize = PAGES * 4096;

/// Memory both sides reach, handed out page by page.
struct Arena {
    base: usize,
    used: Mutex<Vec<bool>>,
}

impl Arena {
    fn new() -> &'static Self {
        let mem = vec![0u8; SIZE + 4096].leak();
        Box::leak(Box::new(Self {
            base: (mem.as_mut_ptr() as usize).next_multiple_of(4096),
            used: Mutex::new(vec![false; PAGES]),
        }))
    }

    fn entry(&self, pa: u64) -> u64 {
        let at = usize::try_from(pa - BASE).unwrap();
        assert!(at + 8 <= SIZE && at.is_multiple_of(8), "{pa:#x}");
        // SAFETY: eight aligned bytes inside the leaked arena; the tests that share it do so on
        // one thread.
        unsafe { ((self.base + at) as *const u64).read_volatile() }
    }
}

// SAFETY: allocations are disjoint pages of the leaked arena, below `below`, mapped at `virt`.
unsafe impl DmaMemory for Arena {
    fn alloc(&self, bytes: u64, align: u64, below: u64) -> Option<u64> {
        assert!(align <= PAGE);
        let n = usize::try_from(bytes.div_ceil(PAGE)).ok()?;
        let mut used = self.used.lock().unwrap();
        let first = (0..=PAGES - n).find(|&p| used[p..p + n].iter().all(|u| !u))?;
        let pa = BASE + first as u64 * PAGE;
        if pa + bytes > below {
            return None;
        }
        used[first..first + n].fill(true);
        Some(pa)
    }

    unsafe fn free(&self, pa: u64, bytes: u64) {
        let first = usize::try_from((pa - BASE) / PAGE).unwrap();
        let n = usize::try_from(bytes.div_ceil(PAGE)).unwrap();
        let mut used = self.used.lock().unwrap();
        assert!(used[first..first + n].iter().all(|&u| u), "freed twice");
        used[first..first + n].fill(false);
    }

    fn virt(&self, pa: u64) -> NonNull<u8> {
        let at = usize::try_from(pa - BASE).unwrap();
        assert!(at < SIZE);
        NonNull::new((self.base + at) as *mut u8).unwrap()
    }

    fn phys(&self, va: *const u8) -> Option<u64> {
        let at = (va as usize).checked_sub(self.base)?;
        (at < SIZE).then_some(BASE + at as u64)
    }

    fn clean(&self, _: *const u8, _: usize) {}
    fn invalidate(&self, _: *const u8, _: usize) {}
}

/// The registers' pages.
const BANKS: usize = 0x8_0000;
const FIRMWARE: [(u32, u32); 9] = [
    (0x0e0, 0),
    (0x4a0, 1),
    (0x4e0, 2),
    (0x0c0, 3),
    (0x0402_1000, 4),
    (0x0011_0584, 5),
    (0x820, 6),
    (0x860, 6),
    (0x800, 6),
];

struct State {
    regs: BTreeMap<usize, u32>,
    /// The translations it holds: address space, input page, output page and attributes.
    held: BTreeMap<(u32, u64), u64>,
    writes: Vec<usize>,
}

/// The unit, and what polices it.
struct Board {
    state: Mutex<State>,
    arena: &'static Arena,
    /// An invalidation never ends.
    stuck: Mutex<bool>,
    /// The hypervisor drops writes to this register.
    dropped: Option<usize>,
}

std::thread_local! {
    static CLOCK: Cell<u64> = const { Cell::new(0) };
}

impl Board {
    fn new(arena: &'static Arena) -> Self {
        let mut regs = BTreeMap::from([
            (0x00, 0x0020_0406),
            (0x10, 0x1c),
            (0x20, 0x4c01_7ea2),
            (0x24, 0x6000_006e),
            (0x28, 0x5111),
            (0x3c, 0x24),
        ]);
        for (i, (smr, bank)) in FIRMWARE.into_iter().enumerate() {
            regs.insert(0x800 + 4 * i, 1 << 31 | smr);
            regs.insert(0xc00 + 4 * i, bank);
        }
        for b in 0..7 {
            regs.insert(0x1000 + 4 * b, 0x1f000);
            regs.insert(0x1800 + 4 * b, 1);
            regs.insert(BANKS + 0x1000 * b, 0xe0);
            regs.insert(BANKS + 0x1000 * b + 0x58, 0x400);
        }
        for i in FIRMWARE.len()..128 {
            regs.insert(0xc00 + 4 * i, 0x2_0000);
        }
        Self {
            state: Mutex::new(State {
                regs,
                held: BTreeMap::new(),
                writes: Vec::new(),
            }),
            arena,
            stuck: Mutex::new(false),
            dropped: None,
        }
    }

    /// What the unit does with an access in stream `id`: the physical address and the
    /// attributes, or a fault.
    fn access(&self, id: u32, at: u64) -> Option<(u64, u64)> {
        let mut s = self.state.lock().unwrap();
        let reg = |s: &State, at: usize| s.regs.get(&at).copied().unwrap_or(0);
        let matched: Vec<usize> = (0..128)
            .filter(|i| {
                let smr = reg(&s, 0x800 + 4 * i);
                smr & 1 << 31 != 0 && (smr ^ id) & 0x7fff & !(smr >> 16 & 0x7fff) == 0
            })
            .collect();
        let &[i] = matched.as_slice() else {
            assert!(matched.is_empty(), "two matches for {id:#x}");
            return None;
        };
        let b = usize::try_from(reg(&s, 0xc00 + 4 * i)).unwrap();
        let page = BANKS + 0x1000 * b;
        assert_eq!(reg(&s, page) & 7, 7, "translation on, by the types");
        assert_eq!(reg(&s, 0x1000 + 4 * b) >> 16, 1);
        assert_eq!(reg(&s, 0x1800 + 4 * b), 1);
        let tcr = reg(&s, page + 0x30);
        assert_eq!(tcr >> 14 & 3, 0, "4 KiB pages");
        let size = tcr & 0x3f;
        let ttbr = u64::from(reg(&s, page + 0x24)) << 32 | u64::from(reg(&s, page + 0x20));
        let space = u32::try_from(ttbr >> 48).unwrap();
        if at >> (64 - size) != 0 {
            return None;
        }
        if let Some(e) = s.held.get(&(space, at / PAGE)) {
            return Some((e & 0xf_ffff_f000 | (at % PAGE), *e));
        }
        // Arm ARM table D8-14: the level the walk starts from.
        let first = match size {
            16..=24 => 0,
            25..=33 => 1,
            _ => panic!("T0SZ {size}"),
        };
        let mut table = ttbr & 0xffff_ffff_f000;
        for level in first..=3 {
            let shift = 39 - 9 * level;
            let index = at >> shift & 0x1ff;
            let e = self.arena.entry(table + 8 * index);
            if e & 3 != 3 {
                return None;
            }
            table = e & 0xf_ffff_f000;
            if level == 3 {
                s.held.insert((space, at / PAGE), e);
                return Some((table | (at % PAGE), e));
            }
        }
        unreachable!()
    }
}

impl Registers for Board {
    fn read(&self, at: usize) -> u32 {
        let s = self.state.lock().unwrap();
        if at >= BANKS && at % 0x1000 == 0x7f4 {
            return u32::from(*self.stuck.lock().unwrap());
        }
        s.regs.get(&at).copied().unwrap_or(0)
    }

    fn span(&self) -> usize {
        0x10_0000
    }

    fn write(&self, w: Write) {
        let at = w.at();
        let mut s = self.state.lock().unwrap();
        s.writes.push(at);
        let old = |at: usize| s.regs.get(&at).copied().unwrap_or(0);
        let v = w.value();
        if self.dropped == Some(at) {
            return;
        }
        match at {
            // Matches: an unused one, for a pair the hypervisor knows, whose bank is ready.
            0x800..0xa00 => {
                assert_eq!(old(at) >> 31, 0, "a match in use");
                assert!(
                    [0x8000_0c01, 0x8400_2a00, 0x8400_2a07].contains(&v),
                    "{v:#x} is not a pair of the devicetree's"
                );
                let bank = usize::try_from(old(at + 0x400)).unwrap();
                assert!(bank >= 7 && old(BANKS + 0x1000 * bank) & 1 == 1);
            }
            0xc00..0xe00 => {
                assert_eq!(old(at - 0x400) >> 31, 0, "a match in use");
                assert_eq!(old(at), 0x2_0000);
                assert!((7..110).contains(&v), "{v:#x}");
            }
            0x1000..0x1200 => {
                assert!(at >= 0x101c, "firmware's bank");
                assert_eq!(v, 0x1_f300, "resets the machine");
            }
            0x1800..0x1a00 => assert!(at >= 0x181c && v == 1),
            _ => {
                assert!(at >= BANKS + 0x7000, "{at:#x}: global, or firmware's");
                let page = at & !0xfff;
                match at % 0x1000 {
                    // Not changed under the unit's feet.
                    0x10 | 0x20 | 0x24 | 0x30 | 0x38 | 0x3c => assert_eq!(old(page) & 1, 0),
                    0x0 | 0x7f0 => {}
                    0x58 => {
                        let left = old(at) & !v;
                        s.regs.insert(at, left);
                        return;
                    }
                    0x610 => {
                        s.held.retain(|&(space, _), _| space != v);
                        return;
                    }
                    r => panic!("bank register {r:#x}"),
                }
            }
        }
        s.regs.insert(at, v);
    }

    fn barrier(&self) {}

    fn now_ns(&self) -> u64 {
        CLOCK.set(CLOCK.get() + 100_000);
        CLOCK.get()
    }
}

const AUDIO: u32 = 0xc01;

fn request(want: Want) -> ContextRequest<'static> {
    ContextRequest {
        want,
        name: "test",
        rid: 0,
        segment: 0,
        coherent: false,
        reserved: &[],
    }
}

fn provider(board: Board) -> Provider<Board> {
    let arena = board.arena;
    let f = Features::read(&board).unwrap();
    Provider(Shared::new(board, f, 0, Some(arena)))
}

fn tag(p: &Provider<Board>) -> DmaTag {
    let c = p.group_context(&[AUDIO], &request(Want::Translate), &[]);
    let Ok(Context::Translated(d)) = c else {
        panic!("{c:?}");
    };
    let c = DmaConstraints {
        addr_bits: 32,
        coherency: Coherency::NonCoherent,
        ..DmaConstraints::UNLIMITED
    };
    DmaTag::translated(p.0.tables.unwrap(), c, d)
}

#[test]
fn a_stream_is_translated_and_nothing_else_changes() {
    let p = provider(Board::new(Arena::new()));
    let b = &p.0.regs;
    let before = b.state.lock().unwrap().regs.clone();
    assert_eq!(b.access(AUDIO, 0), None, "it faults as firmware left it");

    let tag = tag(&p);
    assert_eq!(tag.backend(), Backend::Iommu);
    let buffer = tag.coherent::<u8>(3 * 4096).unwrap();
    let at = buffer.bus_addr();
    assert!(at != 0 && at + 3 * PAGE <= 1 << 32, "{at:#x}");
    for i in 0..3 {
        let (pa, attrs) = b.access(AUDIO, at + i * PAGE + 5).unwrap();
        assert_eq!(pa, buffer.phys_addr() + i * PAGE + 5);
        // Type 2, uncached, which is what MAIR's byte 2 says.
        assert_eq!(attrs >> 2 & 7, 2);
    }
    assert_eq!(b.read(BANKS + 0x7038) >> 16 & 0xff, 0x44);
    assert_eq!(b.access(AUDIO, at + 3 * PAGE), None);
    assert_eq!(b.access(AUDIO, 0), None);

    // Forgotten before the memory can be used again.
    drop(buffer);
    assert_eq!(b.access(AUDIO, at), None);

    // What firmware set up is as it was.
    let after = b.state.lock().unwrap().regs.clone();
    for (r, v) in before {
        if r != 0xc24 {
            assert_eq!(after.get(&r), Some(&v), "{r:#x}");
        }
    }
    // The same domain the next time, and nothing written.
    let n = b.state.lock().unwrap().writes.len();
    drop(self::tag(&p));
    assert_eq!(b.state.lock().unwrap().writes.len(), n);
    let shown = crate::hw::state(b, &p.0.features);
    assert!(shown.contains("match 9: stream 0xc01 mask 0x0 S2CR 00000007 Bank(7)"));
    assert!(!shown.contains("a fault"), "{shown}");
}

#[test]
fn a_domains_tables_are_given_back() {
    let arena = Arena::new();
    let used = || arena.used.lock().unwrap().iter().filter(|&&u| u).count();
    let p = provider(Board::new(arena));
    let tag = tag(&p);
    // Two tables at least, the levels below them and the memory itself.
    let buffer = tag.coherent::<u8>(4096).unwrap();
    assert_eq!(used(), 5);
    drop((buffer, tag, p));
    assert_eq!(used(), 0);
}

/// The table the walk starts from is the domain's to give: 36 bits start a level lower than 48.
#[test]
fn the_registers_say_what_the_specification_does() {
    let p = provider(Board::new(Arena::new()));
    drop(tag(&p));
    let r = |at: usize| p.0.regs.read(BANKS + 0x7000 + at);
    // 36-bit input, walks write-back and inner shareable, no second table.
    assert_eq!(r(0x30), 0x0080_351c);
    // 36-bit output.
    assert_eq!(r(0x10), 0x0003_8001);
    assert_eq!(r(0x24) >> 16, 7);
    assert_eq!(r(0), 0x1007);
    // The match is made last.
    let s = p.0.regs.state.lock().unwrap();
    assert_eq!(s.writes[s.writes.len() - 2..], [0xc24, 0x824]);
}

#[test]
fn what_cannot_be_translated_is_refused_without_a_write() {
    let p = provider(Board::new(Arena::new()));
    let ask = |streams: &[u32], want| p.group_context(streams, &request(want), &[]);
    // Physical addresses are had by leaving the unit alone.
    let r = ask(&[AUDIO], Want::PassThrough);
    assert!(matches!(r, Ok(Context::PassThrough)), "{r:?}");
    for (streams, want) in [
        (&[][..], Want::Translate),
        (&[], Want::PassThrough),
        // Two of one device that meet under the first one's mask.
        (&[0x0400_2a00, 0x2e00], Want::Translate),
        // A mask wider than the unit's streams.
        (&[0x8000_0c01], Want::Translate),
        // Firmware's: the SD card's, and one of the display's by its mask.
        (&[0x4e0], Want::Translate),
        (&[0x1402], Want::Translate),
        (&[0x8000], Want::Translate),
    ] {
        let r = ask(streams, want);
        assert!(
            matches!(r, Err(IommuError::NoStream)),
            "{streams:x?}: {r:?}"
        );
    }
    assert!(p.0.regs.state.lock().unwrap().writes.is_empty());

    // `hw.iommu.dma=0`.
    let board = Board::new(Arena::new());
    let f = Features::read(&board).unwrap();
    let off = Provider(Shared::new(board, f, 0, None));
    let r = off.group_context(&[AUDIO], &request(Want::Translate), &[]);
    assert!(matches!(r, Err(IommuError::NoStream)));
    assert!(off.0.regs.state.lock().unwrap().writes.is_empty());
}

/// A write the hypervisor swallows leaves the stream faulting, never half set up.
#[test]
fn a_register_that_does_not_keep_its_value_ends_it() {
    let bank = BANKS + 0x7000;
    for at in [0x101c, 0x181c, bank + 0x30, bank, 0xc24, 0x824] {
        let mut board = Board::new(Arena::new());
        board.dropped = Some(at);
        let p = provider(board);
        let r = p.group_context(&[AUDIO], &request(Want::Translate), &[]);
        assert!(matches!(r, Err(IommuError::Hardware)), "{at:#x}: {r:?}");
        assert_eq!(p.0.regs.access(AUDIO, PAGE), None, "{at:#x}");
    }
}

/// Memory whose translation may still be held is not used again.
#[test]
fn an_invalidation_that_does_not_end_keeps_the_memory() {
    let p = provider(Board::new(Arena::new()));
    let tag = tag(&p);
    let (kept, freed) = (
        tag.coherent::<u8>(4096).unwrap(),
        tag.coherent::<u8>(4096).unwrap(),
    );
    let pages = [kept.phys_addr(), freed.phys_addr()];
    drop(freed);
    *p.0.regs.stuck.lock().unwrap() = true;
    drop(kept);
    *p.0.regs.stuck.lock().unwrap() = false;
    let next = tag.coherent::<u8>(4096).unwrap();
    assert_eq!(next.phys_addr(), pages[1]);
    let after = tag.coherent::<u8>(4096).unwrap();
    assert_ne!(after.phys_addr(), pages[0]);
}

/// The video codec's: two streams, each matched under a mask, and one address space.
#[test]
fn a_devices_streams_share_a_bank() {
    const VIDEO: [u32; 2] = [0x0400_2a00, 0x0400_2a07];
    let p = provider(Board::new(Arena::new()));
    let b = &p.0.regs;
    let mut req = request(Want::Translate);
    req.reserved = &[(0, 0x2580_0000), (0xe000_0000, 0xf_2000_0000)];
    let c = p.group_context(&VIDEO, &req, &[]);
    let Ok(Context::Translated(d)) = c else {
        panic!("{c:?}");
    };
    let tag = DmaTag::translated(p.0.tables.unwrap(), DmaConstraints::UNLIMITED, d);
    let buffer = tag.coherent::<u8>(2 * 4096).unwrap();
    let at = buffer.bus_addr();
    // Where the codec can use it.
    assert!(
        (0x2580_0000..0xe000_0000 - 2 * PAGE).contains(&at),
        "{at:#x}"
    );
    for stream in [0x2a00, 0x2e00, 0x2a07, 0x2e07] {
        let (pa, _) = b.access(stream, at + PAGE + 9).unwrap();
        assert_eq!(pa, buffer.phys_addr() + PAGE + 9, "{stream:#x}");
    }
    assert_eq!(b.access(0x2a01, at), None);
    assert_eq!(b.access(AUDIO, at), None);
    // Both matches after the bank, each with its bank before itself.
    let s = b.state.lock().unwrap();
    let globals: Vec<usize> = s.writes.iter().copied().filter(|&w| w < 0x1000).collect();
    assert_eq!(globals, [0xc24, 0x824, 0xc28, 0x828]);
    let last_of_bank = s.writes.iter().rposition(|&w| w == BANKS + 0x7000).unwrap();
    assert!(last_of_bank < s.writes.iter().position(|&w| w == 0xc24).unwrap());
    assert_eq!(s.regs[&0x824], 0x8400_2a00);
    assert_eq!(s.regs[&0x828], 0x8400_2a07);
    assert_eq!((s.regs[&0xc24], s.regs[&0xc28]), (7, 7));
    drop(s);
    // The same streams get the same domain, with nothing written; the sound's get the next
    // bank.
    let n = b.state.lock().unwrap().writes.len();
    assert!(p.group_context(&VIDEO, &req, &[]).is_ok());
    assert_eq!(b.state.lock().unwrap().writes.len(), n);
    drop(self::tag(&p));
    assert_eq!(b.state.lock().unwrap().regs[&0xc2c], 8);
}

#[test]
fn a_unit_can_go_on_to_a_second_bank() {
    let board = Board::new(Arena::new());
    let f = Features::read(&board).unwrap();
    let first = crate::context::free_bank(&board, &f, &[]).unwrap();
    let second = crate::context::free_bank(&board, &f, &[first.index()]).unwrap();
    assert_eq!((first.index(), second.index()), (7, 8));
    // One somebody set up otherwise is left alone.
    board.state.lock().unwrap().regs.insert(0x101c, 0x1_f000);
    let third = crate::context::free_bank(&board, &f, &[]).unwrap();
    assert_eq!(third.index(), 8);
}
