// SPDX-License-Identifier: MIT
// Copyright 2007-11 Advanced Micro Devices, Inc.
// Copyright 2008 Red Hat Inc.
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! Setting a mode on a `DisplayPort` output (`atombios_crtc.c`,
//! `atombios_encoders.c`, `atombios_dp.c`, in the order of `dce_v6_0.c`): the
//! clocks, the timing, the encoder and the wires are set by the video BIOS's
//! command tables, and the link is trained by the shared `displayport`
//! library.
//!
//! Only what a D700's video BIOS has is done: one version of each table, and
//! no external clock for the links. All take theirs from one generator, which
//! runs the display engine too, and a pixel clock is a ratio of it. So the
//! table for the pixel clock wants no dividers, and the reference's, which it
//! works out, are not used.
//!
//! The same table sets the display engine's clock, and starts the generator
//! anew for it: with the controller stopped and the wires off, only for a mode
//! that needs another than runs ([`display_clock`]). The reference does it
//! once, before it sets any; so does [`start`], after a reset, which leaves
//! the generator stopped and the outputs as no firmware has set them up.

use displayport::aux::Aux;
use displayport::dpcd::{Caps, Drive, Rate};
use displayport::link::{Limits, Link};
use displayport::train::{self, Pattern, Source, train, wake};
use kms_check::Mode;

use super::outputs::{Output, SideChannel, encoder_block};
use super::sound::{Sound, reference_khz};
use super::survey::DISPLAY_OFFSETS;
use crate::atom::{self, Interpreter};
use crate::regs::Window;
use crate::sound::Sink;
use crate::vbios::Image;

/// Dword index in the first controller.
const DEPTH_CONTROL: u32 = 0x1bf2;
/// `CRTC0_PIXEL_RATE_CNTL`, and the ratio's two halves after it; each
/// controller's are four on.
const PIXEL_RATE: u32 = 0x140;
/// `UNIPHY_PLL_CONTROL2` of the first wires, which has their clock's source;
/// each output's is sixteen on.
const WIRES_SOURCE: u32 = 0x1987;
/// `ATOM_PPLL0`, `ENCODER_REFCLK_SRC_DCPLL`: the generator.
const GENERATOR: u8 = 2;

/// The generator's: `PLL_CNTL`, `PLL_POST_DIV` and `PLL_DISPCLK_DTO_CNTL`, of
/// which the last two differ from one display clock to another.
const GENERATOR_STATE: [u32; 3] = [0x1707, 0x1702, 0x170e];

/// The video BIOS's own clock for the display engine, in kHz, and the most the
/// reference sets.
pub const LOWER: u32 = 500_000;
/// Also the highest pixel clock: the engine shows one pixel a tick.
pub const HIGHEST: u32 = 600_000;

/// The display engine's clock for a pixel clock, both in kHz: the lower of
/// the two if it leaves 15 per cent, as `dce60_update_clocks` has it.
#[must_use]
pub fn display_clock(pixel_khz: u32) -> u32 {
    if u64::from(pixel_khz) * 115 <= u64::from(LOWER) * 100 {
        LOWER
    } else {
        HIGHEST
    }
}

/// The pixel clock's ratio for controller `controller`, and where each
/// output's wires take their clock from, and the generator, as (dword index,
/// value). Reads only.
pub fn clocking(
    registers: &dyn Window,
    controller: usize,
) -> impl Iterator<Item = (u32, u32)> + '_ {
    let rate = (0..6)
        .zip((PIXEL_RATE..).step_by(4))
        .find(|(n, _)| *n == controller)
        .map(|(_, at)| at..at + 3);
    rate.into_iter()
        .flatten()
        .chain((WIRES_SOURCE..).step_by(16).take(6))
        .chain(GENERATOR_STATE)
        .map(|r| (r, registers.read32(r as usize * 4)))
}

/// The controller's colour path, in the order the reference writes it, with
/// the value that leaves a pixel as it is (`dce_v6_0_crtc_load_lut`): no
/// conversion before the table, the table's setting and range, and after
/// [`LUT_COLOUR`], nothing to its gamma, gamut or to another colour space.
const COLOUR_BEFORE: [(u32, u32); 14] = [
    (0x1a35, 0),
    (0x1a2d, 1 << 4),
    (0x1a31, 1 << 4),
    (0x1a10, 0),
    (0x1a80, 0),
    (0x1a81, 0),
    (0x1a82, 0),
    (0x1a83, 0),
    (0x1a84, 0xffff),
    (0x1a85, 0xffff),
    (0x1a86, 0xffff),
    (0x1a78, 0),
    (0x1a7e, 7),
    (0x1a79, 0),
];
/// Each write is the table's next entry, ten bits a colour.
const LUT_COLOUR: u32 = 0x1a7c;
const COLOUR_AFTER: [(u32, u32); 5] = [
    (0x1a58, 0),
    (0x1a59, 0),
    (0x1aa0, 0),
    // `OUTPUT_CSC_CONTROL`: the firmware may send another colour space than
    // the encoder's table says the wires carry.
    (0x1a3c, 0),
    (0x1a50, 0),
];
/// `DP_PIXEL_FORMAT`: what an encoder says of the pixels it sends.
const PIXEL_FORMAT: u32 = 0x1cc1;

/// Has controller at `offset` show pixels as they are.
fn plain_colours(registers: &dyn Window, offset: u32) {
    let put = |register: u32, value| registers.write32((register + offset) as usize * 4, value);
    COLOUR_BEFORE.into_iter().for_each(|(r, v)| put(r, v));
    for level in 0..256u32 {
        // Eight bits spread over ten.
        let ten = level << 2 | level >> 6;
        put(LUT_COLOUR, ten << 20 | ten << 10 | ten);
    }
    COLOUR_AFTER.into_iter().for_each(|(r, v)| put(r, v));
}

/// What controller `controller` does to colours, and what each encoder says
/// it sends, as (dword index, value). Reads only.
pub fn colours(registers: &dyn Window, controller: usize) -> impl Iterator<Item = (u32, u32)> + '_ {
    let offset = DISPLAY_OFFSETS[controller % DISPLAY_OFFSETS.len()];
    (COLOUR_BEFORE[..4].iter())
        .chain(&COLOUR_AFTER)
        .map(move |(r, _)| r + offset)
        .chain(DISPLAY_OFFSETS.iter().map(|o| PIXEL_FORMAT + o))
        .map(|r| (r, registers.read32(r as usize * 4)))
}

/// A command table: where it is in the list, and the version whose parameters
/// this knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table(usize, [u8; 2]);

const ENCODER: Table = Table(4, [1, 4]);
const PIXEL_CLOCK: Table = Table(12, [1, 6]);
const POWER_GATE: Table = Table(13, [2, 1]);
const SCALER: Table = Table(33, [1, 1]);
const BLANK: Table = Table(34, [1, 1]);
const ENABLE: Table = Table(35, [1, 1]);
const OVERSCAN: Table = Table(40, [1, 1]);
const SOURCE: Table = Table(42, [1, 2]);
const HOLD: Table = Table(44, [1, 1]);
const TIMING: Table = Table(49, [2, 3]);
const TRANSMITTER: Table = Table(76, [1, 5]);

const TABLES: [Table; 11] = [
    ENCODER,
    PIXEL_CLOCK,
    POWER_GATE,
    SCALER,
    BLANK,
    ENABLE,
    OVERSCAN,
    SOURCE,
    HOLD,
    TIMING,
    TRANSMITTER,
];

/// What the encoder's table is asked to do.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Encoder {
    TrainingStart = 0x08,
    PatternOne = 0x09,
    PatternTwo = 0x0a,
    TrainingComplete = 0x0b,
    VideoOff = 0x0c,
    VideoOn = 0x0d,
    SetUp = 0x0f,
    PanelMode = 0x10,
    PatternThree = 0x13,
}

/// And the transmitter's.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Wires {
    Disable = 0,
    Enable = 1,
    Initialise = 7,
    Drive = 11,
}

/// Why modes cannot be set on this GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// A table is absent, or of another version (its place, and the version).
    Table(usize, Option<[u8; 2]>),
    /// The links have an external clock.
    LinkClock,
}

/// Whether this knows how to set modes with `image`'s tables.
///
/// # Errors
///
/// [`Unknown`].
pub fn known(image: &Image) -> Result<(), Unknown> {
    /// `ATOM_FIRMWARE_INFO`, and its `usUniphyDPModeExtClkFreq`.
    const FIRMWARE_INFO: usize = 4;
    const LINK_CLOCK: usize = 86;
    for Table(index, version) in TABLES {
        let there = image
            .command_table(index)
            .and_then(|at| image.bytes.get(at + 2..at + 4))
            .map(|v| [v[0], v[1]]);
        if there != Some(version) {
            return Err(Unknown::Table(index, there));
        }
    }
    let clock = image
        .data_table(FIRMWARE_INFO)
        .and_then(|at| image.bytes.get(at + LINK_CLOCK..at + LINK_CLOCK + 2));
    if clock != Some(&[0, 0]) {
        return Err(Unknown::LinkClock);
    }
    Ok(())
}

/// Why a mode was not set, or shows nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The output's encoder is none of a D700's.
    Encoder(u16),
    /// The mode is one the controller is not given.
    Mode,
    /// A table stopped. What it set up is not to be relied on.
    Table(usize, atom::Error),
    /// The mode is set, and the monitor has no link.
    Link(train::Error<NoError>),
}

/// The transmitter's failures are kept by [`Path`] until the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoError {}

/// From a controller to an output, with a monitor at its end.
#[allow(missing_debug_implementations, reason = "it holds a register window")]
pub struct Path<'a, B: atom::Io> {
    pub image: &'a Image,
    pub registers: &'a dyn Window,
    pub bios: &'a B,
    pub controller: u8,
    pub output: Output,
    /// What the monitor's receiver can do.
    pub receiver: Caps,
    /// The monitor's bits for each colour, if it says.
    pub depth: Option<u8>,
    /// What it plays, if it does.
    pub sink: Option<&'a Sink>,
}

/// Runs a table with the first of its parameters given, the rest being 0.
fn run<B: atom::Io>(
    image: &Image,
    bios: &B,
    table: Table,
    parameters: &[u32],
) -> Result<(), Error> {
    let mut all = [0; 16];
    for (to, from) in all.iter_mut().zip(parameters) {
        *to = *from;
    }
    Interpreter::new(image, bios)
        .run(table.0, &mut all)
        .map_err(|e| Error::Table(table.0, e))
}

/// `amdgpu_atombios_encoder_setup_dig_transmitter`'s parameters: the wires
/// are numbered as encoder blocks are.
fn wires(
    output: &Output,
    action: Wires,
    block: u8,
    encoder: u8,
    link: (u32, u8),
    drive: u8,
) -> [u32; 3] {
    const COHERENT: u8 = 1 << 1;
    let (khz, lanes) = link;
    let source = match action {
        Wires::Initialise => 0,
        _ => GENERATOR << 2,
    };
    let [low, high] = tens(khz).to_le_bytes();
    let plug = (output.pin + 1) << 4;
    #[allow(clippy::cast_possible_truncation, reason = "the object's number")]
    let connector = output.connector as u8;
    [
        word(low, high, block, action as u8),
        word(lanes, connector, 0, COHERENT | source | plug),
        word(1 << encoder, drive, 0, 0),
    ]
}

/// Has the generator run the display engine at `engine_khz`.
fn start_generator<B: atom::Io>(image: &Image, bios: &B, engine_khz: u32) -> Result<(), Error> {
    let parameters = [engine_khz / 10, 0, word(GENERATOR, 0, 0, 0), 0];
    run(image, bios, PIXEL_CLOCK, &parameters)
}

/// Sets up what the firmware did before it showed a picture, on a GPU that
/// was reset: the wires of all `outputs`, and the display engine's clock
/// (`dce_v6_0_hw_init`). No controller is on.
///
/// # Errors
///
/// [`Error`], the first one: the rest is set up nevertheless.
pub fn start<B: atom::Io>(
    image: &Image,
    bios: &B,
    outputs: &[Output],
    engine_khz: u32,
) -> Result<(), Error> {
    let mut result = Ok(());
    for output in outputs {
        let set_up = encoder_block(output)
            .ok_or(Error::Encoder(output.encoder))
            .and_then(|block| {
                let parameters = wires(output, Wires::Initialise, block, 0, (0, 0), 0);
                run(image, bios, TRANSMITTER, &parameters)
            });
        result = result.and(set_up);
    }
    let generator = start_generator(image, bios, engine_khz);
    result.and(generator)
}

/// Bytes as a table's parameter.
const fn word(a: u8, b: u8, c: u8, d: u8) -> u32 {
    u32::from_le_bytes([a, b, c, d])
}

const fn halves(low: u16, high: u16) -> u32 {
    low as u32 | (high as u32) << 16
}

/// A clock as the tables have it, in 10 kHz. Every mode's and link's fits.
fn tens(khz: u32) -> u16 {
    u16::try_from(khz / 10).unwrap_or(u16::MAX)
}

/// The encoder and the wires of an output, at one link and pixel clock.
struct Transmitter<'a, 'p, B: atom::Io> {
    path: &'p Path<'a, B>,
    /// The encoder block, whose number the wires share: each is wired to one.
    block: u8,
    pixel_khz: u32,
    link: core::cell::Cell<Link>,
    failed: core::cell::Cell<Option<Error>>,
}

impl<B: atom::Io> Path<'_, B> {
    fn run(&self, table: Table, parameters: &[u32]) -> Result<(), Error> {
        run(self.image, self.bios, table, parameters)
    }

    /// A table that takes the controller and one byte more.
    fn switch(&self, table: Table, value: u8) -> Result<(), Error> {
        self.run(table, &[word(self.controller, value, 0, 0)])
    }

    fn block(&self) -> Result<u8, Error> {
        encoder_block(&self.output).ok_or(Error::Encoder(self.output.encoder))
    }

    /// What the wires can carry for this monitor.
    fn limits(&self) -> Limits {
        Limits::of(&self.receiver, Rate::Hbr2, 4, 4)
    }

    /// Whether the wires can carry `mode`, and the tables can say it.
    #[must_use]
    pub fn carries(&self, mode: &Mode) -> bool {
        self.link_for(mode).is_some()
    }

    fn bits(&self) -> u32 {
        if self.depth == Some(6) { 18 } else { 24 }
    }

    fn link_for(&self, mode: &Mode) -> Option<Link> {
        /// Interlaced, or each line twice.
        const NOT_PLAIN: u32 = abi::drm::DRM_MODE_FLAG_INTERLACE | abi::drm::DRM_MODE_FLAG_DBLSCAN;
        let ordered = |a: u16, b: u16, c: u16, d: u16| a > 0 && a <= b && b < c && c <= d;
        let sound = ordered(mode.hdisplay, mode.hsync_start, mode.hsync_end, mode.htotal)
            && ordered(mode.vdisplay, mode.vsync_start, mode.vsync_end, mode.vtotal)
            && mode.flags & NOT_PLAIN == 0
            && (1..=655_350).contains(&mode.clock_khz);
        if !sound {
            return None;
        }
        displayport::link::pick_link(mode.clock_khz, self.bits() * 2, self.limits())
    }

    fn transmitter(&self, block: u8, pixel_khz: u32, link: Link) -> Transmitter<'_, '_, B> {
        Transmitter {
            path: self,
            block,
            pixel_khz,
            link: core::cell::Cell::new(link),
            failed: core::cell::Cell::new(None),
        }
    }

    fn side_channel(&self) -> SideChannel<'_, B> {
        SideChannel {
            image: self.image,
            bios: self.bios,
            output: self.output,
        }
    }

    /// Sets `mode`, and the display engine's clock to `engine_khz` if that is to
    /// change: the picture goes, `surface` is called while the controller
    /// is off to say what it is to show, and the picture comes back when the
    /// link is trained. The link that carries it.
    ///
    /// # Errors
    ///
    /// [`Error`]. For [`Error::Mode`] and [`Error::Encoder`] nothing was
    /// written. After [`Error::Link`] the controller runs the mode, and the
    /// monitor shows nothing.
    pub fn set(
        &self,
        mode: &Mode,
        engine_khz: Option<u32>,
        surface: &dyn Fn(),
    ) -> Result<Link, Error> {
        let block = self.block()?;
        let link = self.link_for(mode).ok_or(Error::Mode)?;
        let wires = self.transmitter(block, mode.clock_khz, link);
        let controlled = self.run_controller(mode, &wires, engine_khz, surface);
        // Not left held, whatever it shows.
        let let_go = self.switch(HOLD, 0);
        controlled.and(let_go)?;

        let channel = self.side_channel();
        let aux = Aux(&channel);
        let _ = wake(&aux, true);
        let trained = train(
            &wires,
            &aux,
            &self.receiver,
            self.limits(),
            mode.clock_khz,
            self.bits(),
        );
        wires.encoder(Encoder::VideoOn);
        if trained.is_ok() {
            self.start_sound(mode);
        }
        match wires.failed.get() {
            Some(error) => Err(error),
            None => trained.map_err(Error::Link),
        }
    }

    fn sound(&self) -> Option<Sound<'_>> {
        Sound::new(self.registers, encoder_block(&self.output)?)
    }

    /// Lets the monitor play sound while the controller runs `mode`, if it
    /// plays any. Whether it does.
    pub fn start_sound(&self, mode: &Mode) -> bool {
        let reference = reference_khz(self.registers, self.controller, mode.clock_khz);
        match (self.sound(), self.sink, reference) {
            (Some(sound), Some(sink), Some(khz)) => sound.start(sink, self.controller, khz),
            _ => false,
        }
    }

    /// Ends the sound alone.
    pub fn stop_sound(&self) {
        if let Some(sound) = self.sound() {
            sound.stop();
        }
    }

    #[must_use]
    pub fn is_sounding(&self) -> bool {
        self.sound().is_some_and(|sound| sound.is_on())
    }

    /// Turns the output off: the picture is to go to another.
    ///
    /// # Errors
    ///
    /// [`Error`].
    pub fn turn_off(&self, mode: &Mode) -> Result<(), Error> {
        let block = self.block()?;
        let link = self.link_for(mode).ok_or(Error::Mode)?;
        let wires = self.transmitter(block, mode.clock_khz, link);
        wires.turn_off();
        wires.failed.get().map_or(Ok(()), Err)
    }

    /// Ends the picture: the output off, then the controller, in the order of
    /// the reference's before a reset (`amdgpu_display_suspend_helper`).
    ///
    /// # Errors
    ///
    /// [`Error`], the first one: the rest is turned off nevertheless.
    pub fn stop(&self, mode: &Mode) -> Result<(), Error> {
        let output = self.turn_off(mode);
        let blank = self.switch(BLANK, 1);
        let controller = self.switch(ENABLE, 0);
        output.and(blank).and(controller)
    }

    /// Has the controller run `mode`, held, with the encoder and wires off.
    fn run_controller(
        &self,
        mode: &Mode,
        wires: &Transmitter<'_, '_, B>,
        engine_khz: Option<u32>,
        surface: &dyn Fn(),
    ) -> Result<(), Error> {
        /// `ASIC_INT_DIG1_ENCODER_ID` and the others'.
        const SOURCES: [u8; 6] = [0x03, 0x09, 0x0a, 0x0b, 0x0c, 0x0d];
        const TRUNCATE: u32 = 1 << 0;
        const TO_EIGHT: u32 = 1 << 4;
        let c = self.controller;
        let (Some(offset), Some(source)) = (
            DISPLAY_OFFSETS.get(usize::from(c)),
            SOURCES.get(usize::from(wires.block)),
        ) else {
            return Err(Error::Mode);
        };

        self.run(SOURCE, &[word(c, *source, 0, 0)])?;
        // What comes of the colour table has more bits than the wires.
        let depth = match self.bits() {
            18 => TRUNCATE,
            _ => TRUNCATE | TO_EIGHT,
        };
        self.registers
            .write32((DEPTH_CONTROL + offset) as usize * 4, depth);

        self.switch(POWER_GATE, 0)?;
        self.switch(HOLD, 1)?;
        self.switch(BLANK, 1)?;
        self.switch(ENABLE, 0)?;

        if let Some(khz) = engine_khz {
            // Nothing runs from the generator while it starts.
            wires.turn_off();
            start_generator(self.image, self.bios, khz)?;
        }
        self.run(
            PIXEL_CLOCK,
            &[
                u32::from(tens(mode.clock_khz)) | u32::from(c) << 24,
                0,
                word(GENERATOR, self.encoder_kind(), 0, 0),
                0,
            ],
        )?;
        self.run(TIMING, &timing(mode, c))?;
        surface();
        plain_colours(self.registers, *offset);
        self.run(OVERSCAN, &[0, 0, word(c, 0, 0, 0)])?;
        self.switch(SCALER, 0)?;

        if engine_khz.is_none() {
            wires.turn_off();
        }

        self.switch(ENABLE, 1)?;
        self.switch(BLANK, 0)
    }

    #[allow(clippy::cast_possible_truncation, reason = "the object's number")]
    fn encoder_kind(&self) -> u8 {
        self.output.encoder as u8
    }
}

/// `amdgpu_atombios_crtc_set_dtd_timing`.
fn timing(m: &Mode, controller: u8) -> [u32; 6] {
    const HORIZONTAL_LOW: u16 = 1 << 1;
    const VERTICAL_LOW: u16 = 1 << 2;
    let mut sync = 0;
    if m.flags & abi::drm::DRM_MODE_FLAG_NHSYNC != 0 {
        sync |= HORIZONTAL_LOW;
    }
    if m.flags & abi::drm::DRM_MODE_FLAG_NVSYNC != 0 {
        sync |= VERTICAL_LOW;
    }
    // In order, by `Path::link_for`.
    [
        halves(m.hdisplay, m.htotal - m.hdisplay),
        halves(m.vdisplay, m.vtotal - m.vdisplay),
        halves(m.hsync_start - m.hdisplay, m.hsync_end - m.hsync_start),
        halves(m.vsync_start - m.vdisplay, m.vsync_end - m.vsync_start),
        // No borders.
        halves(sync, 0),
        word(controller, 0, 0, 0),
    ]
}

impl<B: atom::Io> Transmitter<'_, '_, B> {
    /// Keeps the first failure.
    fn note(&self, result: Result<(), Error>) {
        if let Err(e) = result
            && self.failed.get().is_none()
        {
            self.failed.set(Some(e));
        }
    }

    fn turn_off(&self) {
        self.path.stop_sound();
        self.encoder(Encoder::VideoOff);
        // A monitor that was pulled out does not hear it.
        let channel = self.path.side_channel();
        let _ = wake(&Aux(&channel), false);
        self.wires(Wires::Disable, 0);
    }

    /// `amdgpu_atombios_encoder_setup_dig_encoder`.
    fn encoder(&self, action: Encoder) {
        const SIX_BITS: u8 = 1;
        const EIGHT_BITS: u8 = 2;
        let link = self.link.get();
        let rate = match link.rate {
            Rate::Rbr => 0,
            Rate::Hbr => 1,
            Rate::Hbr2 | Rate::Hbr3 => 2,
        };
        let depth = if self.path.bits() == 18 {
            SIX_BITS
        } else {
            EIGHT_BITS
        };
        let [low, high] = tens(self.pixel_khz).to_le_bytes();
        self.note(self.path.run(
            ENCODER,
            &[
                word(low, high, rate | self.block << 4, action as u8),
                // Both the mode `DisplayPort` and an external panel are 0.
                word(0, link.lanes, depth, self.path.output.pin + 1),
            ],
        ));
    }

    fn wires(&self, action: Wires, drive: u8) {
        let link = self.link.get();
        let link = (link.rate.khz(), link.lanes);
        let parameters = wires(
            &self.path.output,
            action,
            self.block,
            self.block,
            link,
            drive,
        );
        self.note(self.path.run(TRANSMITTER, &parameters));
    }
}

impl<B: atom::Io> Source for Transmitter<'_, '_, B> {
    type Error = NoError;
    const THREE: bool = true;
    const MOST_SWING: u8 = 3;
    /// The reference says so of every link.
    const SPREAD: bool = true;

    fn start(&self, link: Link, _: bool) -> Result<(), NoError> {
        // From another rate or other lanes, or already off.
        self.wires(Wires::Disable, 0);
        self.link.set(link);
        self.encoder(Encoder::SetUp);
        self.encoder(Encoder::PanelMode);
        self.wires(Wires::Enable, 0);
        self.encoder(Encoder::TrainingStart);
        self.encoder(Encoder::PatternOne);
        Ok(())
    }

    fn send(&self, pattern: Pattern) {
        self.encoder(match pattern {
            Pattern::One => Encoder::PatternOne,
            Pattern::Two => Encoder::PatternTwo,
            Pattern::Three => Encoder::PatternThree,
            Pattern::Normal => Encoder::TrainingComplete,
        });
    }

    fn drive(&self, drive: Drive) {
        self.wires(Wires::Drive, drive.swing | drive.emphasis << 3);
    }
}
