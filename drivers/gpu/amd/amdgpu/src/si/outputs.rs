// SPDX-License-Identifier: MIT
// Copyright 2007-8 Advanced Micro Devices, Inc.
// Copyright 2008 Red Hat Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The GPU's outputs, and what a monitor on one says: the list is the video
//! BIOS's (`amdgpu_atombios_get_connector_info_from_object_table`), whether
//! something is plugged in is a register's (`dce_v6_0_hpd_sense`), and the
//! `DisplayPort` side channel is a command table's
//! (`amdgpu_atombios_dp_process_aux_ch`). Nothing here touches the picture.

use alloc::vec::Vec;

use displayport::aux::{Aux, Channel, Error as AuxError, LONGEST};
use displayport::dpcd::{self, Caps, CapsError};

use crate::atom::{self, Interpreter};
use crate::regs::Window;
use crate::vbios::Image;

/// Data and command tables.
const PINS: usize = 12;
const OBJECTS: usize = 22;
const SIDE_CHANNEL: usize = 78;

/// The register whose bits are the plug pins, and which bit is whose.
const PLUG_PINS: u16 = 0x196d;
const PLUG_BITS: [u8; 6] = [0, 8, 16, 24, 26, 28];
/// `DC_HPD1_INT_STATUS` and its bit; three registers from one pin's to the
/// next's.
const PLUG_STATUS: u32 = 0x1807;
const PLUG_SENSE: u32 = 1 << 1;

const OBJECT_TYPE: u16 = 0x7000;
const ENCODER: u16 = 0x2000;
const CONNECTOR_KIND: u16 = 0xff;
const DISPLAYPORT: u16 = 0x13;

/// One of the board's `DisplayPort` outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// The connector's and the encoder's object numbers.
    pub connector: u16,
    pub encoder: u16,
    /// Its plug pin, from 0.
    pub pin: u8,
    /// Its side channel's name in the command tables.
    pub channel: u8,
}

/// The encoder block an output is wired to, whose number its wires share
/// (`dce_v6_0_pick_dig_encoder`). `None` if it is none of a D700's.
#[must_use]
pub fn encoder_block(output: &Output) -> Option<u8> {
    let second = match output.encoder >> 8 & 7 {
        1 => 0,
        2 => 1,
        _ => return None,
    };
    match output.encoder & 0xff {
        0x1e => Some(second),
        0x20 => Some(2 + second),
        0x21 => Some(4 + second),
        _ => None,
    }
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let word = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(word.try_into().ok()?))
}

/// The plug pin the pin table's entry `id` stands for.
fn plug_pin(image: &Image, id: u8) -> Option<u8> {
    let table = image.data_table(PINS)?;
    let size = usize::from(u16_at(&image.bytes, table)?);
    let pins = image.bytes.get(table + 4..table.checked_add(size)?)?;
    let pin = pins.as_chunks::<4>().0.iter().find(|p| p[3] == id)?;
    if u16::from_le_bytes([pin[0], pin[1]]) != PLUG_PINS {
        return None;
    }
    (0..)
        .zip(PLUG_BITS)
        .find(|(_, b)| *b == pin[2])
        .map(|p| p.0)
}

/// The board's `DisplayPort` outputs, in the video BIOS's order. Those of other
/// kinds, or not wholly described, are left out.
#[must_use]
pub fn outputs(image: &Image) -> Vec<Output> {
    list(image).unwrap_or_default()
}

fn list(image: &Image) -> Option<Vec<Output>> {
    let bytes = &image.bytes[..];
    let table = image.data_table(OBJECTS)?;
    let half = |at: usize| u16_at(bytes, at);
    let supported = half(table + 4)?;
    let connectors = table + usize::from(half(table + 6)?);
    let paths = table + usize::from(half(table + 14)?);
    let mut found = Vec::new();
    let mut at = paths + 4;
    for _ in 0..*bytes.get(paths)? {
        let size = usize::from(half(at + 2)?);
        if size < 8 {
            break;
        }
        let connector = half(at + 4)?;
        let encoder = (at + 8..at + size)
            .step_by(2)
            .filter_map(half)
            .find(|object| object & OBJECT_TYPE == ENCODER);
        if half(at)? & supported != 0
            && connector & CONNECTOR_KIND == DISPLAYPORT
            && let Some(encoder) = encoder
            && let Some((pin, channel)) = wires(image, table, connectors, connector)
        {
            found.push(Output {
                connector,
                encoder,
                pin,
                channel,
            });
        }
        at += size;
    }
    Some(found)
}

/// A connector's plug pin and side channel, from its records.
fn wires(image: &Image, table: usize, connectors: usize, connector: u16) -> Option<(u8, u8)> {
    const CHANNEL: u8 = 1;
    const PLUG: u8 = 2;
    let bytes = &image.bytes[..];
    let count = usize::from(*bytes.get(connectors)?);
    let object = (0..count)
        .map(|n| connectors + 4 + 8 * n)
        .find(|at| u16_at(bytes, *at) == Some(connector))?;
    let mut at = table + usize::from(u16_at(bytes, object + 4)?);
    let (mut pin, mut channel) = (None, None);
    // Each is at least as long as its header, so this ends.
    while let Some([kind, size, value]) = bytes.get(at..at + 3)
        && *kind != 0
        && *size >= 2
    {
        match *kind {
            CHANNEL => channel = Some(*value),
            PLUG => pin = plug_pin(image, *value),
            _ => {}
        }
        at += usize::from(*size);
    }
    Some((pin?, channel?))
}

impl Output {
    /// Whether something is plugged in. Reads only.
    #[must_use]
    pub fn plugged(&self, registers: &dyn Window) -> bool {
        let status = registers.read32((PLUG_STATUS + 3 * u32::from(self.pin)) as usize * 4);
        status != u32::MAX && status & PLUG_SENSE != 0
    }
}

/// The side channel to what is plugged into an output. One user at a time of
/// all a GPU's: the caller sees to that.
#[allow(missing_debug_implementations, reason = "it holds a register window")]
pub struct SideChannel<'a, B: atom::Io> {
    pub image: &'a Image,
    pub bios: &'a B,
    pub output: Output,
}

impl<B: atom::Io> SideChannel<'_, B> {
    /// Sends once.
    fn send(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        // Where the table finds the message and leaves the answer, in the
        // interpreter's scratch memory.
        const MESSAGE: u8 = 4;
        const ANSWER: u8 = 20;
        let header = message.get(..3).ok_or(AuxError::Channel)?;
        // The table takes the address low byte first, and four bytes always:
        // the last has the data's length less one, and the message's.
        let mut sent = [0; LONGEST];
        sent[..3].copy_from_slice(&[header[2], header[1], header[0]]);
        let length = message.get(3).copied().unwrap_or(0) & 0xf;
        #[allow(clippy::cast_possible_truncation, reason = "at most 20, checked")]
        let whole = message.len() as u8;
        sent[3] = length | whole << 4;
        let data = message.get(4..).unwrap_or(&[]);
        sent.get_mut(4..4 + data.len())
            .ok_or(AuxError::Channel)?
            .copy_from_slice(data);

        let mut table = Interpreter::new(self.image, self.bios);
        let scratch = table.scratch();
        scratch[usize::from(MESSAGE)..][..LONGEST].copy_from_slice(&sent);
        let mut parameters = [0; 16];
        parameters[0] = u32::from_le_bytes([MESSAGE, 0, ANSWER, 0]);
        parameters[1] = u32::from_le_bytes([self.output.channel, 0, 0, self.output.pin]);
        table
            .run(SIDE_CHANNEL, &mut parameters)
            .map_err(|_| AuxError::Channel)?;
        let [_, status, got, _] = parameters[1].to_le_bytes();
        if matches!(status, 1..=3) {
            return Err(AuxError::NoAnswer);
        }
        let got = usize::from(got).min(LONGEST - 1);
        answer[0] = status;
        answer[1..=got].copy_from_slice(&table.scratch()[usize::from(ANSWER)..][..got]);
        Ok(got + 1)
    }
}

impl<B: atom::Io> Channel for SideChannel<'_, B> {
    fn exchange(&self, message: &[u8], answer: &mut [u8; LONGEST]) -> Result<usize, AuxError> {
        /// As often as the reference's helper tries again.
        const TRIES: u32 = 32;
        const PAUSE_US: u32 = 500;
        let mut result = Err(AuxError::NoAnswer);
        for _ in 0..TRIES {
            result = self.send(message, answer);
            if result != Err(AuxError::NoAnswer) {
                break;
            }
            self.pause_us(PAUSE_US);
        }
        result
    }

    fn pause_us(&self, us: u32) {
        self.bios.delay_us(us.into());
    }
}

/// What a monitor says over its side channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// What its receiver can do.
    pub receiver: Result<Caps, CapsError>,
    /// The link as it was last set up: the rate's code, and the lanes.
    pub link: (u8, u8),
    /// Whether every lane of it holds.
    pub holds: bool,
    /// The identification, with those of its extensions that were read.
    pub identification: Vec<u8>,
}

/// Asks the monitor. It only reads.
///
/// # Errors
///
/// [`AuxError`]: it did not answer.
pub fn ask(channel: &impl Channel) -> Result<Monitor, AuxError> {
    /// The I2C device of a monitor's identification.
    const IDENTIFICATION: u8 = 0x50;
    const BLOCK: usize = edid::BLOCK;
    /// Where the base block counts its extensions.
    const EXTENSIONS: usize = 126;
    /// More than any monitor has that this can show.
    const MOST: u8 = 3;
    let aux = Aux(channel);
    let mut receiver = [0; 16];
    aux.read(dpcd::REV, &mut receiver)?;
    let mut set = [0; 2];
    aux.read(dpcd::LINK_BW_SET, &mut set)?;
    let mut status = [0; 2];
    aux.read(dpcd::LANE0_1_STATUS, &mut status)?;
    let lanes = set[1] & 0x1f;
    let holds = matches!(lanes, 1..=4)
        && (0..usize::from(lanes)).all(|lane| {
            let lane = dpcd::lane_status(&status, lane);
            lane.cr_done && lane.eq_done && lane.symbol_locked
        });

    let mut identification = alloc::vec![0; BLOCK];
    aux.i2c_read(IDENTIFICATION, None, 0, &mut identification)?;
    let extensions = identification[EXTENSIONS].min(MOST);
    for block in 1..=extensions {
        let mut more = [0; BLOCK];
        // Two blocks to a segment; the first segment needs no naming.
        let segment = (block > 1).then_some(block / 2);
        let offset = if block % 2 == 1 { 128 } else { 0 };
        // The base block is of use without it.
        if aux
            .i2c_read(IDENTIFICATION, segment, offset, &mut more)
            .is_err()
        {
            break;
        }
        identification.extend(more);
    }
    Ok(Monitor {
        receiver: Caps::parse(&receiver),
        link: (set[0], lanes),
        holds,
        identification,
    })
}
