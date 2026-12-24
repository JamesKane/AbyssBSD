// SPDX-License-Identifier: MIT
// Copyright 2008 Advanced Micro Devices, Inc.
// Copyright 2008 Red Hat Inc.
// Copyright 2009 Jerome Glisse.
// Copyright (c) 2026 The AbyssBSD Project
//! A program's job as it is put on a ring: the packets around its commands,
//! in the reference's order (`amdgpu_ib_schedule` and `amdgpu_vm_flush`, with
//! `gfx_v6_0.c`'s and `si_dma.c`'s packets). The driver's own fence, which
//! ends every job, is [`super::engines::Up::submit`]'s.

use alloc::vec::Vec;

use super::command_ring::Ring;
use super::engines::Queue;
use super::packets::{command, dma};

/// Commands a program keeps in its own memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Commands {
    /// In the program's address space.
    pub address: u64,
    pub bytes: u32,
    /// For the constant engine.
    pub constant: bool,
}

/// Why commands are not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not on the boundary the engine needs, or not whole words.
    Alignment,
    /// Nothing, or more than a packet can say.
    Size,
    /// For the constant engine, which only the graphics ring has.
    Constant,
}

impl Commands {
    /// The most words a packet can say.
    const MOST_WORDS: u32 = 0xf_ffff;

    /// Checks what a program asked for, before anything is put on `queue`.
    ///
    /// # Errors
    ///
    /// [`Refused`].
    pub fn check(&self, queue: Queue) -> Result<(), Refused> {
        // A DMA engine's packet has no room for an address's low 5 bits, and
        // the engine reads 8 words at a time.
        let (address, bytes) = match queue {
            Queue::Command(_) => (4, 4),
            Queue::Dma(_) => (32, 32),
        };
        if !self.address.is_multiple_of(address) || !self.bytes.is_multiple_of(bytes) {
            return Err(Refused::Alignment);
        }
        if self.bytes == 0 || self.bytes / 4 > Self::MOST_WORDS {
            return Err(Refused::Size);
        }
        if self.constant && queue != Queue::Command(Ring::Graphics) {
            return Err(Refused::Constant);
        }
        Ok(())
    }
}

/// A job, without its commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    /// The program's context, one of [`super::memory_hub::PROCESS_CONTEXTS`].
    pub context: u32,
    /// Its directory, if the context has another or the caches may hold
    /// translations that have changed.
    pub directory: Option<u64>,
    /// The last job on the ring was another program's, or another's of its
    /// contexts.
    pub switched: bool,
    /// The program asked for the read caches to be emptied first.
    pub read_again: bool,
    /// The word (by the memory controller's address) where the ring's jobs
    /// write their numbers, and the last one's: waited for before the
    /// address space changes or another program's state is loaded.
    pub last: (u64, u32),
    /// A word pair of the program's to write a number to when the job is
    /// done, by the memory controller's address.
    pub tell: Option<(u64, u64)>,
}

/// Appends the job to `out`, which starts where a multiple of 8 words of the
/// ring does.
pub fn write(out: &mut Vec<u32>, queue: Queue, job: &Job, commands: &[Commands]) {
    let wait = job.switched || job.directory.is_some();
    let (last, number) = job.last;
    match queue {
        Queue::Command(ring) => {
            let kind = match ring {
                Ring::Graphics => command::Kind::Graphics,
                Ring::Compute0 | Ring::Compute1 => command::Kind::Compute,
            };
            let graphics = kind == command::Kind::Graphics;
            if job.read_again {
                command::read_again(out);
            }
            if wait {
                command::wait_memory(out, kind, last, number);
            }
            if let Some(directory) = job.directory {
                command::set_directory(out, kind, job.context, directory);
            }
            command::flush_host_writes(out, kind);
            if graphics {
                command::context_control(out, job.switched);
            }
            for (n, c) in commands.iter().enumerate() {
                let buffer = command::Buffer {
                    address: c.address,
                    words: c.bytes / 4,
                    context: job.context,
                    constant: c.constant,
                };
                command::run(out, &buffer, job.switched && n == 0);
            }
            command::invalidate_host_reads(out, kind);
            if let Some((address, value)) = job.tell {
                command::fence(out, address, value, true, false);
            }
        }
        Queue::Dma(_) => {
            if wait {
                dma::wait_memory(out, last, number);
            }
            if let Some(directory) = job.directory {
                dma::set_directory(out, job.context, directory);
            }
            dma::flush_host_writes(out);
            for c in commands {
                dma::run(out, c.address, c.bytes / 4, job.context);
            }
            dma::invalidate_host_reads(out);
            if let Some((address, value)) = job.tell {
                dma::fence(out, address, value, true, false);
            }
        }
    }
}

/// Work of the driver's own on a DMA engine, by the memory controller's
/// addresses: whole pages (`amdgpu_fill_buffer`, `amdgpu_copy_buffer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Zeros.
    Clear {
        to: u64,
        bytes: u64,
    },
    Copy {
        from: u64,
        to: u64,
        bytes: u64,
    },
}

/// Appends `work` to a DMA engine's `out`. The processor's writes are seen by
/// it, and its own by the processor afterwards.
pub fn write_work(out: &mut Vec<u32>, work: Work) {
    dma::flush_host_writes(out);
    match work {
        Work::Clear { to, bytes } => dma::fill(out, to, 0, bytes),
        Work::Copy { from, to, bytes } => dma::copy(out, from, to, bytes),
    }
    dma::invalidate_host_reads(out);
}

#[cfg(test)]
mod tests {
    use super::super::dma_engine::Engine;
    use super::*;

    const GRAPHICS: Queue = Queue::Command(Ring::Graphics);
    const COMPUTE: Queue = Queue::Command(Ring::Compute1);
    const DMA: Queue = Queue::Dma(Engine::Second);

    const QUIET: Job = Job {
        context: 5,
        directory: None,
        switched: false,
        read_again: false,
        last: (0xff_0000_1200, 41),
        tell: None,
    };
    const FULL: Job = Job {
        context: 5,
        directory: Some(0xf4_0123_4000),
        switched: true,
        read_again: true,
        last: (0xff_0000_1200, 41),
        tell: Some((0xff_0040_0018, 0x1_0000_002a)),
    };

    fn commands(address: u64) -> Commands {
        Commands {
            address,
            bytes: 64,
            constant: false,
        }
    }

    fn written(queue: Queue, job: &Job, commands: &[Commands]) -> Vec<u32> {
        let mut out = Vec::new();
        write(&mut out, queue, job, commands);
        out
    }

    /// Each packet of the command processor: its opcode and body.
    fn packets(mut words: &[u32]) -> Vec<(u32, &[u32])> {
        let mut found = Vec::new();
        while let [header, rest @ ..] = words {
            assert_eq!(header >> 30, 3, "not a header: {header:#x}");
            let (body, after) = rest.split_at((header >> 16 & 0x3fff) as usize + 1);
            found.push((header >> 8 & 0xff, body));
            words = after;
        }
        found
    }

    fn opcodes(words: &[u32]) -> Vec<u32> {
        packets(words).into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn a_graphics_job_is_in_the_references_order() {
        let mut constant = commands(0x20_0000);
        constant.constant = true;
        let out = written(GRAPHICS, &FULL, &[constant, commands(0x30_0000)]);
        assert_eq!(
            opcodes(&out),
            [
                0x43, // the read caches
                0x3c, 0x8b, 0x8b, // the last job
                0x37, 0x37, 0x3c, 0x42, 0x8b, 0x8b, // the address space
                0x37, // the processor's writes
                0x46, 0x28, // the context
                0x8b, 0x31, 0x3f, // the commands
                0x37, // the processor's reads
                0x68, 0x43, 0x47, // the program's fence
            ]
        );
        let all = packets(&out);
        assert_eq!(all[1].1[1..4], [0x0000_1200, 0xff, 41]);
        assert_eq!(all[4].1[1..], [0x54f + 5, 0, 0x0f40_1234]);
    }

    #[test]
    fn the_next_job_of_the_same_program_waits_for_nothing() {
        let out = written(GRAPHICS, &QUIET, &[commands(0x30_0000)]);
        assert_eq!(opcodes(&out), [0x37, 0x28, 0x3f, 0x37]);
        let run = packets(&out)[2].1;
        assert_eq!(run, [0x30_0000, 0, 5 << 24 | 16]);
    }

    #[test]
    fn a_compute_job_has_none_of_what_is_only_for_graphics() {
        let out = written(COMPUTE, &FULL, &[commands(0x30_0000)]);
        let seen = opcodes(&out);
        assert_eq!(
            seen,
            [
                0x43, 0x3c, 0x37, 0x37, 0x3c, 0x37, 0x8b, 0x3f, 0x37, 0x68, 0x43, 0x47
            ]
        );
    }

    #[test]
    fn a_dma_jobs_commands_end_on_the_engines_boundary() {
        for (job, buffers) in [(FULL, 2), (QUIET, 3)] {
            let list: Vec<_> = (0..buffers)
                .map(|n| commands(0x30_0000 + n * 0x100))
                .collect();
            let out = written(DMA, &job, &list);
            let runs: Vec<usize> = (0..out.len()).filter(|i| out[*i] == 0x4050_0000).collect();
            assert_eq!(runs.len(), list.len());
            for (at, c) in runs.into_iter().zip(&list) {
                assert_eq!((at + 3) % 8, 0);
                assert_eq!(u64::from(out[at + 1]), c.address);
                assert_eq!(out[at + 2], 16 << 12);
            }
            // The program's number, both halves.
            assert_eq!(out.contains(&0x40_0018), job.tell.is_some());
            assert_eq!(out.contains(&0x40_001c), job.tell.is_some());
        }
    }

    /// Every byte once, past 4 GiB too, and nothing else.
    #[test]
    fn the_drivers_own_work_covers_its_range() {
        const TO: u64 = 0xf4_ffff_f000;
        const FROM: u64 = 0xf5_4000_0000;
        const BYTES: u64 = (2 << 20) + 4096;
        let halves = |a: u64| [a & 0xffff_ffff, a >> 32].map(|h| u32::try_from(h).unwrap());
        let mut out = Vec::new();
        write_work(
            &mut out,
            Work::Clear {
                to: TO,
                bytes: BYTES,
            },
        );
        let mut at = TO;
        for p in out[3..out.len() - 3].as_chunks::<4>().0 {
            assert_eq!(p[0] >> 28, 0xd);
            let [low, high] = halves(at);
            assert_eq!(p[1..], [low, 0, high << 16]);
            at += u64::from(p[0] & 0xf_ffff) * 4;
        }
        assert_eq!(at, TO + BYTES);

        out.clear();
        let work = Work::Copy {
            from: FROM,
            to: TO,
            bytes: BYTES,
        };
        write_work(&mut out, work);
        let mut done = 0;
        for p in out[3..out.len() - 3].as_chunks::<5>().0 {
            assert_eq!(p[0] >> 26, 0x3 << 2 | 1);
            assert_eq!([p[1], p[3]], halves(TO + done));
            assert_eq!([p[2], p[4]], halves(FROM + done));
            done += u64::from(p[0] & 0xf_ffff);
        }
        assert_eq!(done, BYTES);
        // The window's writes before it, and its reads after.
        assert_eq!((out[0] >> 28, out[out.len() - 3] >> 28), (9, 9));
    }

    #[test]
    fn commands_an_engine_cannot_run_are_refused() {
        let c = commands(0x1000);
        for queue in [GRAPHICS, COMPUTE, DMA] {
            assert_eq!(c.check(queue), Ok(()));
            for bad in [
                Commands {
                    address: 0x1002,
                    ..c
                },
                Commands { bytes: 62, ..c },
            ] {
                assert_eq!(bad.check(queue), Err(Refused::Alignment));
            }
            for bytes in [0, 0x40_0000] {
                assert_eq!(Commands { bytes, ..c }.check(queue), Err(Refused::Size));
            }
        }
        for bad in [
            Commands {
                address: 0x1010,
                ..c
            },
            Commands { bytes: 48, ..c },
        ] {
            assert_eq!(bad.check(GRAPHICS), Ok(()));
            assert_eq!(bad.check(DMA), Err(Refused::Alignment));
        }
        let constant = Commands {
            constant: true,
            ..c
        };
        assert_eq!(constant.check(GRAPHICS), Ok(()));
        assert_eq!(constant.check(COMPUTE), Err(Refused::Constant));
        assert_eq!(constant.check(DMA), Err(Refused::Constant));
    }
}
