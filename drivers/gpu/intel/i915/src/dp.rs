// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! A port as a DisplayPort transmitter (`intel_dp_aux.c`, `intel_ddi.c`): its
//! side channel, and its part in link training. The clock and the pipe are
//! [`crate::modeset`]'s.

use displayport::aux::{Aux, Channel, Error as AuxError, LONGEST};
use displayport::dpcd::{Caps, Drive, Rate};
use displayport::link::{Limits, Link};
use displayport::train::{self, Pattern, Source};

use crate::modeset::{self, Error, Transmitter};
use crate::vbt::Port;
use crate::{Registers, Write, regs};

/// The most lanes a port has. A and E share four, and who has them is the
/// board's choice; two are safe.
#[must_use]
pub const fn most_lanes(port: Port) -> u8 {
    match port {
        Port::A | Port::E => 2,
        _ => 4,
    }
}

/// A port's side channel.
#[allow(missing_debug_implementations)]
pub struct Side<'a, W> {
    pub registers: &'a W,
    /// The port whose channel it is, which need not be the one that sends.
    pub channel: Port,
    pub pause_us: &'a dyn Fn(u32),
}

impl<W: Registers + Write> Channel for Side<'_, W> {
    fn exchange(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        const BUSY: u32 = 1 << 31;
        const DONE: u32 = 1 << 30;
        const TIMED_OUT: u32 = 1 << 28;
        /// 1.6 ms.
        const LONGEST_WAIT: u32 = 3 << 26;
        const GARBLED: u32 = 1 << 25;
        /// 18 pulses for a fast wake and 32 for the rest, less one each.
        const PULSES: u32 = 17 << 5 | 31;
        /// The standard says three at least.
        const TRIES: u32 = 5;
        let r = self.registers;
        let control = regs::AUX_CTL_A + self.channel.index() * 0x100;
        let data = |n: usize| control + 4 + u32::try_from(n).unwrap_or(0) * 4;
        // Up to `ms` for the channel to be free.
        let free = |ms: u32| {
            for _ in 0..ms * 10 {
                match r.read(control) {
                    Some(v) if v & BUSY == 0 => return Some(v),
                    Some(u32::MAX) | None => return None,
                    _ => (self.pause_us)(100),
                }
            }
            None
        };
        free(3).ok_or(AuxError::Channel)?;
        let size = u32::try_from(message.len()).map_err(|_| AuxError::Channel)?;
        for _ in 0..TRIES {
            for (n, part) in message.chunks(4).enumerate() {
                let mut word = [0; 4];
                word[..part.len()].copy_from_slice(part);
                r.write(data(n), u32::from_be_bytes(word));
            }
            let clear = DONE | TIMED_OUT | GARBLED;
            r.write(control, BUSY | clear | LONGEST_WAIT | size << 20 | PULSES);
            let status = free(10).ok_or(AuxError::Channel)?;
            r.write(control, status | clear);
            if status & TIMED_OUT != 0 {
                continue;
            }
            if status & GARBLED != 0 {
                (self.pause_us)(400);
                continue;
            }
            let got = (status >> 20) as usize & 0x1f;
            if status & DONE == 0 || !(1..=LONGEST).contains(&got) {
                continue;
            }
            for (n, part) in answer[..got].chunks_mut(4).enumerate() {
                let word = r.read(data(n)).ok_or(AuxError::Channel)?.to_be_bytes();
                part.copy_from_slice(&word[..part.len()]);
            }
            return Ok(got);
        }
        Err(AuxError::NoAnswer)
    }

    fn pause_us(&self, us: u32) {
        (self.pause_us)(us);
    }
}

/// What is known of the sink a mode goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sink {
    /// Whose side channel reaches it.
    pub channel: Port,
    pub caps: Caps,
    /// The fastest link the board takes.
    pub fastest: Rate,
}

impl Sink {
    #[must_use]
    pub fn limits(&self, port: Port) -> Limits {
        // This generation goes no faster.
        let rate = self.fastest.min(Rate::Hbr2);
        Limits::of(&self.caps, rate, 4, most_lanes(port))
    }
}

/// Wakes the sink, or sends it to sleep; one that does not answer needs
/// neither.
pub fn wake(w: &(impl Registers + Write), sink: &Sink, on: bool, pause_us: &dyn Fn(u32)) {
    let side = Side {
        registers: w,
        channel: sink.channel,
        pause_us,
    };
    let _ = train::wake(&Aux(&side), on);
}

/// The transmitter's settings by swing and pre-emphasis (`_kbl_trans_dp`),
/// each with the boost it wants.
const LEVELS: [(u32, u32, u8); 9] = [
    (0x0000_2016, 0xa0, 0),
    (0x0000_5012, 0x9b, 0),
    (0x0000_7011, 0x88, 0),
    (0x8000_9010, 0xc0, 1),
    (0x0000_2016, 0x9b, 0),
    (0x0000_5012, 0x88, 0),
    (0x8000_7011, 0xc0, 1),
    (0x0000_2016, 0x97, 0),
    (0x8000_5012, 0xc0, 1),
];

fn level(drive: Drive) -> usize {
    let first = match drive.swing {
        0 => 0,
        1 => 4,
        _ => 7,
    };
    (first + usize::from(drive.emphasis)).min(LEVELS.len() - 1)
}

/// The transport's control: what a port sends.
const fn transport(port: Port) -> u32 {
    regs::DP_TP_CTL_A + port.index() * 0x100
}

const ENABLE: u32 = 1 << 31;
const PATTERN: u32 = 7 << 8;
const ENHANCED: u32 = 1 << 18;
/// The buffer's lanes, less one, and its level.
const WIDTH: u32 = 7 << 1;
const LEVEL: u32 = 0xf << 24;

struct Training<'a, W> {
    w: &'a W,
    to: Transmitter,
    pll: u32,
    pause_us: &'a dyn Fn(u32),
}

impl<W: Registers + Write> Source for Training<'_, W> {
    type Error = Error;
    const THREE: bool = true;
    const MOST_SWING: u8 = 2;

    fn start(&self, link: Link, enhanced_framing: bool) -> Result<(), Error> {
        let (w, port, pause) = (self.w, self.to.port, self.pause_us);
        stop(w, port, pause);
        modeset::stop_clocks(w, port, Some(self.pll));
        let rate = match link.rate {
            Rate::Rbr => 2,
            Rate::Hbr => 1,
            Rate::Hbr2 => 0,
            Rate::Hbr3 => return Err(Error::Clock),
        };
        modeset::start_pll(w, self.pll, modeset::Output::Link(rate), pause)?;
        modeset::start_port_clock(w, port, self.pll, pause)?;
        let boosted = if self.to.boost.is_some() { ENABLE } else { 0 };
        let levels = regs::SIGNAL_LEVELS_A + port.index() * regs::LEVELS_STRIDE;
        for ((first, second, _), at) in LEVELS.iter().zip((levels..).step_by(8)) {
            w.write(at, first | boosted);
            w.write(at + 4, *second);
        }

        let framing = if enhanced_framing { ENHANCED } else { 0 };
        w.write(transport(port), ENABLE | framing);
        let _ = w.read(transport(port));
        // What firmware says of the lanes' order stays.
        let lanes = u32::from(link.lanes - 1) << 1;
        let buffer = modeset::buffer(port);
        modeset::change(w, buffer, WIDTH | LEVEL, ENABLE | lanes).ok_or(Error::Gone)?;
        let _ = w.read(buffer);
        // It tells nothing of when it is on.
        pause(600);
        Ok(())
    }

    fn send(&self, pattern: Pattern) {
        let code = match pattern {
            Pattern::One => 0,
            Pattern::Two => 1,
            Pattern::Three => 4,
            Pattern::Normal => 3,
        };
        let _ = modeset::change(self.w, transport(self.to.port), PATTERN, code << 8);
    }

    fn drive(&self, drive: Drive) {
        let level = level(drive);
        let _ = modeset::boost(
            self.w,
            self.to.port,
            self.to.boost.unwrap_or(LEVELS[level].2),
        );
        let buffer = modeset::buffer(self.to.port);
        let _ = modeset::change(
            self.w,
            buffer,
            LEVEL,
            u32::try_from(level).unwrap_or(0) << 24,
        );
        let _ = self.w.read(buffer);
    }
}

/// Trains a link from `to` to `sink` that carries `pixel_khz`, over PLL `pll`,
/// which is off. The port sends then, and waits for the pipe.
pub(crate) fn connect(
    w: &(impl Registers + Write),
    to: Transmitter,
    sink: &Sink,
    pll: u32,
    pixel_khz: u32,
    pause_us: &dyn Fn(u32),
) -> Result<Link, Error> {
    let side = Side {
        registers: w,
        channel: sink.channel,
        pause_us,
    };
    let source = Training {
        w,
        to,
        pll,
        pause_us,
    };
    let aux = Aux(&side);
    train::wake(&aux, true).map_err(|_| Error::NoSink)?;
    let limits = sink.limits(to.port);
    train::train(&source, &aux, &sink.caps, limits, pixel_khz, 24).map_err(|e| {
        stop(w, to.port, pause_us);
        match e {
            train::Error::Source(e) => e,
            train::Error::Sink(_) => Error::NoSink,
            train::Error::Clock | train::Error::Lanes => Error::NotTrained,
        }
    })
}

/// Stops what `port` sends (`disable_ddi_buf`).
pub(crate) fn stop(w: &(impl Registers + Write), port: Port, pause_us: &dyn Fn(u32)) {
    modeset::stop_buffer(w, port, pause_us, || {
        let _ = modeset::change(w, transport(port), ENABLE, 0);
        let _ = w.read(transport(port));
    });
}

/// Whether the sink still has the link; `None` if it does not say, or the port
/// sends no picture.
#[must_use]
pub fn holds(
    w: &(impl Registers + Write),
    port: Port,
    sink: &Sink,
    pause_us: &dyn Fn(u32),
) -> Option<bool> {
    let buffer = w.read(modeset::buffer(port)).filter(|b| b & ENABLE != 0)?;
    let lanes = u8::try_from((buffer & WIDTH) >> 1).ok()? + 1;
    let side = Side {
        registers: w,
        channel: sink.channel,
        pause_us,
    };
    train::holds(&Aux(&side), lanes)
}

/// How a link's clock and the picture's relate, as four registers: the data's
/// ratio with the size of a transfer unit, and the clocks'
/// (`intel_link_compute_m_n`).
pub(crate) fn ratios(pixel_khz: u32, link: Link) -> [(u32, u32); 4] {
    const UNIT: u32 = 63 << 25;
    const MOST: u64 = 0xff_ffff;
    let ratio = |m: u64, n: u64, over: u64| {
        let (mut m, mut n) = (m * over / n, over);
        while m > MOST || n > MOST {
            (m, n) = (m >> 1, n >> 1);
        }
        let whole = |v| u32::try_from(v).unwrap_or(u32::MAX);
        (whole(m), whole(n))
    };
    let (pixel, link_khz) = (u64::from(pixel_khz), u64::from(link.rate.khz()));
    let data = ratio(pixel * 3, link_khz * u64::from(link.lanes), 0x800_0000);
    let clock = ratio(pixel, link_khz, 0x8_0000);
    [
        (regs::transcoder::DATA_M, UNIT | data.0),
        (regs::transcoder::DATA_N, data.1),
        (regs::transcoder::LINK_M, clock.0),
        (regs::transcoder::LINK_N, clock.1),
    ]
}

#[cfg(test)]
#[path = "dp_tests.rs"]
mod tests;
