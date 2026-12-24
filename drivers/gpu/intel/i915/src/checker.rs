// SPDX-License-Identifier: MIT
// Copyright (c) 2013-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Programs' batches for the copy engine (`i915_cmd_parser.c`). That engine
//! lets a batch write registers that no program may have, and does the other
//! checks itself. So a batch is read as the engine would read it, command by
//! command, and what runs is a copy the program can not change.
//!
//! A command that is read at another length than the engine does could hide
//! the next. So, other than in the reference, one whose length is not known
//! is refused, and so is a length other than the only right one.

use alloc::vec::Vec;

/// Why a batch does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It is not made of whole commands.
    Broken,
    /// It would do what it may not.
    Forbidden,
    /// It could not be read.
    Unreadable,
}

/// A batch that may run, once [`Checked::settle`] said where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    words: Vec<u32>,
    /// It goes on at a place before its end, in words from its start: where
    /// that is to be written.
    back: Option<(usize, usize)>,
}

const END: u32 = 0x0a << 23;
/// A jump in the program's own space that does not come back, 3 words long.
const JUMP: u32 = 0x31 << 23 | 1 << 8 | 1;

/// How long a command is.
#[derive(Clone, Copy)]
enum Length {
    /// Without a length of its own.
    One,
    /// So many of the lowest bits hold it, less 2.
    Bits(u32),
    /// As `Bits(8)`, and nothing else than this will do.
    Only(u32),
}

/// Where a command names registers: from its second word on, each so many
/// words after the last.
type Every = Option<usize>;

/// What is known of the command.
fn command(head: u32) -> Option<(Length, Every)> {
    /// The other commands of the kind: 2 is for copies.
    const COMMON: u32 = 0;
    const COPIES: u32 = 2;
    match head >> 29 {
        COPIES => return Some((Length::Bits(8), None)),
        COMMON => {}
        _ => return None,
    }
    Some(match head >> 23 & 0x3f {
        // Nothing, interrupt, wait for an event, flush, let others in, report
        // the ring's head, let others in or not, hold flushes back.
        0x00 | 0x02..=0x05 | 0x07 | 0x08 | 0x0b => (Length::One, None),
        // Wait for a line of the display.
        0x12 | 0x13 => (Length::Bits(6), None),
        // Store a word, change the global table (the engine does not).
        0x20 | 0x23 => (Length::Bits(10), None),
        // Registers from words, to memory, from memory, from registers.
        0x22 => (Length::Bits(8), Some(2)),
        0x24 | 0x29 => (Length::Only(4), Some(4)),
        0x2a => (Length::Only(3), Some(1)),
        // Flush, and store a word.
        0x26 => (Length::Bits(6), None),
        // Sums, wait for a number, store in the status page, copy memory,
        // change memory in one step, end if a number is so.
        0x1a | 0x1c | 0x21 | 0x2e | 0x2f | 0x36 => (Length::Bits(8), None),
        0x31 => (Length::Only(3), None),
        _ => return None,
    })
}

/// The registers a program may use: the clocks of the render engine, of what
/// was the video engine once and of this one, how it takes tiles, its
/// context's clock, and its sixteen numbers of 64 bits.
fn may_use(register: u32) -> bool {
    matches!(
        register,
        0x2358 | 0x235c | 0x4358 | 0x435c | 0x2_2200 | 0x2_2358 | 0x2_235c | 0x2_23a8
    ) || (0x2_2600..0x2_2680).contains(&register)
}

/// Reads a batch of `length` words that the program has at `address`, written
/// as the hardware does. `more` appends the next of them, at least one.
///
/// # Errors
///
/// Why it may not run.
pub fn check(
    length: usize,
    address: u64,
    mut more: impl FnMut(&mut Vec<u32>) -> bool,
) -> Result<Checked, Refusal> {
    const REGISTER: u32 = 0x7f_fffc;
    let mut words = Vec::new();
    // Where commands begin, a bit each.
    let mut begun: Vec<u64> = Vec::new();
    let mut at = 0;
    loop {
        let mut need = |words: &mut Vec<u32>, count: usize| {
            if count > length {
                return Err(Refusal::Broken);
            }
            while words.len() < count {
                let had = words.len();
                if !more(words) || words.len() == had {
                    return Err(Refusal::Unreadable);
                }
            }
            Ok(())
        };
        need(&mut words, at + 1)?;
        let head = words[at];
        if head == END {
            words.truncate(at + 1);
            return Ok(Checked { words, back: None });
        }
        let (long, registers) = command(head).ok_or(Refusal::Broken)?;
        let said = |bits: u32| (head & ((1 << bits) - 1)) as usize + 2;
        let long = match long {
            Length::One => 1,
            Length::Bits(n) => said(n),
            Length::Only(n) if said(8) == n as usize => said(8),
            Length::Only(_) => return Err(Refusal::Broken),
        };
        need(&mut words, at + long)?;
        let rest = &words[at + 1..at + long];
        let used = registers.map(|every| rest.iter().step_by(every));
        if used.is_some_and(|mut all| !all.all(|r| may_use(r & REGISTER))) {
            return Err(Refusal::Forbidden);
        }
        if begun.len() <= at / 64 {
            begun.resize(at / 64 + 1, 0);
        }
        begun[at / 64] |= 1 << (at % 64);
        if head >> 23 == JUMP >> 23 {
            if head != JUMP {
                return Err(Refusal::Forbidden);
            }
            // Only to where it has been, for the rest was not looked at.
            let to = u64::from(rest[0]) | u64::from(rest[1]) << 32;
            let to = usize::try_from(to.wrapping_sub(address) / 4);
            let to = to.ok().filter(|to| *to <= at).ok_or(Refusal::Broken)?;
            if begun[to / 64] & 1 << (to % 64) == 0 {
                return Err(Refusal::Broken);
            }
            words.truncate(at + long);
            let back = Some((at + 1, to));
            return Ok(Checked { words, back });
        }
        at += long;
    }
}

impl Checked {
    /// The room it takes.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.words.len() * 4
    }

    /// Its words, for a copy at `address`, written as the hardware does.
    #[must_use]
    pub fn settle(mut self, address: u64) -> Vec<u32> {
        if let Some((at, to)) = self.back {
            let to = address + 4 * to as u64;
            self.words[at] = (to & 0xffff_ffff) as u32;
            self.words[at + 1] = (to >> 32) as u32;
        }
        self.words
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, reason = "words of made-up batches")]
mod tests {
    use super::*;

    const AT: u64 = 0xffff_8000_0001_0000;
    const NUMBER: u32 = 0x2_2600;
    /// Which way the ring of the engine goes: nobody's business.
    const OTHER: u32 = 0x2_209c;

    const fn mi(op: u32, low: u32) -> u32 {
        op << 23 | low
    }

    fn try_all(batch: &[u32]) -> Result<Checked, Refusal> {
        // By threes, as if pages ended there.
        let mut left = batch.chunks(3);
        check(batch.len(), AT, |to| {
            left.next().is_some_and(|c| {
                to.extend(c);
                true
            })
        })
    }

    #[test]
    fn a_copy_runs_up_to_its_end() {
        let copy = 2 << 29 | 0x53 << 22 | 8;
        let mut batch = [copy, 1, 2, 3, 4, 5, 6, 7, 8, 9, mi(0x26, 3), 0, 0, 0, 0].to_vec();
        batch.extend([END, 0xffff_ffff, 0xffff_ffff]);
        let c = try_all(&batch).unwrap();
        assert_eq!(c.bytes(), 64);
        assert_eq!(c.settle(0), batch[..16]);
        assert_eq!(try_all(&batch[..15]), Err(Refusal::Broken));
        assert_eq!(try_all(&batch[..12]), Err(Refusal::Broken));
    }

    #[test]
    fn registers_of_ones_own_alone() {
        let load = |r: &[u32]| {
            let mut b = [mi(0x22, 2 * r.len() as u32 - 1)].to_vec();
            r.iter().for_each(|r| b.extend([*r, 7]));
            b.push(END);
            try_all(&b).map(|_| ())
        };
        assert_eq!(load(&[NUMBER]), Ok(()));
        assert_eq!(load(&[NUMBER, NUMBER + 0x7c, 0x2_2200]), Ok(()));
        for bad in [OTHER, NUMBER + 0x80, 0x2_2030, 0x6_1200, 0] {
            assert_eq!(load(&[NUMBER, bad]), Err(Refusal::Forbidden), "{bad:x}");
        }
        for op in [0x24, 0x29] {
            let b = |r| [mi(op, 2), r, 0x1000, 0, END];
            assert!(try_all(&b(NUMBER)).is_ok());
            assert_eq!(try_all(&b(OTHER)), Err(Refusal::Forbidden));
        }
        let b = |from, to| [mi(0x2a, 1), from, to, END];
        assert!(try_all(&b(NUMBER, NUMBER + 4)).is_ok());
        assert_eq!(try_all(&b(OTHER, NUMBER)), Err(Refusal::Forbidden));
        assert_eq!(try_all(&b(NUMBER, OTHER)), Err(Refusal::Forbidden));
    }

    #[test]
    fn nothing_hides_behind_an_odd_length() {
        let hidden = [mi(0x22, 1), OTHER, 7, END];
        let after = |head| {
            let mut b = [head].to_vec();
            b.extend(hidden);
            try_all(&b).map(|_| ())
        };
        for op in 0..0x10 {
            if op != 0x0a {
                assert!(after(mi(op, 1)).is_err(), "{op:x}");
            }
        }
        // Where it could be longer than the engine takes it for.
        assert_eq!(after(mi(0x29, 4)), Err(Refusal::Broken));
        assert_eq!(after(mi(0x31, 0x104)), Err(Refusal::Broken));
        assert_eq!(after(mi(0x18, 0)), Err(Refusal::Broken));
        // Another engine's.
        assert_eq!(after(3 << 29), Err(Refusal::Broken));
    }

    #[test]
    fn jumps_back_only() {
        let jump = |head, to: u64| {
            let to = AT.wrapping_add(to);
            let b = [mi(0x22, 1), NUMBER, 7, head, to as u32, (to >> 32) as u32];
            try_all(&b)
        };
        let there = jump(JUMP, 0).unwrap().settle(0x1_2345_0000);
        assert_eq!(there[4..], [0x2345_0000, 1]);
        let itself = jump(JUMP, 12).unwrap().settle(0x1000);
        assert_eq!(itself[4..], [0x100c, 0]);
        // Into the middle of a command, past what was looked at, before it.
        for to in [4, 8, 16, 24, 1 << 40, 4u64.wrapping_neg()] {
            assert_eq!(jump(JUMP, to), Err(Refusal::Broken), "{to:x}");
        }
        // Into the global space, or to come back.
        for head in [JUMP & !(1 << 8), JUMP | 1 << 22] {
            assert_eq!(jump(head, 0), Err(Refusal::Forbidden));
        }
    }

    /// What the engine would do, by its own idea of lengths: no register is
    /// touched but those a program may have.
    #[test]
    fn whatever_the_batch() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as u32
        };
        let mut ran = 0;
        for _ in 0..200_000 {
            let mut b = Vec::new();
            for _ in 0..next() % 12 {
                b.push(match next() % 6 {
                    0 => mi(next() % 0x40, next() % 5),
                    1 => [NUMBER, OTHER][next() as usize % 2],
                    2 => 2 << 29 | (next() % 4),
                    3 => next(),
                    4 => mi(0x22, 1),
                    _ => 0,
                });
            }
            b.push(END);
            let Ok(c) = try_all(&b) else { continue };
            ran += 1;
            let w = c.settle(0);
            let mut at = 0;
            while w[at] != END && w[at] >> 23 != 0x31 {
                let (head, op) = (w[at], w[at] >> 23);
                let long = match op {
                    0..0x10 => 1,
                    0x12 | 0x13 | 0x26 => (head & 0x3f) + 2,
                    0x20 | 0x23 => (head & 0x3ff) + 2,
                    _ => (head & 0xff) + 2,
                } as usize;
                let named: &[usize] = match op {
                    0x22 => &(1..long).step_by(2).collect::<Vec<_>>(),
                    0x24 | 0x29 => &[1],
                    0x2a => &[1, 2],
                    _ => &[],
                };
                assert!(named.iter().all(|n| may_use(w[at + n] & 0x7f_fffc)));
                at += long;
            }
        }
        assert!(ran > 10_000, "{ran}");
    }
}
