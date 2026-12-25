// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! Trying the engines out once they are up: work in a process's address
//! space, whose results the processor checks, and a fault on purpose
//! (docs/graphics/southern-islands.md §10). Nothing the reference logged covers
//! page tables, indirect buffers or faults, so this is where they are shown
//! to work.

use alloc::vec::Vec;

use super::command_ring::Ring;
use super::engines::{Area, Event, Machine, Queue, StepError, Up, wait};
use super::engines::{system, video};
use super::memory_hub::{self, Map};
use super::packets::{command, dma};
use super::page_table::{
    self, Access, DIRECTORY_BYTES, Memory as Place, PAGE, Space, TABLE_BYTES, Tables,
};

/// What to try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trial {
    /// Each ring runs commands in a process's address space that move or
    /// write memory, and the result is right.
    Process,
    /// A DMA engine writes where nothing is mapped: it is told of, does no
    /// harm, and [`Trial::Process`] still passes.
    Fault,
}

impl Trial {
    pub const ALL: [Self; 2] = [Self::Process, Self::Fault];

    /// Counting from 1.
    #[must_use]
    pub fn from_number(n: i32) -> Option<Self> {
        let at = usize::try_from(n).ok()?.checked_sub(1)?;
        Self::ALL.get(at).copied()
    }

    pub(super) fn run(self, up: &mut Up, machine: &Machine<'_>) -> Result<(), StepError> {
        let process = Process::new(up.map(), machine)?;
        match self {
            Self::Process => process.run(up),
            Self::Fault => {
                process.fault(up)?;
                process.run(up)
            }
        }
    }
}

/// The context the process has.
const CONTEXT: u32 = 1;
/// Where things are in the process's address space: each in a page table of
/// its own.
const COMMANDS: u64 = 0x10_0000;
const SOURCE: u64 = 0x1_0040_0000;
const LOCAL: u64 = 0x2_0080_0000;
const TARGET: u64 = 0x3f_ffc0_0000;
/// And where nothing is.
const NOWHERE: u64 = 0x5_1234_5000;

/// The bytes moved, and how many of the last are filled instead.
const BYTES: u32 = system::DATA_BYTES;
const FILLED: u32 = 0x1000;
const FILLING: u32 = 0x5eed_f111;

/// Where the process's tables go: one after another, never given back.
struct VideoTables<'a> {
    machine: &'a Machine<'a>,
    map: Map,
    next: u64,
}

impl Tables for VideoTables<'_> {
    fn allocate(&mut self, bytes: u64) -> Option<u64> {
        let at = self.next;
        self.next = at + bytes;
        if self.next > video::TABLES + video::TABLES_BYTES {
            return None;
        }
        let zeroes = [0; 1024];
        let start = self.machine.area.video + at;
        for page in (0..bytes).step_by(4096) {
            let words = usize::try_from((bytes - page).min(4096) / 4).ok()?;
            self.machine
                .memory
                .write_video(start + page, &zeroes[..words]);
        }
        Some(self.map.vram + start)
    }

    fn write(&mut self, table: u64, index: u32, entry: u64) {
        #[allow(clippy::cast_possible_truncation, reason = "the halves")]
        let words = [entry as u32, (entry >> 32) as u32];
        self.machine
            .memory
            .write_video(table - self.map.vram + u64::from(index) * 8, &words);
    }

    fn free(&mut self, _: u64, _: u64) {}
}

/// How much [`video::TABLES`] has to hold: the directory and four tables.
pub(super) const TABLES_BYTES: u64 = DIRECTORY_BYTES + 4 * TABLE_BYTES;

struct Process<'a> {
    machine: &'a Machine<'a>,
    /// The directory's address. The tables stay as they are until the next
    /// trial makes them again.
    directory: u64,
}

impl<'a> Process<'a> {
    fn new(map: Map, machine: &'a Machine<'a>) -> Result<Self, StepError> {
        let Area { video, system, .. } = machine.area;
        let shared = |at: u32| Place::System(system + u64::from(at));
        let mut space = Space::new(VideoTables {
            machine,
            map,
            next: video::TABLES,
        })
        .map_err(StepError::Tables)?;
        let data = u64::from(BYTES);
        let read = Access {
            read: true,
            write: false,
        };
        let both = Access::READ_WRITE;
        for (at, bytes, place, access) in [
            (COMMANDS, PAGE, shared(system::BUFFER), read),
            (SOURCE, data, shared(system::SOURCE), read),
            (LOCAL, data, Place::Video(video + video::DATA), both),
            (TARGET, data, shared(system::TARGET), both),
        ] {
            space
                .map(at, bytes, place, access)
                .map_err(StepError::Tables)?;
        }
        memory_hub::flush_host_writes(machine.registers);
        Ok(Self {
            machine,
            directory: space.directory(),
        })
    }

    /// Runs `commands` on `queue` in the process's context, to the end.
    fn finish(&self, up: &mut Up, queue: Queue, mut commands: Vec<u32>) -> Result<(), StepError> {
        let memory = self.machine.memory;
        match queue {
            Queue::Command(_) => command::pad(&mut commands, 8),
            Queue::Dma(_) => dma::pad(&mut commands, dma::BUFFER_ALIGN),
        }
        let words = u32::try_from(commands.len()).unwrap_or(u32::MAX);
        if u64::from(words) > PAGE / 4 {
            return Err(StepError::Full(queue));
        }
        memory.write_system(system::BUFFER, &commands);
        let directory = self.directory;
        let number = up.submit(self.machine, queue, |out| match queue {
            Queue::Command(ring) => {
                let kind = if ring == Ring::Graphics {
                    command::Kind::Graphics
                } else {
                    command::Kind::Compute
                };
                command::set_directory(out, kind, CONTEXT, directory);
                let buffer = command::Buffer {
                    address: COMMANDS,
                    words,
                    context: CONTEXT,
                    constant: false,
                };
                let graphics = kind == command::Kind::Graphics;
                if graphics {
                    command::context_control(out, true);
                }
                command::run(out, &buffer, graphics);
            }
            Queue::Dma(_) => {
                dma::set_directory(out, CONTEXT, directory);
                dma::run(out, COMMANDS, words, CONTEXT);
            }
        })?;
        if wait(self.machine, || Up::finished(memory, queue) == number) {
            Ok(())
        } else {
            Err(StepError::Fence(queue))
        }
    }

    /// Each ring moves or writes memory, and the processor looks.
    fn run(&self, up: &mut Up) -> Result<(), StepError> {
        let Machine {
            registers,
            memory,
            area,
            interrupts,
            ..
        } = *self.machine;
        let before = interrupts.counts();
        for queue in Queue::ALL {
            // Another pattern for each ring.
            let salt = 0x1111_1111 * (1 + u32::from(queue.number()));
            let pattern = |at: u32| at.wrapping_mul(0x9e37_79b1) ^ salt;
            let page = |first: u32, word: &dyn Fn(u32) -> u32| {
                (first..first + 0x1000)
                    .step_by(4)
                    .map(word)
                    .collect::<Vec<u32>>()
            };
            for first in (0..BYTES).step_by(0x1000) {
                memory.write_system(system::SOURCE + first, &page(first, &pattern));
                memory.write_system(system::TARGET + first, &page(first, &|at| !pattern(at)));
            }
            let mut commands = Vec::new();
            // How much is written, and with what at its end.
            let (written, filled) = match queue {
                Queue::Dma(_) => {
                    let whole = u64::from(BYTES);
                    dma::copy(&mut commands, SOURCE, LOCAL, whole);
                    let kept = BYTES - FILLED;
                    dma::fill(
                        &mut commands,
                        LOCAL + u64::from(kept),
                        FILLING,
                        u64::from(FILLED),
                    );
                    dma::copy(&mut commands, LOCAL, TARGET, whole);
                    (BYTES, FILLED)
                }
                Queue::Command(_) => {
                    let words = [0, 4, 8, 12].map(pattern);
                    for to in [LOCAL, TARGET] {
                        command::write_memory(&mut commands, to, &words);
                    }
                    (16, 0)
                }
            };
            self.finish(up, queue, commands)?;
            let expected = |at: u32| {
                if at >= written {
                    !pattern(at)
                } else if at >= written - filled {
                    FILLING
                } else {
                    pattern(at)
                }
            };
            for at in (0..BYTES).step_by(4) {
                let read = memory.read_system(system::TARGET + at);
                if read != expected(at) {
                    return Err(StepError::Data(queue, at, read));
                }
            }
            // Video memory itself, by the processor's window.
            memory_hub::invalidate_host_reads(registers);
            for at in [0, 12, written / 2, written - 4] {
                let read = memory.read_video(area.video + video::DATA + u64::from(at));
                if read != expected(at) {
                    return Err(StepError::Data(queue, at, read));
                }
            }
        }
        if interrupts.counts().faults != before.faults {
            return Err(StepError::Fault(interrupts.last_fault()));
        }
        Ok(())
    }

    /// Writes a word where nothing is mapped.
    fn fault(&self, up: &mut Up) -> Result<(), StepError> {
        let interrupts = self.machine.interrupts;
        let before = interrupts.counts().faults;
        let mut commands = Vec::new();
        dma::write(&mut commands, NOWHERE, &[1]);
        self.finish(up, Queue::ALL[3], commands)?;
        wait(self.machine, || interrupts.counts().faults != before);
        let page = u32::try_from(NOWHERE / page_table::PAGE).unwrap_or(0);
        let seen = (interrupts.counts().faults != before)
            .then(|| interrupts.last_fault())
            .flatten();
        (self.machine.report)(Event::Faulted(seen));
        match seen {
            Some((p, c)) if p == page && u32::from(c) == CONTEXT => Ok(()),
            other => Err(StepError::Fault(other)),
        }
    }
}
