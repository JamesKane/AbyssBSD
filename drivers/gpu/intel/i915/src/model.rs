// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! A register window for tests: it holds what is written, and stands in for
//! the parts of the chip that answer.

use core::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::vec::Vec;

use crate::{Registers, Write};

const MAILBOX: u32 = 0x13_8124;
const MAILBOX_DATA: u32 = 0x13_8128;

#[derive(Default)]
pub(crate) struct Model {
    values: RefCell<BTreeMap<u32, u32>>,
    /// The mailbox's answers, by command and data; a missing one is refused.
    answers: RefCell<BTreeMap<(u32, u32), u32>>,
    log: RefCell<Vec<(u32, u32)>>,
    /// No PLL locks or stops.
    pub(crate) stuck: Cell<bool>,
    /// The DisplayPort sink on port D's side channel, by its data.
    pub(crate) sink: RefCell<Option<Vec<u8>>>,
    /// The next this many messages to it are lost.
    pub(crate) lost: Cell<u32>,
}

impl Model {
    /// With these values, as a capture has them: `offset value` to a line.
    pub(crate) fn from_capture(text: &str) -> Self {
        let hex = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap();
        let m = Self::default();
        for l in text.lines() {
            let (offset, value) = l.split_once(' ').unwrap();
            m.set(hex(offset), hex(value));
        }
        m
    }

    /// Sets a register, unlogged.
    pub(crate) fn set(&self, offset: u32, value: u32) {
        self.values.borrow_mut().insert(offset, value);
    }

    pub(crate) fn get(&self, offset: u32) -> u32 {
        self.values.borrow().get(&offset).copied().unwrap_or(0)
    }

    pub(crate) fn answer(&self, command: u32, data: u32, answer: u32) {
        self.answers.borrow_mut().insert((command, data), answer);
    }

    pub(crate) fn refuse(&self, command: u32) {
        self.answers.borrow_mut().retain(|k, _| k.0 != command);
    }

    /// The parts of the display engine that answer a write.
    fn display(&self, offset: u32, value: u32) {
        const WELLS: u32 = 0x4_5404;
        const FIRMWARES_WELLS: u32 = 0x4_5400;
        const PLL_STATUS: u32 = 0x6_c060;
        let on = value >> 31;
        match offset {
            // A pipe runs.
            0x7_0008 | 0x7_1008 | 0x7_2008 => self.set(offset, value & !(1 << 30) | on << 30),
            // A port's buffer is idle.
            0x6_4000 | 0x6_4100 | 0x6_4200 | 0x6_4300 | 0x6_4400 => {
                self.set(offset, value & !(1 << 7) | (on ^ 1) << 7);
            }
            WELLS => {
                let asked = (value | self.get(FIRMWARES_WELLS)) & 0xaaaa_aaaa;
                self.set(offset, value & 0xaaaa_aaaa | asked >> 1);
            }
            0x4_6010 | 0x4_6014 | 0x4_6040 | 0x4_6060 if !self.stuck.get() => {
                let id = [0x4_6010, 0x4_6014, 0x4_6040, 0x4_6060]
                    .iter()
                    .position(|o| *o == offset)
                    .unwrap();
                let status = self.get(PLL_STATUS) & !(1 << (id * 8));
                self.set(PLL_STATUS, status | on << (id * 8));
            }
            0x6_4310 if on != 0 => self.sink_answers(value),
            _ => {}
        }
    }

    /// Port D's side channel, with a sink that is content with any link.
    fn sink_answers(&self, control: u32) {
        const DATA: u32 = 0x6_4314;
        let free = control & 0x03ff_ffff & !(0x1f << 20) & !(1 << 25);
        let mut sink = self.sink.borrow_mut();
        let Some(sink) = sink.as_mut().filter(|_| self.lost.get() == 0) else {
            self.lost.set(self.lost.get().saturating_sub(1));
            self.set(0x6_4310, free | 1 << 28);
            return;
        };
        let message: Vec<u8> = (0..5)
            .flat_map(|n| self.get(DATA + n * 4).to_be_bytes())
            .collect();
        let at = usize::from(message[1]) << 8 | usize::from(message[2]);
        let len = usize::from(message[3]) + 1;
        let whole = |n: usize| u32::try_from(n).unwrap();
        let mut answer = std::vec![0];
        match message[0] >> 4 {
            8 => {
                assert_eq!((control >> 20) & 0x1f, whole(len) + 4);
                sink[at..at + len].copy_from_slice(&message[4..4 + len]);
            }
            9 => answer.extend(&sink[at..at + len]),
            _ => answer[0] = 0x40,
        }
        for (n, part) in answer.chunks(4).enumerate() {
            let mut word = [0; 4];
            word[..part.len()].copy_from_slice(part);
            self.set(DATA + whole(n) * 4, u32::from_be_bytes(word));
        }
        self.set(0x6_4310, free | 1 << 30 | whole(answer.len()) << 20);
    }

    /// The writes since the last call.
    pub(crate) fn take_log(&self) -> Vec<(u32, u32)> {
        self.log.take()
    }
}

impl Registers for Model {
    fn read(&self, offset: u32) -> Option<u32> {
        Some(self.get(offset))
    }
}

impl Write for Model {
    fn write(&self, offset: u32, value: u32) {
        self.log.borrow_mut().push((offset, value));
        if is_event(offset) {
            // Written ones clear.
            let v = self.get(offset);
            self.set(offset, v & !value);
            return;
        }
        self.set(offset, value);
        self.display(offset, value);
        if offset == MAILBOX && value >> 31 != 0 {
            let key = (value & 0xff, self.get(MAILBOX_DATA));
            let answer = self.answers.borrow().get(&key).copied();
            match answer {
                Some(a) => {
                    self.set(MAILBOX_DATA, a);
                    self.set(MAILBOX, 0);
                }
                None => self.set(MAILBOX, 1),
            }
        }
    }
}

/// The registers of events, third in each group of four.
fn is_event(offset: u32) -> bool {
    matches!(offset, 0x4_4308..0x4_4340 | 0x4_4408..0x4_44f0 | 0xc_4008) && offset % 16 == 8
}
