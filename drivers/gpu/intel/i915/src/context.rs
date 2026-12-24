// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! A context's image (`intel_lrc.c`): the registers the hardware loads when it
//! switches to the context, and saves when it leaves, written as commands. A
//! page of the hardware's own comes first.

use crate::engine::{Engine, clear, set};

/// Memory the engines and the processor share, by 32-bit words.
pub trait Words {
    fn get(&self, n: usize) -> u32;
    fn put(&self, n: usize, value: u32);
}

/// The words before the registers: a page.
pub const STATE: usize = 1024;

/// A step of the image: words to leave out, or a command that loads registers,
/// "posted" or not, at these offsets from the engine's first.
enum Step {
    Skip(usize),
    Load(bool, &'static [u32]),
}

const RING: &[u32] = &[
    0x244, 0x034, 0x030, 0x038, 0x03c, 0x168, 0x140, 0x110, 0x11c, 0x114, 0x118, 0x1c0, 0x1c4,
    0x1c8,
];
const TABLES: &[u32] = &[
    0x3a8, 0x28c, 0x288, 0x284, 0x280, 0x27c, 0x278, 0x274, 0x270,
];
const REST: &[u32] = &[
    0x028, 0x09c, 0x0c0, 0x178, 0x17c, 0x358, 0x170, 0x150, 0x154, 0x158, 0x41c, 0x600, 0x604,
    0x608, 0x60c, 0x610, 0x614, 0x618, 0x61c, 0x620, 0x624, 0x628, 0x62c, 0x630, 0x634, 0x638,
    0x63c, 0x640, 0x644, 0x648, 0x64c, 0x650, 0x654, 0x658, 0x65c, 0x660, 0x664, 0x668, 0x66c,
    0x670, 0x674, 0x678, 0x67c, 0x068,
];

/// The layout: the engines differ in one register, the render engine's power
/// request.
const fn steps(e: Engine) -> [Step; 8] {
    let own = match e {
        Engine::Render => Step::Load(false, &[0xc8]),
        _ => Step::Load(true, &[0x200]),
    };
    [
        Step::Skip(1),
        Step::Load(true, RING),
        Step::Skip(3),
        Step::Load(true, TABLES),
        Step::Skip(13),
        own,
        Step::Skip(13),
        Step::Load(true, REST),
    ]
}

/// Where the values are, in words of the registers' page.
const CONTROL: usize = 0x03;
const HEAD: usize = 0x05;
const TAIL: usize = 0x07;
const RING_START: usize = 0x09;
const RING_CONTROL: usize = 0x0b;
const INDIRECT: usize = 0x1b;
const INDIRECT_AT: usize = 0x1d;
const TIMESTAMP: usize = 0x23;
const ROOT_HIGH: usize = 0x31;
const ROOT_LOW: usize = 0x33;
const POWER: usize = 0x43;
const MODE_MI: usize = 0x55;
const BATCH_OFFSET: usize = 0x65;

/// What a context starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// Its ring in the global address space, and the bytes of it.
    pub ring: u32,
    pub ring_bytes: u32,
    /// The physical address of its page tables' root.
    pub root: u64,
    /// Commands run at each switch to it, and the bytes of them, whole cache
    /// lines.
    pub indirect: Option<(u32, u32)>,
    /// What part of the render engine is to be on.
    pub power: u32,
}

/// Writes the registers a context needs before its first run into `image`.
/// `blank`: the image holds nothing yet, and the hardware is not to load the
/// rest of it; else it is a copy of the engine's default image.
pub fn prepare(image: &impl Words, e: Engine, s: &Start, blank: bool) {
    const END: u32 = 0x0a << 23;
    const RESTORE_INHIBIT: u32 = 1 << 0;
    const RESOURCE_STREAMER: u32 = 1 << 1;
    const SAVE_INHIBIT: u32 = 1 << 2;
    const NO_WAIT_SWITCH: u32 = 1 << 3;
    let put = |n: usize, v| image.put(STATE + n, v);
    // The hardware's page.
    (0..STATE).for_each(|n| image.put(n, 0));
    if blank {
        (0..1024).for_each(|n| put(n, 0));
    }
    let mut at = 0;
    for step in steps(e) {
        match step {
            Step::Skip(n) => at += n,
            Step::Load(posted, registers) => {
                let count = u32::try_from(registers.len()).unwrap_or(0);
                let posted = if posted { 1 << 12 } else { 0 };
                put(at, 0x22 << 23 | posted | (2 * count - 1));
                at += 1;
                for r in registers {
                    put(at, e.base() + r);
                    at += 2;
                }
            }
        }
    }
    if blank {
        put(at, END);
    }
    let inhibit = if blank { RESTORE_INHIBIT } else { 0 };
    put(
        CONTROL,
        set(NO_WAIT_SWITCH) | clear(RESTORE_INHIBIT | SAVE_INHIBIT | RESOURCE_STREAMER) | inhibit,
    );
    put(TIMESTAMP, 0);
    put(BATCH_OFFSET, 0);
    #[allow(clippy::cast_possible_truncation, reason = "by halves")]
    {
        put(ROOT_HIGH, (s.root >> 32) as u32);
        put(ROOT_LOW, s.root as u32);
    }
    if let Some((address, bytes)) = s.indirect {
        put(INDIRECT, address | (bytes / 64));
        put(INDIRECT_AT, 0x26 << 6);
    }
    let mode = image.get(STATE + MODE_MI);
    put(MODE_MI, mode & !(1 << 8) | clear(1 << 8));
    put(RING_START, s.ring);
    put(RING_CONTROL, (s.ring_bytes - 4096) | 1);
    if e == Engine::Render {
        put(POWER, s.power);
    }
    rewind(image, 0);
}

/// Has the context go on at byte `head` of its ring, with nothing to do.
pub fn rewind(image: &impl Words, head: u32) {
    image.put(STATE + HEAD, head);
    image.put(STATE + TAIL, head);
}

/// Has the context run up to byte `tail` of its ring.
pub fn set_tail(image: &impl Words, tail: u32) {
    image.put(STATE + TAIL, tail);
}

/// What an engine is told to run: a context by its image's address in the
/// global address space, and a number of its own. `reload`: even if it is the
/// one that runs.
#[must_use]
pub const fn descriptor(image: u32, number: u32, reload: bool) -> u64 {
    const VALID: u32 = 1 << 0;
    const RELOAD: u32 = 1 << 2;
    /// Page tables of four levels.
    const LEVELS: u32 = 3 << 3;
    const PRIVILEGE: u32 = 1 << 8;
    let reload = if reload { RELOAD } else { 0 };
    (number as u64) << 32 | (image | VALID | LEVELS | PRIVILEGE | reload) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use core::cell::RefCell;

    struct Image(RefCell<Vec<u32>>);

    impl Words for Image {
        fn get(&self, n: usize) -> u32 {
            self.0.borrow()[n]
        }
        fn put(&self, n: usize, value: u32) {
            self.0.borrow_mut()[n] = value;
        }
    }

    #[test]
    fn the_values_are_their_registers() {
        for e in Engine::ALL {
            let image = Image(RefCell::new(alloc::vec![0xdead_beef; 2048]));
            let s = Start {
                ring: 0x10_0000,
                ring_bytes: 16384,
                root: 0x1_2345_6000,
                indirect: Some((0x20_0000, 256)),
                power: 0x8000_0088,
            };
            prepare(&image, e, &s, true);
            // The register each value belongs to is the word before it.
            let value = |register| {
                let words = image.0.borrow();
                let at = |n: &usize| words[STATE + n - 1] == e.base() + register;
                let n = [
                    CONTROL,
                    HEAD,
                    TAIL,
                    RING_START,
                    RING_CONTROL,
                    INDIRECT,
                    INDIRECT_AT,
                    TIMESTAMP,
                    ROOT_HIGH,
                    ROOT_LOW,
                    POWER,
                    MODE_MI,
                    BATCH_OFFSET,
                ]
                .into_iter()
                .find(at);
                n.map(|n| words[STATE + n])
            };
            assert_eq!(value(0x244), Some(0xf_0009));
            assert_eq!((value(0x34), value(0x30)), (Some(0), Some(0)));
            assert_eq!((value(0x38), value(0x3c)), (Some(0x10_0000), Some(0x3001)));
            assert_eq!((value(0x1c4), value(0x1c8)), (Some(0x20_0004), Some(0x980)));
            assert_eq!((value(0x274), value(0x270)), (Some(1), Some(0x2345_6000)));
            assert_eq!((value(0x3a8), value(0x158)), (Some(0), Some(0)));
            assert_eq!(value(0x9c), Some(0x100_0000));
            assert_eq!(value(0xc8), (e == Engine::Render).then_some(0x8000_0088));
        }
    }

    #[test]
    fn descriptors() {
        assert_eq!(descriptor(0x12_3000, 7, false), 0x7_0012_3119);
        assert_eq!(descriptor(0x12_3000, 7, true), 0x7_0012_311d);
    }
}
