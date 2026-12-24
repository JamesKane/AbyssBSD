// SPDX-License-Identifier: MIT
// Copyright (c) 2026 The AbyssBSD Project
//! Bringing the engines up against the machine's early log, in lockstep:
//! each access the reference made on each D700, from the memory
//! controller's address space to the DMA engines' ring tests, is made here,
//! in its order, with its value, and no other is. The capture is in
//! `AMDGPU_SI_CAPTURE_DIR` and the microcode, which the log left out, in
//! `AMDGPU_SI_FIRMWARE_DIR`.

use core::cell::RefCell;

use std::vec::Vec;

use super::command_ring::{self, Microcode, Place, Ring};
use super::dma_engine::{self, Engine};
use super::early_tests::{Line, Replay, early};
use super::firmware::{Image, file};
use super::graphics::{self, RunListMemory};
use super::interrupt_ring;
use super::memory_hub::{self, Map, Setup};
use super::packets::{command, dma};
use crate::regs::Window;

const BUSES: [u8; 2] = [2, 6];
const NO_DELAY: &dyn Fn(u64) = &|_| {};

/// The addresses the reference's allocator chose, the same on both GPUs.
const SETUP: Setup = Setup {
    map: Map {
        vram: 0xf4_0000_0000,
        vram_bytes: 6 << 30,
        gart: 0xff_0000_0000,
    },
    table: 0xf4_0000_0000,
    scratch: 0xf4_0020_0000,
    dummy: 0x400_0000,
};
const RUN_LIST: RunListMemory = RunListMemory {
    save: 0xf4_0020_1000,
    clear: 0xf4_0020_2000,
};

const fn place(address: u64, bytes: u32, read_back: u64) -> Place {
    Place {
        address,
        bytes,
        read_back,
    }
}

const GRAPHICS: Place = place(0xff_0061_9000, 16 << 10, 0xff_0040_1040);
const COMPUTE: [Place; 2] = [
    place(0xff_0061_d000, 8 << 10, 0xff_0040_10e0),
    place(0xff_0061_f000, 8 << 10, 0xff_0040_1180),
];
const DMA: [Place; 2] = [
    place(0xff_0062_1000, 8 << 10, 0xff_0040_1220),
    place(0xff_0062_3000, 8 << 10, 0xff_0040_12c0),
];

#[test]
fn the_address_space_replays_the_machine() {
    for bus in BUSES {
        let Some(lines) = early(bus) else {
            return;
        };
        let replay = Replay::after(&lines, "gmc_v6_0_hw_init");
        assert_eq!(memory_hub::program(&replay, NO_DELAY, &SETUP), Ok(true));
        // Next the reference looks at the memory engine, to load it.
        assert!(matches!(replay.peek(), Line::Read(0xa32, 0)), "bus {bus}");
    }
}

#[test]
fn translation_replays_the_machine() {
    for bus in BUSES {
        let Some(lines) = early(bus) else {
            return;
        };
        let replay = Replay::after(&lines, "memory controller microcode end");
        // The memory engine's start is `memory_engine`'s, replayed there.
        while !matches!(replay.peek(), Line::Write(0x819, _)) {
            replay.skip();
        }
        memory_hub::enable(&replay, &SETUP).unwrap();
        // Then it maps its own memory, one buffer after another.
        for _ in 0..8 {
            memory_hub::flush_host_writes(&replay);
            memory_hub::invalidate(&replay, 0);
        }
    }
}

#[test]
fn the_interrupt_ring_replays_the_machine() {
    for bus in BUSES {
        let Some(lines) = early(bus) else {
            return;
        };
        let replay = Replay::after(&lines, "si_ih_hw_init");
        let ring = interrupt_ring::Ring {
            address: 0xff_0060_9000,
            bytes: 64 << 10,
            write_back: 0xff_0040_1000,
            dummy: SETUP.dummy,
        };
        assert!(interrupt_ring::enable(&replay, &ring));
        assert!(replay.at_mark("gfx_v6_0_hw_init"), "bus {bus}");
    }
}

/// The log, but for the microcode's words, which it left out.
struct Uploads<'a> {
    replay: Replay<'a>,
    /// The run list controller's, whose addresses were left out too.
    run_list_words: usize,
    run_list: RefCell<Vec<u32>>,
    prefetch: RefCell<Vec<u32>>,
    constant: RefCell<Vec<u32>>,
    micro: RefCell<Vec<u32>>,
}

impl Window for Uploads<'_> {
    fn read32(&self, offset: usize) -> u32 {
        self.replay.read32(offset)
    }

    fn write32(&self, offset: usize, value: u32) {
        let into = match offset / 4 {
            0x30cb if self.run_list.borrow().len() < self.run_list_words => {
                assert_eq!(value as usize, self.run_list.borrow().len());
                return;
            }
            0x30cc => &self.run_list,
            0x3055 => &self.prefetch,
            0x305b => &self.constant,
            0x3058 => &self.micro,
            _ => return self.replay.write32(offset, value),
        };
        into.borrow_mut().push(value);
    }
}

#[test]
fn the_graphics_block_and_the_rings_replay_the_machine() {
    let Ok(files) = std::env::var("AMDGPU_SI_FIRMWARE_DIR") else {
        return;
    };
    let read = |name| std::fs::read(std::format!("{files}/{name}")).unwrap();
    let [run_list, prefetch, constant, micro] =
        [file::RLC, file::PFP, file::CE, file::ME].map(read);
    let run_list = Image::parse(&run_list).unwrap();
    let microcode = Microcode {
        prefetch: Image::parse(&prefetch).unwrap(),
        constant: Image::parse(&constant).unwrap(),
        micro: Image::parse(&micro).unwrap(),
    };
    for bus in BUSES {
        let Some(lines) = early(bus) else {
            return;
        };
        let w = Uploads {
            replay: Replay::after(&lines, "gfx_v6_0_hw_init"),
            run_list_words: run_list.len(),
            run_list: RefCell::default(),
            prefetch: RefCell::default(),
            constant: RefCell::default(),
            micro: RefCell::default(),
        };
        let config = graphics::configure(&w, NO_DELAY).unwrap();
        // As the reference's own message says: 32 of them.
        assert_eq!(config.compute_unit_count(), 32);
        assert_eq!(config.backends, 0xff);
        assert_eq!(config.address_config, 0x1201_1003);
        graphics::start_run_list(&w, NO_DELAY, &run_list, &RUN_LIST);

        command_ring::load(&w, NO_DELAY, &microcode);
        assert!(command_ring::set_up(
            &w,
            NO_DELAY,
            Ring::Graphics,
            &GRAPHICS
        ));
        // What the ring holds, padded for each time it is published.
        let mut ring = Vec::new();
        let publish = |ring: &mut Vec<u32>, which| {
            command::pad(ring, command::RING_ALIGN);
            command_ring::publish(&w, which, u32::try_from(ring.len()).unwrap());
        };
        command::initialize(&mut ring);
        publish(&mut ring, Ring::Graphics);
        command_ring::start(&w, NO_DELAY);
        command::clear_state(&mut ring);
        publish(&mut ring, Ring::Graphics);
        let test = |ring: &mut Vec<u32>, which| {
            command_ring::begin_test(&w);
            command::write_scratch(ring, command_ring::TEST_AFTER);
            publish(ring, which);
            assert!(command_ring::finish_test(&w, NO_DELAY));
        };
        test(&mut ring, Ring::Graphics);
        let compute = [Ring::Compute0, Ring::Compute1];
        for (which, place) in compute.into_iter().zip(&COMPUTE) {
            assert!(command_ring::set_up(&w, NO_DELAY, which, place));
        }
        for which in compute {
            test(&mut Vec::new(), which);
        }
        command_ring::finish(&w, NO_DELAY);
        assert!(w.replay.at_mark("si_dma_hw_init"), "bus {bus}");

        for (sent, sum) in [
            (&w.run_list, SUMS[0]),
            (&w.prefetch, SUMS[1]),
            (&w.constant, SUMS[2]),
            (&w.micro, SUMS[3]),
        ] {
            assert_eq!(super::early_tests::checksum(&sent.borrow()), sum);
        }
    }
}

/// The run list controller's, prefetch, constant and micro engines'
/// microcode, summed as `early_tests` does, by a program that shares
/// nothing with this code.
const SUMS: [(usize, u32, u32); 4] = [
    (2048, 3_289_072_242, 1_878_281_154),
    (2144, 1_521_268_656, 1_305_261_217),
    (2144, 3_472_009_201, 2_402_568_568),
    (2144, 3_609_270_599, 2_318_408_503),
];

#[test]
fn the_dma_engines_replay_the_machine() {
    for bus in BUSES {
        let Some(lines) = early(bus) else {
            return;
        };
        let replay = Replay::after(&lines, "si_dma_hw_init");
        for (engine, place) in Engine::ALL.into_iter().zip(&DMA) {
            assert!(dma_engine::start(&replay, engine, place));
            // The ring test: a word written to memory.
            let mut ring = Vec::new();
            dma::write(&mut ring, SETUP.map.gart, &[command_ring::TEST_AFTER]);
            dma::pad(&mut ring, dma::RING_ALIGN);
            dma_engine::publish(&replay, engine, u32::try_from(ring.len()).unwrap());
        }
        assert!(replay.at_mark("window end"), "bus {bus}");
    }
}

#[test]
fn a_place_the_hardware_does_not_take_is_refused() {
    struct Untouched;
    impl Window for Untouched {
        fn read32(&self, offset: usize) -> u32 {
            panic!("read {offset:#x}");
        }
        fn write32(&self, offset: usize, _: u32) {
            panic!("write {offset:#x}");
        }
    }
    let big = Place {
        bytes: 1 << 19,
        ..GRAPHICS
    };
    assert!(big.valid() && !dma_engine::start(&Untouched, Engine::First, &big));
    for bad in [
        Place { bytes: 0, ..big },
        Place { bytes: 5000, ..big },
        Place {
            address: 1 << 40,
            ..big
        },
        Place {
            address: 0x10,
            ..big
        },
        Place {
            read_back: 1,
            ..big
        },
    ] {
        assert!(!command_ring::set_up(
            &Untouched,
            NO_DELAY,
            Ring::Compute0,
            &bad
        ));
        assert!(!dma_engine::start(&Untouched, Engine::Second, &bad));
    }
}
