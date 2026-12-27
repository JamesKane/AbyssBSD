// SPDX-License-Identifier: BSD-2-Clause
//! The DSP's two graphs for playing 48 kHz, 16-bit stereo, and their modules' settings.
//!
//! The stream graph takes the sound out of shared memory and sets its volume; the device graph
//! gives it to the playback block. The graphs, with all their numbers, are those of the
//! `audioreach-topology` project for the Radxa Dragon Q8B (`SC8280XP-Radxa-Dragon-Q8B.m4`,
//! `subgraph-stream-vol-playback.m4`, `subgraph-device-codec-dma-playback.m4`), its modules that
//! copy sound to a log included.

use alloc::vec;
use alloc::vec::Vec;

use pcm::volume::Gain;
use qcom_spf::graph::{Graph, Module, Setting};

pub const RATE: u32 = 48_000;
const BITS: u32 = 16;
const CHANNELS: u32 = 2;

const SOURCE: u32 = 0x0700_1000;
const DECODER: u32 = 0x0700_1005;
const CONVERTER: u32 = 0x0700_1003;
const VOLUME: u32 = 0x0700_101b;
const FORMATTER: u32 = 0x0700_1015;
const LOG: u32 = 0x0700_101a;
const SINK: u32 = 0x0700_1023;

/// The module that takes the blocks of sound, and the last of its graph.
pub const FIRST: u32 = 0x6001;
const LAST: u32 = 0x6006;
const LEVEL: u32 = 0x6004;

const fn module(kind: u32, number: u32) -> Module {
    Module {
        kind,
        number,
        inputs: if kind == SOURCE { 0 } else { 1 },
        outputs: if kind == SINK { 0 } else { 1 },
    }
}

pub const STREAM: Graph = Graph {
    number: 0x4001,
    direction: 2,
    container: 2,
    stack: 8192,
    modules: &[
        module(SOURCE, FIRST),
        module(DECODER, 0x6002),
        module(CONVERTER, 0x6003),
        module(VOLUME, LEVEL),
        module(FORMATTER, 0x6005),
        module(LOG, LAST),
    ],
};

pub const DEVICE: Graph = Graph {
    number: 0x4011,
    direction: 1,
    container: 3,
    stack: 8192,
    modules: &[
        module(LOG, 0x6110),
        module(FORMATTER, 0x6111),
        module(SINK, 0x6112),
    ],
};

/// The device graph goes on from the stream graph.
pub const DEVICE_AFTER: Option<u32> = Some(LAST);

/// Two halves of a word, the low one first.
const fn halves(low: u32, high: u32) -> u32 {
    low | high << 16
}

const PCM: u32 = 0x0900_1000;
/// The bytes of a format that count, without what fills its last word.
const FORMAT_SIZE: u32 = 18;
/// Fixed point; the bits that are not the sign; the low byte first.
const FIXED: u32 = 1;
const FRACTION: u32 = 15;
const LITTLE: u32 = 1;
/// Left and right: in bytes, and in halves.
const SIDES: u32 = 1 | 2 << 8;
const WIDE_SIDES: u32 = halves(1, 2);
/// How the channels lie: sample by sample, or each in a buffer of its own.
const INTERLEAVED: u32 = 1;
const APART: u32 = 3;

/// The settings of module `m`, one command's worth.
#[must_use]
pub fn settings(m: &Module) -> Vec<Setting> {
    let set = |parameter, value| Setting {
        module: m.number,
        parameter,
        value,
    };
    let output = |layout| {
        let format = [
            halves(BITS, 1),
            halves(BITS, FRACTION),
            halves(LITTLE, layout),
            halves(0, CHANNELS),
            SIDES,
        ];
        let mut value = vec![FIXED, PCM, FORMAT_SIZE];
        value.extend(format);
        vec![set(0x0800_1008, value)]
    };
    match m.kind {
        SOURCE => vec![set(
            0x0800_100c,
            vec![
                FIXED,
                PCM,
                FORMAT_SIZE,
                RATE,
                BITS | 1 << 16 | INTERLEAVED << 24,
                halves(BITS, FRACTION),
                halves(LITTLE, CHANNELS),
                SIDES,
            ],
        )],
        DECODER => output(INTERLEAVED),
        CONVERTER => output(APART),
        FORMATTER => vec![set(
            0x0800_1024,
            vec![RATE, halves(BITS, CHANNELS), WIDE_SIDES],
        )],
        SINK => vec![
            set(0x0800_1017, vec![RATE, halves(BITS, CHANNELS), FIXED]),
            // One block of the DSP's own at a time.
            set(0x0800_1018, vec![1]),
            // The playback block's first interface, both channels.
            set(0x0800_1063, vec![1, 1, 3]),
            set(0x0800_1176, vec![0]),
        ],
        LOG => {
            let code = if m.number == LAST { 0x19af } else { 0x19ab };
            vec![
                set(0x0800_1026, vec![1]),
                set(0x0800_1031, vec![code, 1, 0]),
            ]
        }
        // The volume is set once the graph runs.
        _ => vec![],
    }
}

/// The volume at `percent`, 0.6 dB a step, 100 being the sound as it is.
#[must_use]
pub fn volume(percent: u8) -> Setting {
    Setting {
        module: LEVEL,
        parameter: 0x0800_1035,
        value: vec![Gain::from_percent(percent).q16() >> 3],
    }
}
