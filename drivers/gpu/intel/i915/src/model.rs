// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! A register window for tests: it holds what is written, and stands in for
//! the parts of the chip that answer.

use core::cell::RefCell;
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
