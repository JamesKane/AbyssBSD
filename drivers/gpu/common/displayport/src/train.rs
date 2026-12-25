// SPDX-License-Identifier: MIT
// Copyright (c) 2008-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Link training (`intel_dp_link_training.c`; VESA DisplayPort 1.4, 3.5.1.2):
//! the transmitter sends patterns, and the sink says what it makes of them and
//! how it wants the wires driven.

use crate::aux::{Aux, Channel};
use crate::dpcd::{self, Caps, Drive, Rate};
use crate::link::{Limits, Link, pick_link};

/// What the transmitter sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// For the clock.
    One,
    /// For the lanes: the better the higher.
    Two,
    Three,
    /// The picture.
    Normal,
}

/// The transmitter's side.
pub trait Source {
    /// The side channel's failure is the sink's; this is the transmitter's.
    type Error;

    /// Gives the wires the clock and lanes of `link`, sending
    /// [`Pattern::One`] with the least drive.
    ///
    /// # Errors
    ///
    /// The transmitter's own.
    fn start(&self, link: Link, enhanced_framing: bool) -> Result<(), Self::Error>;
    fn send(&self, pattern: Pattern);
    /// Drives every lane so.
    fn drive(&self, drive: Drive);
    /// Whether it can send [`Pattern::Three`].
    const THREE: bool;
    /// The strongest swing it has.
    const MOST_SWING: u8;
    /// Its clock may be spread, which a sink that can take it is told.
    const SPREAD: bool = false;
}

/// Why there is no link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error<E> {
    Source(E),
    /// The sink does not answer.
    Sink(crate::aux::Error),
    /// The sink never found the clock, at any rate that carries the mode.
    Clock,
    /// It never told the lanes apart.
    Lanes,
}

/// What a sink asks for, within what it may ask for and the source has.
fn wanted(status: &[u8; 6], lanes: u8, most_swing: u8) -> Drive {
    let adjust = [status[4], status[5]];
    let mut d = Drive::default();
    for lane in 0..usize::from(lanes) {
        let r = dpcd::adjust_request(&adjust, lane);
        d.swing = d.swing.max(r.swing);
        d.emphasis = d.emphasis.max(r.emphasis);
    }
    // The two together have a limit.
    d.swing = d.swing.min(3 - d.emphasis).min(most_swing);
    d
}

/// `drive` as the sink is told of it, with what cannot go higher marked.
fn told(drive: Drive, most_swing: u8) -> u8 {
    const MOST_SWING: u8 = 1 << 2;
    const MOST_EMPHASIS: u8 = 1 << 5;
    let mut b = drive.swing | drive.emphasis << 3;
    if drive.swing >= most_swing {
        b |= MOST_SWING;
    }
    if drive.emphasis >= 3 {
        b |= MOST_EMPHASIS;
    }
    b
}

/// Whether the clock is found, and whether the lanes are told apart and in
/// step too.
fn state(status: &[u8; 6], lanes: u8) -> (bool, bool) {
    let lane = |i| dpcd::lane_status(&[status[0], status[1]], i);
    let all = 0..usize::from(lanes);
    let clock = all.clone().all(|i| lane(i).cr_done);
    let apart = all.into_iter().all(|i| {
        let l = lane(i);
        l.eq_done && l.symbol_locked
    });
    (clock, clock && apart && status[2] & 1 != 0)
}

/// Whether the sink still has the link it was trained to; `None` if it does
/// not say.
pub fn holds<C: Channel>(aux: &Aux<'_, C>, lanes: u8) -> Option<bool> {
    let mut status = [0; 6];
    aux.read(dpcd::LANE0_1_STATUS, &mut status).ok()?;
    Some(state(&status, lanes).1)
}

/// Wakes the sink, or sends it to sleep.
///
/// # Errors
///
/// [`crate::aux::Error`] if it does not answer.
pub fn wake<C: Channel>(aux: &Aux<'_, C>, on: bool) -> Result<(), crate::aux::Error> {
    const AWAKE: u8 = 1;
    const ASLEEP: u8 = 2;
    if !on {
        return aux.write(dpcd::SET_POWER, &[ASLEEP]);
    }
    // One that sleeps may miss the first.
    let mut last = Ok(());
    for _ in 0..3 {
        last = aux.write(dpcd::SET_POWER, &[AWAKE]);
        if last.is_ok() {
            break;
        }
        aux.0.pause_us(1000);
    }
    last
}

/// Trains a link that carries `pixel_khz` at `bits` per pixel, the best
/// choice first and then what else will do, and leaves it sending the
/// picture.
///
/// # Errors
///
/// [`Error`]: the last choice's.
pub fn train<S: Source, C: Channel>(
    source: &S,
    aux: &Aux<'_, C>,
    caps: &Caps,
    limits: Limits,
    pixel_khz: u32,
    bits: u32,
) -> Result<Link, Error<S::Error>> {
    let mut limits = limits;
    let mut last = Error::Clock;
    while let Some(link) = pick_link(pixel_khz, bits * 2, limits) {
        // Once more at the same: some need it after they wake.
        for _ in 0..2 {
            match once(source, aux, caps, link) {
                Ok(()) => return Ok(link),
                Err(e @ Error::Source(_)) => return Err(e),
                Err(e) => last = e,
            }
        }
        // Fewer lanes, faster, may do what these did not.
        let next = |max_rate: Rate, max_lanes| Limits {
            max_rate,
            max_lanes,
        };
        limits = match link.rate.lower() {
            Some(lower)
                if pick_link(pixel_khz, bits * 2, next(lower, limits.max_lanes)).is_some() =>
            {
                next(lower, limits.max_lanes)
            }
            _ if link.lanes > 1 => next(limits.max_rate, link.lanes / 2),
            _ => break,
        };
    }
    Err(last)
}

fn once<S: Source, C: Channel>(
    source: &S,
    aux: &Aux<'_, C>,
    caps: &Caps,
    link: Link,
) -> Result<(), Error<S::Error>> {
    /// The sink is not to unscramble these patterns.
    const UNSCRAMBLED: u8 = 1 << 5;
    /// The standard's since 1.4; every sink gets by with it, for five tries at
    /// one swing are its limit too.
    const CLOCK_TRIES: u32 = 80;
    const LANE_TRIES: u32 = 5;
    source
        .start(link, caps.enhanced_framing)
        .map_err(Error::Source)?;
    let framing = if caps.enhanced_framing {
        dpcd::ENHANCED_FRAMING
    } else {
        0
    };
    const SPREAD_HALF_PERCENT: u8 = 1 << 4;
    let spread = if S::SPREAD && caps.downspread {
        SPREAD_HALF_PERCENT
    } else {
        0
    };
    // And the coding, 8b/10b.
    aux.write(dpcd::DOWNSPREAD_CTRL, &[spread, 1])
        .map_err(Error::Sink)?;
    aux.write(dpcd::LINK_BW_SET, &[link.rate.code(), link.lanes | framing])
        .map_err(Error::Sink)?;

    let lanes = usize::from(link.lanes);
    let status = || {
        let mut s = [0; 6];
        aux.read(dpcd::LANE0_1_STATUS, &mut s)
            .map_err(Error::Sink)?;
        Ok(s)
    };
    // The pattern and each lane's drive, in one message.
    let begin = |pattern: u8, drive: Drive| {
        let mut b = [told(drive, S::MOST_SWING); 5];
        b[0] = pattern | UNSCRAMBLED;
        aux.write(dpcd::TRAINING_PATTERN_SET, &b[..=lanes])
            .map_err(Error::Sink)
    };
    let change = |drive: Drive| {
        source.drive(drive);
        let b = [told(drive, S::MOST_SWING); 4];
        aux.write(dpcd::TRAINING_LANE0_SET, &b[..lanes])
            .map_err(Error::Sink)
    };

    let result = (|| {
        let mut drive = Drive::default();
        source.drive(drive);
        begin(1, drive)?;
        let (mut same, mut found) = (1, false);
        for _ in 0..CLOCK_TRIES {
            aux.0.pause_us(caps.cr_wait_us());
            let s = status()?;
            found = state(&s, link.lanes).0;
            if found || same == 5 || drive.swing >= S::MOST_SWING {
                break;
            }
            let new = wanted(&s, link.lanes, S::MOST_SWING);
            same = if new == drive { same + 1 } else { 1 };
            drive = new;
            change(drive)?;
        }
        if !found {
            return Err(Error::Clock);
        }

        let (pattern, code) = if S::THREE && caps.tps3 {
            (Pattern::Three, 3)
        } else {
            (Pattern::Two, 2)
        };
        source.send(pattern);
        begin(code, drive)?;
        for _ in 0..LANE_TRIES {
            aux.0.pause_us(caps.eq_wait_us());
            let s = status()?;
            match state(&s, link.lanes) {
                (_, true) => return Ok(()),
                (false, _) => return Err(Error::Clock),
                _ => {}
            }
            drive = wanted(&s, link.lanes, S::MOST_SWING);
            change(drive)?;
        }
        Err(Error::Lanes)
    })();
    // The end of it, whatever came of it.
    let end = aux
        .write(dpcd::TRAINING_PATTERN_SET, &[0])
        .map_err(Error::Sink);
    source.send(Pattern::Normal);
    result.and(end)
}
