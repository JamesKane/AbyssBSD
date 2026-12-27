// SPDX-License-Identifier: BSD-2-Clause
//! Graphs of modules in the DSP, which make and move sound: the payloads that build one, set its
//! modules, and start and stop it.
//!
//! The numbers of graphs and modules are this side's to choose. A graph here has one container (a
//! thread of the DSP) with all its modules, in a row.

use alloc::vec::Vec;

use crate::bytes;
use crate::gpr::MANAGER;

pub const OPEN: u32 = 0x0100_1000;
pub const PREPARE: u32 = 0x0100_1001;
pub const START: u32 = 0x0100_1002;
pub const STOP: u32 = 0x0100_1003;
pub const CLOSE: u32 = 0x0100_1004;
pub const SET: u32 = 0x0100_1006;

/// The manager's parameters.
const CONTAINERS: u32 = 0x0800_1000;
const GRAPHS: u32 = 0x0800_1001;
const MODULES: u32 = 0x0800_1002;
const MODULE_PROPERTIES: u32 = 0x0800_1003;
const CONNECTIONS: u32 = 0x0800_1004;
const LIST: u32 = 0x0800_1005;

/// A graph's properties, a container's, and a module's.
const PERFORMANCE: u32 = 0x0800_100e;
const DIRECTION: u32 = 0x0800_100f;
const SCENARIO: u32 = 0x0800_1010;
const CONTAINER_KIND: u32 = 0x0800_1011;
const POSITION: u32 = 0x0800_1012;
const STACK: u32 = 0x0800_1013;
const PROCESSOR: u32 = 0x0800_1014;
const PORTS: u32 = 0x0800_1015;

const LOW_LATENCY: u32 = 2;
const PLAYING: u32 = 1;
/// Of a stream.
const STREAM: u32 = 1;
const AUDIO_DSP: u32 = 2;

/// The ports of a module that has one of each: where its samples leave, and where they come in.
const OUT: u32 = 1;
const IN: u32 = 2;

/// A module: its kind, its own number, and how many inputs and outputs it may have.
#[derive(Clone, Copy, Debug)]
pub struct Module {
    pub kind: u32,
    pub number: u32,
    pub inputs: u32,
    pub outputs: u32,
}

/// A graph for playing.
#[derive(Clone, Copy, Debug)]
pub struct Graph {
    /// Its number, and its container's.
    pub number: u32,
    /// 1 from the hardware, 2 to it.
    pub direction: u32,
    /// What the container is made for: 2 decoding, 3 the hardware's end.
    pub container: u32,
    /// The container's stack, in bytes.
    pub stack: u32,
    /// The modules, from the first the samples come to, to the last.
    pub modules: &'static [Module],
}

/// A setting of a module: the module's number, the parameter's, and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub module: u32,
    pub parameter: u32,
    pub value: Vec<u32>,
}

/// The payload of a command that carries `settings` in the message itself.
#[must_use]
pub fn settings(settings: &[Setting]) -> Vec<u8> {
    let mut all = Vec::new();
    for s in settings {
        // Each fills a multiple of eight bytes, which its size counts.
        let words = s.value.len().next_multiple_of(2);
        let size = u32::try_from(words * 4).unwrap_or(0);
        all.extend([s.module, s.parameter, size, 0]);
        all.extend(&s.value);
        all.resize(all.len() + words - s.value.len(), 0);
    }
    let size = u32::try_from(all.len() * 4).unwrap_or(0);
    let mut p = bytes(&[0, 0, 0, size]);
    p.extend(bytes(&all));
    p
}

fn of_manager(parameter: u32, value: Vec<u32>) -> Setting {
    Setting {
        module: MANAGER,
        parameter,
        value,
    }
}

fn count<T>(of: &[T]) -> u32 {
    u32::try_from(of.len()).unwrap_or(0)
}

impl Graph {
    /// The payload of [`OPEN`]; `after` is the module of an open graph whose samples go on here.
    #[must_use]
    pub fn open(&self, after: Option<u32>) -> Vec<u8> {
        let id = self.number;
        let modules = self.modules;
        let graph = alloc::vec![
            1,
            id,
            3,
            PERFORMANCE,
            4,
            LOW_LATENCY,
            DIRECTION,
            4,
            self.direction,
            SCENARIO,
            4,
            PLAYING,
        ];
        let container = alloc::vec![
            1,
            id,
            4,
            CONTAINER_KIND,
            8,
            1,
            self.container,
            POSITION,
            4,
            STREAM,
            STACK,
            4,
            self.stack,
            PROCESSOR,
            4,
            AUDIO_DSP,
        ];
        let mut list = alloc::vec![1, id, id, count(modules)];
        list.extend(modules.iter().flat_map(|m| [m.kind, m.number]));
        let mut properties = alloc::vec![count(modules)];
        properties.extend(
            modules
                .iter()
                .flat_map(|m| [m.number, 1, PORTS, 8, m.inputs, m.outputs]),
        );
        let row: Vec<u32> = after
            .into_iter()
            .chain(modules.iter().map(|m| m.number))
            .collect();
        let mut connections = alloc::vec![count(&row).saturating_sub(1)];
        connections.extend(row.windows(2).flat_map(|w| [w[0], OUT, w[1], IN]));
        settings(&[
            of_manager(GRAPHS, graph),
            of_manager(CONTAINERS, container),
            of_manager(MODULES, list),
            of_manager(MODULE_PROPERTIES, properties),
            of_manager(CONNECTIONS, connections),
        ])
    }

    /// The payload of [`PREPARE`], [`START`], [`STOP`] and [`CLOSE`].
    #[must_use]
    pub fn itself(&self) -> Vec<u8> {
        settings(&[of_manager(LIST, alloc::vec![1, self.number])])
    }
}
