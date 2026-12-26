// SPDX-License-Identifier: BSD-2-Clause
//! A slot over a simulated controller with a simulated card: the registers
//! as the standard describes them, descriptors walked in simulated memory,
//! and Qualcomm's power requests.
#![allow(clippy::cast_possible_truncation)] // the arena's sizes and addresses are small

use alloc::boxed::Box;
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Arguments;
use core::ptr::NonNull;
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::string::String;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use mmc::sim::{Answer, SdCard};
use mmc::{Direction, Host, Ios, MmcError, discover};
use sched::Sleepable;
use vm::dma::{DmaMemory, DmaTag};

use crate::acpi::{Window, without_low_voltage};
use crate::reg::{self, Regs, int, state};
use crate::slot::{Config, Detect, Os, Slot, constraints, quirk};
use crate::watch::{Step, step};

fn s() -> Sleepable {
    // SAFETY: host tests run on a thread that may block.
    unsafe { Sleepable::assume() }
}

const PAGE: u64 = 4096;
const ARENA: u64 = 1 << 20;

/// Memory: an arena at address 0 the controller can reach, and the heap
/// at its own addresses, which it cannot.
struct Memory {
    base: usize,
    used: Mutex<Vec<bool>>,
}

impl Memory {
    fn new() -> &'static Self {
        let mem = vec![0u8; (ARENA + PAGE) as usize].leak();
        Box::leak(Box::new(Self {
            base: (mem.as_mut_ptr() as usize).next_multiple_of(PAGE as usize),
            used: Mutex::new(vec![false; (ARENA / PAGE) as usize]),
        }))
    }

    fn pages(&self) -> usize {
        self.used.lock().unwrap().iter().filter(|u| **u).count()
    }

    fn bytes(&self, at: u32, len: usize) -> *mut u8 {
        assert!(u64::from(at) + len as u64 <= ARENA, "outside of memory");
        (self.base + at as usize) as *mut u8
    }

    fn read(&self, at: u32, len: usize) -> Vec<u8> {
        // SAFETY: inside the leaked arena.
        unsafe { core::slice::from_raw_parts(self.bytes(at, len), len) }.to_vec()
    }

    fn write(&self, at: u32, data: &[u8]) {
        let to = self.bytes(at, data.len());
        // SAFETY: as above; the driver does not touch it meanwhile.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len()) }
    }
}

// SAFETY: allocations are disjoint pages of the leaked arena.
unsafe impl DmaMemory for Memory {
    fn alloc(&self, bytes: u64, align: u64, below: u64) -> Option<u64> {
        self.alloc_within(bytes, align, 0, below)
    }

    fn alloc_within(&self, bytes: u64, _: u64, _: u64, _: u64) -> Option<u64> {
        let n = bytes.div_ceil(PAGE) as usize;
        let mut used = self.used.lock().unwrap();
        // Page 0 is left out: an address of 0 is a mistake.
        let at = (1..used.len() - n).find(|p| used[*p..p + n].iter().all(|u| !u))?;
        used[at..at + n].fill(true);
        Some(at as u64 * PAGE)
    }

    unsafe fn free(&self, pa: u64, bytes: u64) {
        let mut used = self.used.lock().unwrap();
        for p in pa / PAGE..(pa + bytes).div_ceil(PAGE) {
            assert!(used[p as usize], "double free");
            used[p as usize] = false;
        }
    }

    fn virt(&self, pa: u64) -> NonNull<u8> {
        let at = if pa < ARENA {
            self.base + pa as usize
        } else {
            pa as usize
        };
        NonNull::new(at as *mut u8).unwrap()
    }

    fn phys(&self, va: *const u8) -> Option<u64> {
        let va = va as usize;
        Some(match va.checked_sub(self.base) {
            Some(o) if (o as u64) < ARENA => o as u64,
            _ => va as u64,
        })
    }

    fn clean(&self, _: *const u8, _: usize) {}
    fn invalidate(&self, _: *const u8, _: usize) {}
}

/// What goes wrong with a data command.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// These status bits, after so many blocks.
    Bits(usize, u32),
    /// It never ends.
    Hang,
    /// The card is pulled after so many blocks.
    Pulled(usize),
}

/// A transfer through the port.
struct Port {
    read: bool,
    block: usize,
    left: usize,
    more: bool,
    fifo: Vec<u8>,
}

struct Chip {
    r: Vec<u8>,
    memory: &'static Memory,
    card: Option<SdCard>,
    port: Option<Port>,
    fault: Option<Fault>,
    /// Resets that never finish.
    stuck: bool,
    /// Data commands run by descriptors, and through the port.
    ran: (usize, usize),
    qualcomm: bool,
    /// The acknowledgments written.
    acks: Vec<u32>,
}

const STATUS: usize = 0x240;

impl Chip {
    fn get(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.r[at..at + 4].try_into().unwrap())
    }
    fn half(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.r[at..at + 2].try_into().unwrap())
    }
    fn set(&mut self, at: usize, v: u32) {
        self.r[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn raise(&mut self, bits: u32) {
        let on = self.get(reg::INT_ENABLE) | int::ERROR;
        let mut bits = bits;
        if bits & 0xffff_0000 != 0 {
            bits |= int::ERROR;
        }
        self.set(reg::INT_STATUS, self.get(reg::INT_STATUS) | bits & on);
    }
    fn state(&mut self, clear: u32, set: u32) {
        self.set(
            reg::PRESENT_STATE,
            self.get(reg::PRESENT_STATE) & !clear | set,
        );
    }

    fn insert(&mut self, card: SdCard) {
        self.card = Some(card);
        self.state(0, state::CARD_PRESENT | state::WRITE_PROTECT);
        self.raise(int::CARD_INSERT);
    }

    fn pull(&mut self) {
        self.card = None;
        self.state(state::CARD_PRESENT, 0);
        self.raise(int::CARD_REMOVE);
    }

    fn reset(&mut self, what: u8) {
        if self.stuck {
            self.r[reg::SOFTWARE_RESET] = what;
            return;
        }
        if what & reg::reset::ALL != 0 {
            for at in [
                reg::INT_ENABLE,
                reg::SIGNAL_ENABLE,
                reg::INT_STATUS,
                reg::ADMA_ADDRESS_LO,
            ] {
                self.set(at, 0);
            }
            self.r[reg::HOST_CONTROL..=reg::TIMEOUT_CONTROL].fill(0);
            if let Some(c) = &mut self.card {
                c.power_cycle();
            }
        }
        if what != reg::reset::CMD {
            self.port = None;
            self.state(
                state::DAT_INHIBIT | state::DATA_AVAILABLE | state::SPACE_AVAILABLE,
                0,
            );
        }
        self.state(state::CMD_INHIBIT, 0);
    }

    /// The command register was written.
    fn command(&mut self) {
        let v = self.half(reg::COMMAND);
        let (opcode, flags) = ((v >> 8).to_le_bytes()[0], v);
        assert_ne!(
            self.half(reg::CLOCK_CONTROL) & reg::clock::CARD,
            0,
            "no clock"
        );
        assert_ne!(self.r[reg::POWER_CONTROL] & reg::power::ON, 0, "no power");
        assert_eq!(
            self.get(reg::PRESENT_STATE) & state::CMD_INHIBIT,
            0,
            "inhibited"
        );
        assert_eq!(self.get(STATUS), 0, "a power request is open");
        if opcode == 12 {
            // It ends the data as well.
            self.reset(reg::reset::DATA);
        }
        let arg = self.get(reg::ARGUMENT);
        let Some(card) = &mut self.card else {
            self.raise(int::TIMEOUT);
            return;
        };
        let answer = card.command(opcode, arg);
        let kind = flags & 3;
        match answer {
            Answer::Silent if kind == 0 => self.raise(int::RESPONSE),
            Answer::Silent => self.raise(int::TIMEOUT),
            Answer::Short(r) => {
                assert!(kind == reg::flag::SHORT || kind == reg::flag::SHORT_BUSY);
                self.set(reg::RESPONSE, r);
                self.raise(int::RESPONSE);
                if kind == reg::flag::SHORT_BUSY {
                    self.raise(int::DATA_END);
                }
            }
            Answer::Long(w) => {
                assert_eq!(kind, reg::flag::LONG);
                // Without the checksum: all of it eight bits lower.
                for i in 0..4 {
                    let high = if i == 3 { 0 } else { w[2 - i] << 24 };
                    self.set(reg::RESPONSE + i * 4, w[3 - i] >> 8 | high);
                }
                self.raise(int::RESPONSE);
            }
            Answer::Send { r1, block, more } => self.data(r1, true, block, more),
            Answer::Receive { r1, more } => self.data(r1, false, 512, more),
        }
    }

    fn data(&mut self, r1: u32, read: bool, block: usize, more: bool) {
        let mode = self.half(reg::TRANSFER_MODE);
        assert_ne!(self.half(reg::COMMAND) & reg::flag::DATA, 0);
        assert_eq!(mode & reg::mode::READ != 0, read);
        assert_eq!(usize::from(self.half(reg::BLOCK_SIZE) & 0xfff), block);
        let count = usize::from(self.half(reg::BLOCK_COUNT));
        assert_eq!(mode & reg::mode::MULTI != 0, count > 1);
        assert_eq!(mode & reg::mode::ACMD12 != 0, more);
        self.set(reg::RESPONSE, r1);
        self.raise(int::RESPONSE);
        self.state(0, state::DAT_INHIBIT);
        if mode & reg::mode::DMA != 0 {
            self.ran.0 += 1;
            assert_eq!(self.r[reg::HOST_CONTROL] & 0x18, reg::ctrl::ADMA2);
            self.by_table(read, block, count, more);
        } else {
            self.ran.1 += 1;
            self.port = Some(Port {
                read,
                block,
                left: count,
                more,
                fifo: Vec::new(),
            });
            self.next_block(0);
        }
    }

    fn ended(&mut self, more: bool) {
        if more {
            let Answer::Short(r) = self.card.as_mut().unwrap().command(12, 0) else {
                panic!("not stopped");
            };
            self.set(reg::RESPONSE + 12, r);
        }
        self.state(state::DAT_INHIBIT, 0);
        self.raise(int::DATA_END);
    }

    /// Whether the fault struck before block `n`.
    fn faulty(&mut self, n: usize) -> bool {
        match self.fault {
            Some(Fault::Bits(at, bits)) if at == n => {
                self.fault = None;
                self.raise(bits);
                true
            }
            Some(Fault::Pulled(at)) if at == n => {
                self.fault = None;
                self.pull();
                true
            }
            Some(Fault::Hang) => {
                self.fault = None;
                true
            }
            _ => false,
        }
    }

    fn by_table(&mut self, read: bool, block: usize, count: usize, more: bool) {
        // The pieces of memory the table names.
        let mut pieces = Vec::new();
        let mut at = self.get(reg::ADMA_ADDRESS_LO);
        loop {
            let d = self.memory.read(at, 8);
            let word = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
            assert_eq!(word(0) & 0x3d, 0x21, "no transfer descriptor");
            assert!(word(4).is_multiple_of(4));
            pieces.push((word(4), (word(0) >> 16) as usize));
            if word(0) & 2 != 0 {
                break;
            }
            at += 8;
        }
        let total: usize = pieces.iter().map(|p| p.1).sum();
        assert_eq!(total, block * count);
        let mut data = Vec::new();
        if !read {
            for (at, len) in &pieces {
                data.extend(self.memory.read(*at, *len));
            }
        }
        for n in 0..count {
            if self.faulty(n) {
                return;
            }
            let card = self.card.as_mut().unwrap();
            if read {
                data.extend(card.read_block(more).unwrap());
            } else {
                card.write_block(&data[n * block..][..block], more);
            }
        }
        if read {
            let mut from = 0;
            for (at, len) in pieces {
                self.memory.write(at, &data[from..from + len]);
                from += len;
            }
        }
        self.ended(more);
    }

    /// Makes the port ready for block `n`.
    fn next_block(&mut self, n: usize) {
        if self.faulty(n) {
            self.state(state::DATA_AVAILABLE | state::SPACE_AVAILABLE, 0);
            return;
        }
        let Some(p) = &mut self.port else { return };
        if p.left == 0 {
            let more = p.more;
            self.port = None;
            self.state(state::DATA_AVAILABLE | state::SPACE_AVAILABLE, 0);
            self.ended(more);
        } else if p.read {
            p.left -= 1;
            p.fifo = self.card.as_mut().unwrap().read_block(p.more).unwrap();
            assert_eq!(p.fifo.len(), p.block);
            self.state(0, state::DATA_AVAILABLE);
            self.raise(int::DATA_AVAIL);
        } else {
            self.state(0, state::SPACE_AVAILABLE);
            self.raise(int::SPACE_AVAIL);
        }
    }

    fn port_read(&mut self) -> u32 {
        let count = usize::from(self.half(reg::BLOCK_COUNT));
        let p = self.port.as_mut().expect("no data to read");
        let rest = p.fifo.split_off(4);
        let word = core::mem::replace(&mut p.fifo, rest);
        if p.fifo.is_empty() {
            let n = count - p.left;
            self.next_block(n);
        }
        u32::from_le_bytes(word.try_into().unwrap())
    }

    fn port_write(&mut self, v: u32) {
        let count = usize::from(self.half(reg::BLOCK_COUNT));
        let p = self.port.as_mut().expect("no room to write");
        assert!(!p.read);
        p.fifo.extend(v.to_le_bytes());
        if p.fifo.len() == p.block {
            let data = core::mem::take(&mut p.fifo);
            let more = p.more;
            p.left -= 1;
            let n = count - p.left;
            self.card.as_mut().unwrap().write_block(&data, more);
            self.next_block(n);
        }
    }

    /// A write that may change the supplies.
    fn power_request(&mut self, bits: u32) {
        if self.qualcomm {
            assert_eq!(self.get(STATUS), 0, "the last request is open");
            self.set(STATUS, bits);
        }
    }
}

#[derive(Clone)]
struct Window0(Arc<Mutex<Chip>>);

impl Regs for Window0 {
    fn read8(&self, at: usize) -> u8 {
        self.0.lock().unwrap().r[at]
    }
    fn read16(&self, at: usize) -> u16 {
        self.0.lock().unwrap().half(at)
    }
    fn read32(&self, at: usize) -> u32 {
        let mut c = self.0.lock().unwrap();
        if at == reg::BUFFER {
            return c.port_read();
        }
        c.get(at)
    }
    fn write8(&self, at: usize, v: u8) {
        let mut c = self.0.lock().unwrap();
        match at {
            reg::SOFTWARE_RESET => {
                c.reset(v);
                c.power_request(if v & 1 != 0 { 0x1 } else { 0 });
            }
            reg::POWER_CONTROL => {
                c.r[at] = v;
                c.power_request(if v & 1 != 0 { 0x2 | 0x8 } else { 0x1 });
            }
            _ => c.r[at] = v,
        }
    }
    fn write16(&self, at: usize, v: u16) {
        let mut c = self.0.lock().unwrap();
        c.r[at..at + 2].copy_from_slice(&v.to_le_bytes());
        match at {
            reg::CLOCK_CONTROL if v & reg::clock::INTERNAL != 0 => {
                c.r[at] |= reg::clock::STABLE.to_le_bytes()[0];
            }
            reg::COMMAND => c.command(),
            _ => {}
        }
    }
    fn write32(&self, at: usize, v: u32) {
        let mut c = self.0.lock().unwrap();
        match at {
            reg::BUFFER => c.port_write(v),
            reg::INT_STATUS => {
                let mut left = c.get(at) & !v;
                if left & 0xffff_0000 == 0 {
                    left &= !int::ERROR;
                }
                c.set(at, left);
            }
            0x248 => {
                let left = c.get(STATUS) & !v;
                c.set(STATUS, left);
            }
            0x24c => c.acks.push(v),
            _ => c.set(at, v),
        }
    }
}

type TestSlot = Slot<Window<Window0>>;

struct TestOs {
    chip: Arc<Mutex<Chip>>,
    slot: OnceLock<Weak<TestSlot>>,
    lines: Mutex<Vec<String>>,
}

impl Os for TestOs {
    fn wait(&self, _: &Sleepable, cond: &mut dyn FnMut() -> bool, _: u64) -> bool {
        // The interrupt comes when its line is up; without one, no other
        // comes and the time runs out.
        loop {
            if cond() {
                return true;
            }
            let up = {
                let c = self.chip.lock().unwrap();
                c.get(reg::INT_STATUS) & c.get(reg::SIGNAL_ENABLE) != 0
            };
            if !up {
                return false;
            }
            assert!(self.slot.get().unwrap().upgrade().unwrap().intr());
        }
    }
    fn wake(&self) {}
    fn sleep_ms(&self, _: &Sleepable, _: u64) {}
    fn delay_us(&self, _: u64) {}
    fn log(&self, line: Arguments<'_>) {
        self.lines.lock().unwrap().push(line.to_string());
    }
}

struct Bench {
    chip: Arc<Mutex<Chip>>,
    os: Arc<TestOs>,
    slot: Arc<TestSlot>,
    memory: &'static Memory,
}

/// What QEMU's controller says it can do, and the SC8280XP's.
const QEMU: u32 = 0x057834b4;
const DRAGON: u32 = 0x3629_c8b2;

fn bench(caps: u32, version: u8, quirks: u32, qualcomm: bool) -> Bench {
    let memory = Memory::new();
    let mut r = vec![0; 0x260];
    r[reg::HOST_VERSION] = version;
    let mut chip = Chip {
        r,
        memory,
        card: None,
        port: None,
        fault: None,
        stuck: false,
        ran: (0, 0),
        qualcomm,
        acks: Vec::new(),
    };
    chip.set(reg::CAPABILITIES, caps);
    chip.set(reg::CAPABILITIES2, if qualcomm { 0x0000_8007 } else { 0 });
    chip.insert(SdCard::high_capacity(64));
    let chip = Arc::new(Mutex::new(chip));
    let os = Arc::new(TestOs {
        chip: Arc::clone(&chip),
        slot: OnceLock::new(),
        lines: Mutex::new(Vec::new()),
    });
    let regs = Window0(Arc::clone(&chip));
    let (regs, detect) = if qualcomm {
        let c = Arc::clone(&chip);
        let card = move |_: &Sleepable| c.lock().unwrap().card.is_some();
        (
            Window::qualcomm(regs, Arc::clone(&os) as Arc<dyn Os>),
            Detect::Outside(Box::new(card)),
        )
    } else {
        (Window::plain(regs), Detect::Controller)
    };
    let slot = Slot::new(
        regs,
        Arc::clone(&os) as Arc<dyn Os>,
        Config {
            name: "sdhci0-slot0".into(),
            quirks,
            caps: qualcomm.then(|| without_low_voltage(caps, 0x8007)),
            detect,
        },
        Some(DmaTag::new(memory, constraints(), 1 << 48)),
        Arc::new(AtomicI32::new(10)),
        &s(),
    )
    .unwrap();
    let slot = Arc::new(slot);
    os.slot.set(Arc::downgrade(&slot)).unwrap();
    Bench {
        chip,
        os,
        slot,
        memory,
    }
}

impl Bench {
    fn card(&self) -> mmc::Card {
        let said = Mutex::new(Vec::new());
        let c = discover(&*self.slot, &s(), &|a| {
            said.lock().unwrap().push(a.to_string());
        });
        c.unwrap_or_else(|| {
            panic!(
                "{:?} {:?}",
                said.lock().unwrap(),
                self.os.lines.lock().unwrap()
            )
        })
    }

    fn fault(&self, f: Fault) {
        self.chip.lock().unwrap().fault = Some(f);
    }

    fn lines(&self) -> Vec<String> {
        core::mem::take(&mut *self.os.lines.lock().unwrap())
    }

    /// Writes and reads back `blocks` blocks.
    fn round(&self, card: &mmc::Card, at: u64, blocks: usize) {
        let data: Vec<u8> = (0..blocks * 512)
            .map(|i| ((i / 3 + i * 7 + blocks) % 253).to_le_bytes()[0])
            .collect();
        let (b, r) = card.transfer(&*self.slot, &s(), Direction::Write, at, data.clone().into());
        assert_eq!((b.len(), r), (data.len(), Ok(())), "{:?}", self.lines());
        let (b, r) = card.transfer(
            &*self.slot,
            &s(),
            Direction::Read,
            at,
            vec![0; data.len()].into(),
        );
        assert_eq!(
            (b.to_vec() == data, r),
            (true, Ok(())),
            "{:?}",
            self.lines()
        );
    }
}

#[test]
fn data_goes_by_descriptors_where_the_controller_has_them() {
    let b = bench(QEMU, 1, 0, false);
    let c = b.card();
    assert_eq!(c.bus(), "50.0MHz/4bit");
    let pages = b.memory.pages();
    b.chip.lock().unwrap().ran = (0, 0);
    for (at, n) in [(0, 1), (9, 3), (1000, 256)] {
        b.round(&c, at, n);
    }
    assert_eq!(b.chip.lock().unwrap().ran, (6, 0));
    assert_eq!(b.memory.pages(), pages, "bounce pages left");
    assert_eq!(b.lines(), [""; 0]);
}

#[test]
fn data_goes_through_the_port_otherwise() {
    // Without the capability, and where it does not work.
    for (caps, quirks) in [(QEMU & !reg::caps::ADMA2, 0), (QEMU, quirk::BROKEN_DMA)] {
        let b = bench(caps, 1, quirks, false);
        let c = b.card();
        for (at, n) in [(0, 1), (9, 3), (1000, 256)] {
            b.round(&c, at, n);
        }
        assert_eq!(b.chip.lock().unwrap().ran.0, 0);
    }
    // One block is too fast for some.
    let b = bench(QEMU, 1, quirk::BROKEN_TIMINGS, false);
    let c = b.card();
    b.chip.lock().unwrap().ran = (0, 0);
    b.round(&c, 0, 1);
    b.round(&c, 0, 2);
    assert_eq!(b.chip.lock().unwrap().ran, (2, 2));
}

#[test]
fn quirky_controllers_work_too() {
    for q in [
        quirk::RESET_ON_IOS,
        quirk::RESET_AFTER_REQUEST | quirk::DMA_32BIT_SIZE,
        quirk::INCR_TIMEOUT,
        quirk::INTEL_POWER_UP,
        quirk::BROKEN_TIMEOUT,
        quirk::WAIT_FOR_RESET,
    ] {
        let b = bench(QEMU, 1, q, false);
        let c = b.card();
        b.round(&c, 7, 8);
        assert_eq!(b.lines(), [""; 0]);
    }
}

#[test]
fn qualcomms_power_requests_are_answered() {
    let b = bench(DRAGON, 2, 0, true);
    let c = b.card();
    assert_eq!(c.bus(), "50.0MHz/4bit");
    b.round(&c, 100, 64);
    let chip = b.chip.lock().unwrap();
    // The bus went on with the signals high, and both were said done.
    assert!(chip.acks.contains(&0x5), "{:?}", chip.acks);
    assert_eq!(chip.get(STATUS), 0);
    // 3.0 V, and never the 1.8 V signals.
    assert_eq!(
        chip.r[reg::POWER_CONTROL],
        reg::power::V300 | reg::power::ON
    );
    assert_eq!(chip.half(reg::HOST_CONTROL2) & 0x8, 0);
    // 200 MHz by 4.
    assert_eq!(chip.half(reg::CLOCK_CONTROL) & 0xffc0, 0x0200);
}

#[test]
fn the_clock_divider_is_the_smallest_that_is_not_too_fast() {
    // 200 MHz to 400 kHz: by 500, on version 3. 52 MHz on version 2: by
    // 256, as 128 is a little too fast.
    let b = bench(DRAGON, 2, 0, true);
    let ios = Ios {
        vdd: Some(18),
        clock: 400_000,
        four_bit: false,
    };
    b.slot.set_ios(&s(), &ios);
    let v = b.chip.lock().unwrap().half(reg::CLOCK_CONTROL);
    assert_eq!((v >> 8, v >> 6 & 3), (250, 0));
    let b = bench(QEMU, 1, 0, false);
    b.slot.set_ios(&s(), &ios);
    let v = b.chip.lock().unwrap().half(reg::CLOCK_CONTROL);
    assert_eq!((v >> 8, v >> 6 & 3), (0x80, 0));
}

#[test]
fn failed_transfers_are_reset_and_done_again() {
    for caps in [QEMU, QEMU & !reg::caps::ADMA2] {
        for bits in [int::DATA_CRC, int::DATA_TIMEOUT, int::DATA_END_BIT] {
            let b = bench(caps, 1, 0, false);
            let c = b.card();
            b.fault(Fault::Bits(5, bits));
            b.round(&c, 32, 16);
            assert!(b.chip.lock().unwrap().fault.is_none());
        }
    }
    let b = bench(QEMU, 1, 0, false);
    let c = b.card();
    b.fault(Fault::Bits(2, int::ADMA));
    b.round(&c, 32, 16);
    assert_eq!(b.lines(), ["sdhci0-slot0: Got ADMA2 error 0x00"]);
    // One that says nothing is given up in time, and told of.
    b.fault(Fault::Hang);
    b.round(&c, 32, 16);
    let lines = b.lines();
    assert_eq!(lines[0], "sdhci0-slot0: Controller timeout");
    assert!(lines[1].contains("REGISTER DUMP"));
}

#[test]
fn a_buffer_the_controller_may_still_use_is_kept() {
    let b = bench(QEMU, 1, 0, false);
    let c = b.card();
    let pages = b.memory.pages();
    b.fault(Fault::Hang);
    b.chip.lock().unwrap().stuck = true;
    let (buf, r) = c.transfer(&*b.slot, &s(), Direction::Read, 0, vec![0; 4096].into());
    assert_eq!((buf.len(), r), (0, Err(MmcError::Timeout)));
    assert!(b.memory.pages() > pages, "given back");
    assert!(!b.slot.shut_down(&s()));
}

#[test]
fn a_card_that_leaves_fails_its_request_at_once() {
    for caps in [QEMU, QEMU & !reg::caps::ADMA2] {
        let b = bench(caps, 1, 0, false);
        let c = b.card();
        b.slot.take_change();
        assert!(!b.slot.is_gone());
        b.fault(Fault::Pulled(3));
        let (buf, r) = c.transfer(&*b.slot, &s(), Direction::Read, 0, vec![0; 8192].into());
        assert_eq!((buf.len(), r), (8192, Err(MmcError::Gone)));
        assert!(b.slot.take_change() && b.slot.is_gone());
        assert!(!b.slot.present(&s()));
        // Another is put in: it is not the one that left.
        b.chip.lock().unwrap().insert(SdCard::high_capacity(128));
        assert!(b.slot.intr() && b.slot.take_change());
        let (_, r) = c.transfer(&*b.slot, &s(), Direction::Read, 0, vec![0; 512].into());
        assert_eq!(r, Err(MmcError::Gone));
        b.slot.set_ios(&s(), &Ios::OFF);
        b.slot.arrived();
        let c = b.card();
        assert_eq!(c.sectors, 128 * 2048);
        b.round(&c, 0, 8);
    }
}

#[test]
fn turning_an_empty_or_unusable_slot_off_is_no_removal() {
    let b = bench(QEMU, 1, 0, false);
    b.slot.set_ios(&s(), &Ios::OFF);
    b.chip.lock().unwrap().pull();
    assert!(b.slot.intr());
    assert!(b.slot.take_change() && !b.slot.is_gone());
}

#[test]
fn a_controller_that_vanished_is_not_listened_to() {
    let b = bench(QEMU, 1, 0, false);
    b.chip.lock().unwrap().r.fill(0xff);
    assert!(!b.slot.intr());
    assert!(!b.slot.present(&s()));
}

#[test]
fn unusable_controllers_are_refused() {
    let slot = |caps: u32, stuck| {
        let b = bench(QEMU, 2, 0, false);
        {
            let mut c = b.chip.lock().unwrap();
            c.set(reg::CAPABILITIES, caps);
            c.stuck = stuck;
        }
        let cfg = Config {
            name: "x".into(),
            quirks: 0,
            caps: None,
            detect: Detect::Controller,
        };
        Slot::new(
            Window0(Arc::clone(&b.chip)),
            Arc::clone(&b.os) as Arc<dyn Os>,
            cfg,
            None,
            Arc::new(AtomicI32::new(10)),
            &s(),
        )
        .err()
    };
    assert_eq!(slot(QEMU, false), None);
    assert_eq!(slot(QEMU | 0x8000_0000, false), Some("shared bus slot"));
    assert_eq!(slot(QEMU, true), Some("reset did not finish"));
}

#[test]
fn the_watcher_adds_and_removes_by_what_it_sees() {
    // (a card in use, one in the slot, seen to leave)
    assert_eq!(step(false, false, false), Step::Nothing);
    assert_eq!(step(false, false, true), Step::Nothing);
    assert_eq!(step(false, true, true), Step::Settle(500));
    assert_eq!(step(true, true, false), Step::Nothing);
    // Swapped before anyone looked.
    assert_eq!(step(true, true, true), Step::Remove);
    assert_eq!(step(true, false, true), Step::Remove);
    assert_eq!(step(true, false, false), Step::Doubt(100));
}

#[test]
fn the_dumps_read_as_freebsds() {
    let b = bench(DRAGON, 2, 0, true);
    assert_eq!(
        b.slot.capabilities(),
        "sdhci0-slot0: 200MHz HS 4bits VDD: 3.0V VCCQ: 3.3V DRV: B DMA removable\n"
    );
    let r = b.slot.registers();
    assert_eq!(r.lines().count(), 14);
    assert!(r.contains("sdhci0-slot0: Caps:     0x3629c8b2 | Caps2:    0x00008007\n"));
    let stop = AtomicBool::new(true);
    b.slot.wait_change(&s(), &stop, 1);
    assert!(stop.load(Ordering::Relaxed));
}
