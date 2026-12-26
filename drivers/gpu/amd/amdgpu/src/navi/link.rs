// SPDX-License-Identifier: MIT
// Copyright 2012-15 Advanced Micro Devices, Inc.
// Copyright 2020 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! A `DisplayPort` output of display core next 3.0: its side channel
//! (`dce_aux.c`), its transmitter and training patterns
//! (`dcn10_link_encoder.c`, `dcn30_dio_link_encoder.c`), and the stream of
//! pixels sent on it (`dcn10_stream_encoder.c`, `dcn20_stream_encoder.c`).
//!
//! The wires themselves are the display microcontroller's: they are turned
//! on, driven and turned off by commands to it. The rest is registers. The
//! stream encoder used is the one with the link encoder's number.

use core::cell::Cell;

use displayport::aux::{Channel, Error as AuxError, LONGEST};
use displayport::dpcd::Drive;
use displayport::link::Link;
use displayport::train::{Pattern, Source};
use kms_check::Mode;

use super::outputs::Output;
use super::sound::Sound;
use crate::rdna2::dmcub::{self, Action};
use crate::rdna2::hpd;
use crate::regs::Window;
use crate::sound::Sink;

/// From one encoder's registers to the next's, and one side channel's.
const ENCODER_STRIDE: usize = 0x400;
const CHANNEL_STRIDE: usize = 0x70;
const PAD_STRIDE: usize = 0x10;

/// `DC_GPIO_DDC1_MASK`: bit 16 gives the pads to the side channel.
const PADS: usize = 0x1_7640;
const PADS_CHANNEL: u32 = 1 << 16;

/// The first side channel's registers.
mod channel {
    pub(super) const CONTROL: usize = 0x1_5040;
    pub(super) const SOFTWARE_CONTROL: usize = 0x1_5044;
    pub(super) const ARBITRATION: usize = 0x1_5048;
    pub(super) const INTERRUPT: usize = 0x1_504c;
    pub(super) const STATUS: usize = 0x1_5050;
    pub(super) const DATA: usize = 0x1_5058;
    pub(super) const SEND: usize = 0x1_5064;
    pub(super) const RECEIVE: usize = 0x1_5068;
}

/// The first encoder's registers.
mod encoder {
    pub(super) const FRONT: usize = 0x1_552c;
    pub(super) const BACK: usize = 0x1_55c0;
    pub(super) const BACK_ENABLE: usize = 0x1_55c4;
    pub(super) const CONTROL_BITS: usize = 0x1_5678;
    pub(super) const LINK: usize = 0x1_5720;
    pub(super) const PIXEL_FORMAT: usize = 0x1_5724;
    pub(super) const COLORIMETRY: usize = 0x1_5728;
    pub(super) const LANES: usize = 0x1_572c;
    pub(super) const STREAM: usize = 0x1_5730;
    pub(super) const FIFO: usize = 0x1_5734;
    pub(super) const MISCELLANEOUS: usize = 0x1_5738;
    pub(super) const PANEL: usize = 0x1_573c;
    pub(super) const RATIO: usize = 0x1_5740;
    pub(super) const RATIO_N: usize = 0x1_5744;
    pub(super) const RATIO_M: usize = 0x1_5748;
    pub(super) const FRAMING: usize = 0x1_574c;
    pub(super) const PHY: usize = 0x1_575c;
    pub(super) const PATTERN: usize = 0x1_5760;
    pub(super) const RANDOM: usize = 0x1_5774;
    pub(super) const SCRAMBLER: usize = 0x1_5778;
    pub(super) const SPLITTING: usize = 0x1_57c0;
    /// Four registers.
    pub(super) const TIMING: usize = 0x1_5830;
}

/// What [`Wire`] needs that is not a register.
#[allow(missing_debug_implementations, reason = "it holds functions")]
pub struct Hands<'a> {
    /// Has the display microcontroller run a command; whether it took it.
    pub command: &'a dyn Fn(&[u8]) -> bool,
    pub pause_us: &'a dyn Fn(u32),
}

/// An output's registers and transmitter.
#[allow(missing_debug_implementations, reason = "it holds a register window")]
pub struct Wire<'a, W: Window + ?Sized> {
    registers: &'a W,
    output: Output,
    hands: Hands<'a>,
    /// The link last asked for: a change of drive names its clock and lanes.
    link: Cell<(u32, u8)>,
    /// The front and back ends' registers as [`Wire::describe`] left them.
    connection: Cell<Option<(u32, u32)>>,
    /// A command that was not taken, in what cannot say so.
    failed: Cell<bool>,
}

/// The display microcontroller did not take a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotTaken;

impl<'a, W: Window + ?Sized> Wire<'a, W> {
    pub const fn new(registers: &'a W, output: Output, hands: Hands<'a>) -> Self {
        Self {
            registers,
            output,
            hands,
            link: Cell::new((0, 4)),
            connection: Cell::new(None),
            failed: Cell::new(false),
        }
    }

    fn encoder(&self, register: usize) -> usize {
        register + ENCODER_STRIDE * usize::from(self.output.block)
    }

    fn channel(&self, register: usize) -> usize {
        register + CHANNEL_STRIDE * usize::from(self.output.channel)
    }

    /// Replaces the bits of `mask` in one of the encoder's registers.
    fn change(&self, register: usize, mask: u32, value: u32) {
        let at = self.encoder(register);
        let old = self.registers.read32(at);
        self.registers.write32(at, old & !mask | value);
    }

    fn put(&self, register: usize, value: u32) {
        self.registers.write32(self.encoder(register), value);
    }

    fn get(&self, register: usize) -> u32 {
        self.registers.read32(self.encoder(register))
    }

    /// Whether a monitor is plugged in.
    pub fn plugged(&self) -> bool {
        hpd::sensed(
            self.registers
                .read32(hpd::int_status(self.output.pin.into())),
        )
    }

    /// Whether the wires are on.
    pub fn is_on(&self) -> bool {
        self.get(encoder::BACK_ENABLE) & 1 != 0
    }

    /// Whether pixels are being sent.
    pub fn is_streaming(&self) -> bool {
        self.get(encoder::STREAM) & 1 << 16 != 0
    }

    /// Whether every command was taken since this was last asked.
    pub fn were_taken(&self) -> bool {
        !self.failed.take()
    }

    fn transmit(&self, action: Action, drive: u8) -> Result<(), NotTaken> {
        let (khz, lanes) = self.link.get();
        let command = dmcub::transmitter(self.output.wires(), action, khz, lanes, drive);
        if (self.hands.command)(&command) {
            return Ok(());
        }
        self.failed.set(true);
        Err(NotTaken)
    }

    /// Sets the transmitter and the side channel up after a reset
    /// (`enc3_hw_init`). The wires are off after it.
    ///
    /// # Errors
    ///
    /// [`NotTaken`]; the side channel is set up nevertheless.
    pub fn initialise(&self) -> Result<(), NotTaken> {
        self.link.set((0, 4));
        let r = self.transmit(Action::Initialise, 0);
        self.set_channel_up();
        self.change(encoder::CONTROL_BITS, 1, 1);
        let plug = u32::from(self.output.pin) << 28;
        self.change(encoder::BACK, 7 << 28, plug);
        r
    }

    /// Sets the side channel up; nothing goes over it.
    pub fn set_channel_up(&self) {
        /// The reference's settings for the receiver and the sender.
        const RECEIVE: u32 = 0x103d_1110;
        const SEND: u32 = 0x2_1c7a;
        const WINDOW: u32 = 7 << 8;
        const PLUG_LINE: u32 = 7 << 20;
        const PERIODIC_READS: u32 = 1 << 8;
        let w = self.registers;
        let pads = PADS + PAD_STRIDE * usize::from(self.output.channel);
        w.write32(pads, w.read32(pads) | PADS_CHANNEL);
        w.write32(self.channel(channel::RECEIVE), RECEIVE & !WINDOW);
        w.write32(self.channel(channel::SEND), SEND);
        let control = self.channel(channel::CONTROL);
        let old = w.read32(control) & !(PLUG_LINE | PERIODIC_READS);
        w.write32(control, old | u32::from(self.output.pin) << 20);
    }

    /// Turns the wires off (`dcn10_link_encoder_disable_output`).
    ///
    /// # Errors
    ///
    /// [`NotTaken`].
    pub fn off(&self) -> Result<(), NotTaken> {
        if !self.is_on() {
            return Ok(());
        }
        self.link.set((0, 0));
        self.transmit(Action::Off, 0)?;
        self.put(encoder::PATTERN, 0);
        self.change(encoder::LINK, 1 << 4, 0);
        self.put(encoder::PANEL, 0);
        Ok(())
    }

    /// Has the wires show what timing generator `generator` counts, as
    /// `mode` with 8 bits a colour. Before the link is trained.
    pub fn describe(&self, mode: &Mode, generator: u32) {
        use abi::drm::{DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC};
        const FRONT_SOURCE: u32 = 7;
        const BACK_SOURCES: u32 = 0x7f << 8;
        const BACK_MODE: u32 = 7 << 16;
        const EIGHT_BITS: u32 = 1;
        /// The packet that describes colours elsewhere, and "luminance only".
        const COLOURS_ELSEWHERE: u32 = 0xc0;
        self.change(encoder::FRONT, FRONT_SOURCE, generator);
        // Its own front end alone; a mode of 0 is `DisplayPort`.
        let own = 1 << (8 + u32::from(self.output.block));
        self.change(encoder::BACK, BACK_SOURCES | BACK_MODE, own);
        let connection = (self.get(encoder::FRONT), self.get(encoder::BACK));
        self.connection.set(Some(connection));

        self.change(encoder::PIXEL_FORMAT, 7 << 24 | 7, EIGHT_BITS << 24);
        self.put(encoder::COLORIMETRY, EIGHT_BITS << 5 << 24);
        self.change(encoder::MISCELLANEOUS, COLOURS_ELSEWHERE, 0);
        let pair = |high: u16, low: u16| u32::from(high) << 16 | u32::from(low);
        // A sync's width, and in the top bit that it is negative.
        let sync = |start: u16, end: u16, negative: u32| {
            end.saturating_sub(start) & 0x7fff | u16::from(mode.flags & negative != 0) << 15
        };
        let timing = [
            pair(mode.htotal, mode.vtotal),
            pair(
                mode.htotal.saturating_sub(mode.hsync_start),
                mode.vtotal.saturating_sub(mode.vsync_start),
            ),
            pair(
                sync(mode.hsync_start, mode.hsync_end, DRM_MODE_FLAG_NHSYNC),
                sync(mode.vsync_start, mode.vsync_end, DRM_MODE_FLAG_NVSYNC),
            ),
            pair(mode.hdisplay, mode.vdisplay),
        ];
        for (register, value) in (encoder::TIMING..).step_by(4).zip(timing) {
            self.put(register, value);
        }
        self.change(encoder::SPLITTING, 1, 0);
    }

    fn sound(&self) -> Sound<'_, W> {
        Sound {
            registers: self.registers,
            encoder: self.output.block,
            pause_us: self.hands.pause_us,
        }
    }

    /// Has the monitor `sink` ready for sound, before pixels are sent. `false`
    /// if the board has none for it.
    pub fn prepare_sound(&self, sink: &Sink) -> bool {
        self.sound().prepare(sink)
    }

    /// Sends sound with the pixels, after [`Self::prepare_sound`], until they
    /// stop. Whether its clock runs.
    pub fn start_sound(&self) -> bool {
        self.sound().start()
    }

    /// Ends the sound alone.
    pub fn stop_sound(&self) {
        self.sound().stop();
    }

    pub fn is_sounding(&self) -> bool {
        self.sound().is_on()
    }

    /// The sound's registers, for a report.
    pub fn sound_state(&self) -> [(&'static str, u32); 11] {
        self.sound().state()
    }

    /// Stops sending pixels at the next vertical blanking
    /// (`enc1_stream_encoder_dp_blank`). The timing generator must run still.
    /// Whether they stopped. The sound ends first.
    pub fn stop_stream(&self) -> bool {
        const NEXT_BLANKING: u32 = 2 << 8;
        self.stop_sound();
        if self.get(encoder::STREAM) & 1 == 0 {
            return true;
        }
        self.change(encoder::STREAM, 3 << 8, NEXT_BLANKING);
        self.change(encoder::STREAM, 1, 0);
        let stopped = self.wait(|| !self.is_streaming());
        // Not before: it would never say that it stopped.
        self.change(encoder::FIFO, 1, 1);
        stopped
    }

    /// Sends `pixel_khz` on `link` (`enc2_stream_encoder_dp_unblank`): from
    /// the start of the next frame on. Whether the stream began.
    pub fn start_stream(&self, pixel_khz: u32, link: Link) -> bool {
        const MEASURE: u32 = 1 << 8;
        const MULTIPLIER: u32 = 3 << 10;
        const N: u32 = 0x8000;
        const WHOLE: u32 = 0xff_ffff;
        const START: u32 = 1 << 10;
        let m = u64::from(N) * u64::from(pixel_khz) / u64::from(link.rate.khz().max(1));
        // First values: it measures them itself after a while.
        self.change(encoder::RATIO, MEASURE, 0);
        self.change(encoder::RATIO_N, WHOLE, N);
        let m = u32::try_from(m).unwrap_or(WHOLE) & WHOLE;
        self.change(encoder::RATIO_M, WHOLE, m);
        self.change(encoder::RATIO, MEASURE | MULTIPLIER, MEASURE);

        // The stream is off before its buffers are emptied.
        self.change(encoder::STREAM, 1, 0);
        self.wait(|| !self.is_streaming());
        self.change(encoder::FRONT, START, START);
        (self.hands.pause_us)(1);
        self.change(encoder::FRONT, START, 0);
        self.change(encoder::FIFO, 1, 1);
        (self.hands.pause_us)(10);
        self.change(encoder::FIFO, 1, 0);
        // Some lines, for the encoder to fill.
        (self.hands.pause_us)(100);
        self.change(encoder::STREAM, 1, 1);
        self.wait(|| self.is_streaming())
    }

    /// Waits up to 100 ms, more than the longest frame.
    fn wait(&self, done: impl Fn() -> bool) -> bool {
        (0..1000).any(|_| {
            done() || {
                (self.hands.pause_us)(100);
                false
            }
        })
    }

    /// One message and its answer (`submit_channel_request`,
    /// `read_channel_reply`).
    fn send_once(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        const ENABLE: u32 = 1;
        const RESET: u32 = 1 << 4;
        const RESET_DONE: u32 = 1 << 5;
        const OWNER: u32 = 3 << 2;
        const OWNER_DRIVER: u32 = 1 << 2;
        const OWNER_FIRMWARE: u32 = 2 << 2;
        const REQUEST: u32 = 1 << 16;
        const RELEASE: u32 = 1 << 17;
        let w = self.registers;
        let at = |register| self.channel(register);
        let arbitration = at(channel::ARBITRATION);
        if w.read32(arbitration) & OWNER == OWNER_FIRMWARE {
            return Err(AuxError::Channel);
        }
        let control = w.read32(at(channel::CONTROL));
        if control & ENABLE == 0 {
            let settled = |want: u32| {
                (0..11).any(|_| {
                    (self.hands.pause_us)(1);
                    w.read32(at(channel::CONTROL)) & RESET_DONE == want
                })
            };
            w.write32(at(channel::CONTROL), control | ENABLE | RESET);
            settled(RESET_DONE);
            w.write32(at(channel::CONTROL), (control | ENABLE) & !RESET);
            settled(0);
        }
        w.write32(arbitration, w.read32(arbitration) | REQUEST);
        let r = if w.read32(arbitration) & OWNER == OWNER_DRIVER {
            self.transact(message, answer)
        } else {
            Err(AuxError::Channel)
        };
        w.write32(arbitration, w.read32(arbitration) & !REQUEST | RELEASE);
        r
    }

    /// [`Self::send_once`] with the channel ours.
    fn transact(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        const GO: u32 = 1;
        const DELAY_AND_LENGTH: u32 = 0xf << 4 | 0x1f << 16;
        const READ: u32 = 1;
        const INDEX: u32 = 0x1f << 16;
        const SET_INDEX: u32 = 1 << 31;
        const DONE: u32 = 1;
        const UNPLUGGED: u32 = 1 << 9;
        /// The time-out's states and flag; a bad stop; no edge; a bad level.
        const SPOILT: u32 = 0xf << 4 | 1 << 14 | 1 << 20 | 1 << 22 | 1 << 23;
        /// 2,400 microseconds, in steps of 10.
        const WAITS: u32 = 240;
        let w = self.registers;
        let at = |register| self.channel(register);
        let length = u32::try_from(message.len()).map_err(|_| AuxError::Channel)?;
        let done = |want: u32| {
            (0..WAITS).any(|_| {
                w.read32(at(channel::STATUS)) & DONE == want || {
                    (self.hands.pause_us)(10);
                    false
                }
            })
        };
        let interrupt = at(channel::INTERRUPT);
        w.write32(interrupt, w.read32(interrupt) | 1 << 1);
        done(0);
        let control = at(channel::SOFTWARE_CONTROL);
        let set = w.read32(control) & !(DELAY_AND_LENGTH | GO) | length << 16;
        w.write32(control, set);
        // The first byte names the place; the rest follow it.
        let kept = w.read32(at(channel::DATA)) & !(READ | INDEX | SET_INDEX | 0xff00);
        for (n, byte) in message.iter().enumerate() {
            let first = if n == 0 { SET_INDEX } else { 0 };
            w.write32(at(channel::DATA), kept | first | u32::from(*byte) << 8);
        }
        w.write32(control, set | GO);

        if !done(DONE) {
            return Err(AuxError::NoAnswer);
        }
        let status = w.read32(at(channel::STATUS));
        if status & UNPLUGGED != 0 {
            return Err(AuxError::Channel);
        }
        let count = usize::try_from(status >> 24 & 0x1f).unwrap_or(0);
        if status & SPOILT != 0 || count == 0 || count > LONGEST {
            return Err(AuxError::NoAnswer);
        }
        // In one write: one that does not say "read" would write a byte.
        w.write32(at(channel::DATA), kept | SET_INDEX | READ);
        for byte in &mut answer[..count] {
            *byte = w.read32(at(channel::DATA)).to_le_bytes()[1];
        }
        Ok(count)
    }
}

impl<W: Window + ?Sized> Channel for Wire<'_, W> {
    fn exchange(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        const TRIES: u32 = 8;
        const BETWEEN_US: u32 = 400;
        let mut last = Err(AuxError::NoAnswer);
        for _ in 0..TRIES {
            last = self.send_once(message, answer);
            match last {
                Err(AuxError::NoAnswer) => self.pause_us(BETWEEN_US),
                _ => break,
            }
        }
        last
    }

    fn pause_us(&self, us: u32) {
        (self.hands.pause_us)(us);
    }
}

impl<W: Window + ?Sized> Source for Wire<'_, W> {
    type Error = NotTaken;
    const THREE: bool = true;
    const MOST_SWING: u8 = 3;

    fn start(&self, link: Link, _: bool) -> Result<(), NotTaken> {
        const ADVANCE: u32 = 1 << 4;
        self.off()?;
        self.put(encoder::LANES, u32::from(link.lanes.saturating_sub(1) & 3));
        self.change(encoder::SCRAMBLER, ADVANCE, ADVANCE);
        self.link.set((link.rate.khz(), link.lanes));
        self.transmit(Action::On, 0)?;
        // The command takes the front end off its back end, on Raphael at
        // least: no signal comes out then.
        if let Some((front, back)) = self.connection.get() {
            self.put(encoder::FRONT, front);
            self.put(encoder::BACK, back);
        }
        self.send(Pattern::One);
        Ok(())
    }

    fn send(&self, pattern: Pattern) {
        const BYPASS: u32 = 1 << 16;
        const RANDOM: u32 = 1;
        const COMPLETE: u32 = 1 << 4;
        const COUNT: u32 = 0x3ff << 8;
        /// The idle pattern's interval, the frame's marks, and the framing.
        const INTERVAL: u32 = 0x3_ffff;
        const NO_MARKS: u32 = 1 << 24;
        const ENHANCED: u32 = 1 << 28;
        let number = match pattern {
            Pattern::One => 0,
            Pattern::Two => 1,
            Pattern::Three => 2,
            Pattern::Normal => {
                self.put(encoder::PANEL, 0);
                self.change(
                    encoder::FRAMING,
                    INTERVAL | NO_MARKS | ENHANCED,
                    0x2000 | ENHANCED,
                );
                self.change(encoder::SCRAMBLER, COUNT, 0x1ff << 8);
                self.change(encoder::LINK, COMPLETE, COMPLETE);
                self.change(encoder::PHY, BYPASS, 0);
                self.change(encoder::RANDOM, RANDOM, 0);
                return;
            }
        };
        self.put(encoder::PATTERN, number);
        self.change(encoder::LINK, COMPLETE, 0);
        self.change(encoder::PHY, BYPASS, 0);
        self.change(encoder::RANDOM, RANDOM, 0);
    }

    fn drive(&self, drive: Drive) {
        // A failure is kept: `Wire::were_taken`.
        let _ = self.transmit(Action::Drive, drive.swing | drive.emphasis << 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navi::outputs::Kind;
    use crate::navi::pipe::tests::firmwares;
    use core::cell::RefCell;
    use displayport::aux::Aux;
    use displayport::dpcd::{self, Caps, Rate};
    use displayport::link::Limits;
    use displayport::train::train;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// The board's output with the monitor.
    const MONITOR: Output = Output {
        kind: Kind::DisplayPort,
        connector: 0x13,
        block: 4,
        pin: 5,
        channel: 5,
        rate: Rate::Hbr3,
    };
    /// Its registers, by their names in the capture.
    const DIG4_DIG_FE_CNTL: usize = 0x1_652c;
    const DIG4_DIG_BE_CNTL: usize = 0x1_65c0;
    const DIG4_DIG_BE_EN_CNTL: usize = 0x1_65c4;
    const DP4_DP_LINK_CNTL: usize = 0x1_6720;
    const DP4_DP_VID_STREAM_CNTL: usize = 0x1_6730;
    const DP_AUX5: usize = 0x1_5270;

    /// The encoder, its side channel, and a monitor that is content with the
    /// drive `needs`.
    struct Card {
        registers: RefCell<BTreeMap<usize, u32>>,
        /// The side channel's buffer and the place in it.
        buffer: RefCell<([u8; 32], usize)>,
        sink: RefCell<BTreeMap<u32, u8>>,
        commands: RefCell<Vec<Vec<u8>>>,
        needs: u8,
        mute: bool,
    }

    impl Card {
        fn new() -> Self {
            let found = [
                (DIG4_DIG_FE_CNTL, 0x0100_0000),
                (DIG4_DIG_BE_CNTL, 0x5000_1000),
                (DIG4_DIG_BE_EN_CNTL, 0x101),
                (DP4_DP_LINK_CNTL, 0x110),
                (DP4_DP_VID_STREAM_CNTL, 0x0001_0201),
                (DP_AUX5, 0x0154_0101),
                // `HPD5_DC_HPD_INT_STATUS`.
                (0x1_4ff0, 0x12),
            ];
            let sink = [(0, 0x12), (1, 0x14), (2, 0xc4), (3, 1), (0xe, 0)];
            Self {
                registers: RefCell::new(found.into()),
                buffer: RefCell::new(([0; 32], 0)),
                sink: RefCell::new(sink.into()),
                commands: RefCell::default(),
                needs: 1,
                mute: false,
            }
        }

        fn get(&self, at: usize) -> u32 {
            self.registers.borrow().get(&at).copied().unwrap_or(0)
        }

        fn command(&self, bytes: &[u8]) -> bool {
            self.commands.borrow_mut().push(bytes.into());
            let on = match bytes[5] {
                1 => 1,
                0 | 7 => 0,
                _ => return true,
            };
            let mut r = self.registers.borrow_mut();
            r.insert(DIG4_DIG_BE_EN_CNTL, on | on << 8);
            // As Raphael's does.
            r.insert(DIG4_DIG_FE_CNTL, 0);
            *r.entry(DIG4_DIG_BE_CNTL).or_default() &= !0x7f00;
            true
        }

        /// The monitor's answer to the message in the buffer.
        fn answer(&self, length: usize) -> usize {
            let (buffer, _) = &mut *self.buffer.borrow_mut();
            let message = *buffer;
            let address = u32::from(message[0] & 0xf) << 16
                | u32::from(message[1]) << 8
                | u32::from(message[2]);
            let mut sink = self.sink.borrow_mut();
            let count = usize::from(message[3]) + 1;
            buffer[0] = 0;
            if message[0] >> 4 == 8 {
                assert_eq!(length, 4 + count);
                for (at, byte) in (address..).zip(&message[4..length]) {
                    sink.insert(at, *byte);
                }
                return 1;
            }
            assert_eq!((message[0] >> 4, length), (9, 4));
            let link = |at: u32| sink.get(&at).copied().unwrap_or(0);
            let pattern = link(dpcd::TRAINING_PATTERN_SET) & 3;
            let content = link(dpcd::TRAINING_LANE0_SET) & 3 >= self.needs;
            for (at, byte) in (address..).zip(&mut buffer[1..=count]) {
                *byte = match at {
                    0x202 | 0x203 if !content => 0,
                    0x202 | 0x203 if pattern == 1 => 0x11,
                    0x202 | 0x203 => 0x77,
                    0x204 => 1,
                    0x206 | 0x207 => self.needs * 0x11,
                    _ => sink.get(&at).copied().unwrap_or(0),
                };
            }
            1 + count
        }
    }

    impl Window for Card {
        fn read32(&self, offset: usize) -> u32 {
            if offset == DP_AUX5 + 0x18 {
                let (buffer, place) = &mut *self.buffer.borrow_mut();
                *place += 1;
                return u32::from(buffer[*place - 1]) << 8;
            }
            self.get(offset)
        }
        fn write32(&self, offset: usize, value: u32) {
            let status = DP_AUX5 + 0x10;
            match offset - DP_AUX5.min(offset) {
                // The request for the channel is granted, the release taken.
                8 if offset > DP_AUX5 => {
                    let owner = u32::from(value & 1 << 16 != 0) << 2;
                    self.registers.borrow_mut().insert(offset, owner);
                    return;
                }
                0xc => {
                    self.registers.borrow_mut().insert(status, 0);
                }
                4 if value & 1 != 0 && !self.mute => {
                    let count = self.answer((value >> 16 & 0x1f) as usize);
                    let done = u32::try_from(count).unwrap() << 24 | 1;
                    self.registers.borrow_mut().insert(status, done);
                }
                0x18 => {
                    let (buffer, place) = &mut *self.buffer.borrow_mut();
                    if value & 1 << 31 != 0 {
                        *place = (value >> 16 & 0x1f) as usize;
                    }
                    if value & 1 == 0 {
                        buffer[*place] = value.to_le_bytes()[1];
                        *place += 1;
                    }
                    return;
                }
                _ => {}
            }
            let mut value = value;
            if offset == DP4_DP_VID_STREAM_CNTL {
                value = value & !(1 << 16) | (value & 1) << 16;
            }
            self.registers.borrow_mut().insert(offset, value);
        }
    }

    fn with<T>(card: &Card, f: impl FnOnce(&Wire<'_, Card>) -> T) -> T {
        let hands = Hands {
            command: &|b| card.command(b),
            pause_us: &|_| {},
        };
        f(&Wire::new(card, MONITOR, hands))
    }

    #[test]
    fn the_output_reads_as_the_firmware_left_it() {
        let card = Card::new();
        with(&card, |wire| {
            assert!(wire.plugged() && wire.is_on() && wire.is_streaming());
        });
    }

    #[test]
    fn the_side_channel_carries_messages_both_ways() {
        let card = Card::new();
        with(&card, |wire| {
            let aux = Aux(wire);
            let mut caps = [0; 16];
            aux.read(dpcd::REV, &mut caps).unwrap();
            assert_eq!(caps[..4], [0x12, 0x14, 0xc4, 1]);
            aux.write(dpcd::SET_POWER, &[1]).unwrap();
        });
        assert_eq!(card.sink.borrow()[&dpcd::SET_POWER], 1);
        // Given back after each message.
        assert_eq!(card.get(DP_AUX5 + 8), 0);
    }

    #[test]
    fn a_silent_monitor_and_a_busy_channel_are_errors() {
        let mut card = Card::new();
        card.mute = true;
        let ask = |card: &Card| with(card, |wire| Aux(wire).read(dpcd::REV, &mut [0; 16]));
        assert_eq!(ask(&card), Err(AuxError::NoAnswer));
        card.registers.borrow_mut().insert(DP_AUX5 + 8, 2 << 2);
        assert_eq!(ask(&card), Err(AuxError::Channel));
    }

    #[test]
    fn a_link_is_trained_and_the_picture_sent() {
        let card = Card::new();
        let mode = firmwares();
        let link = with(&card, |wire| {
            assert!(wire.stop_stream());
            assert_eq!(card.get(0x1_6734) & 1, 1);
            wire.off().unwrap();
            assert!(!wire.is_on());
            wire.describe(&mode, 0);
            let aux = Aux(wire);
            let mut caps = [0; 16];
            aux.read(dpcd::REV, &mut caps).unwrap();
            let caps = Caps::parse(&caps).unwrap();
            let limits = Limits::of(&caps, MONITOR.rate, 4, 4);
            let link = train(wire, &aux, &caps, limits, mode.clock_khz, 24).unwrap();
            assert!(wire.were_taken() && wire.start_stream(mode.clock_khz, link));
            assert!(wire.is_streaming());
            link
        });
        // 241.5 MHz of 24 bits: four lanes of 2.7 GHz.
        assert_eq!((link.rate, link.lanes), (Rate::Hbr, 4));
        // As the firmware had it: complete, its own front end, the plug line.
        assert_eq!(card.get(DP4_DP_LINK_CNTL), 0x110);
        assert_eq!(card.get(DIG4_DIG_BE_CNTL), 0x5000_1000);
        // 8 bits a colour; the timing; the ratio.
        assert_eq!(card.get(0x1_6724), 0x0100_0000);
        assert_eq!(card.get(0x1_6728), 0x2000_0000);
        let timing = [0x1_6830, 0x1_6834, 0x1_6838, 0x1_683c].map(|r| card.get(r));
        assert_eq!(
            timing,
            [
                2720 << 16 | 1481,
                112 << 16 | 38,
                32 << 16 | 1 << 15 | 5,
                2560 << 16 | 1440
            ]
        );
        assert_eq!(card.get(0x1_6748), 0x8000 * 2415 / 2700);
        // Off; on at 270 MHz with four lanes; then the drive it asked for.
        let commands = card.commands.borrow();
        let short: Vec<_> = commands.iter().map(|c| (c[4], c[5], c[6], c[7])).collect();
        assert_eq!(
            short,
            [(4, 0, 0, 0), (4, 1, 0, 4), (4, 11, 0, 4), (4, 11, 1, 4)]
        );
        assert_eq!(commands[1][..4], [128, 1, 0, 60]);
        assert_eq!(commands[1][8..12], 27_000u32.to_le_bytes());
    }

    #[test]
    fn a_microcontroller_that_refuses_ends_the_training() {
        let card = Card::new();
        let hands = Hands {
            command: &|_| false,
            pause_us: &|_| {},
        };
        let wire = Wire::new(&card, MONITOR, hands);
        assert_eq!(wire.off(), Err(NotTaken));
        assert!(!wire.were_taken());
        assert!(wire.were_taken());
    }
}
