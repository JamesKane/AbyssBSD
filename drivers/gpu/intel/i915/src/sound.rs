// SPDX-License-Identifier: MIT
// Copyright (c) 2014-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Sound beside the picture (`intel_audio.c`): the display engine tells the
//! codec, which is a part of it but the sound driver's, that there is a
//! monitor and what it takes, and gives the sound its clock.

use crate::display::Pipe;
use crate::modeset::change;
use crate::regs::{SOUND_LINK_CLOCK, SOUND_MONITORS, transcoder};
use crate::{Registers, Write};

/// The most a transcoder holds for the codec to read, in words.
const WORDS: usize = 21;

/// What the codec is told of the monitor (its "EDID-like data").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound([u32; WORDS]);

impl Sound {
    /// `None` if `data` is too long.
    #[must_use]
    pub fn new(data: &[u8]) -> Option<Self> {
        let mut words = [0; WORDS];
        if data.len() > WORDS * 4 {
            return None;
        }
        for (n, b) in data.iter().enumerate() {
            words[n / 4] |= u32::from(*b) << (n % 4 * 8);
        }
        Some(Self(words))
    }
}

/// What carries the sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carrier {
    /// HDMI, with pixels at this many kHz.
    Hdmi(u32),
    DisplayPort,
}

/// A transcoder's bits in [`SOUND_MONITORS`].
const fn valid(pipe: Pipe) -> u32 {
    1 << (pipe as u32 * 4)
}
const fn present(pipe: Pipe) -> u32 {
    4 << (pipe as u32 * 4)
}

/// Of [`transcoder::SOUND_CLOCK`]: which of its values `N` is shown there,
/// that it is the one written there, and that value.
const N_INDEX: u32 = 1 << 29;
const N_GIVEN: u32 = 1 << 28;
const N_VALUE: u32 = 0xff << 20 | 0xfff << 4;
const PIXELS: u32 = 0xf << 16;

/// The number of a pixel clock in the clock register; the second is for any
/// that has none (`audio_config_hdmi_pixel_clock`).
fn pixels(khz: u32) -> u32 {
    const KNOWN: [u32; 10] = [
        25_175, 25_200, 27_000, 27_027, 54_000, 54_054, 74_176, 74_250, 148_352, 148_500,
    ];
    (0..).zip(KNOWN).find(|k| k.1 == khz).map_or(1, |k| k.0) << 16
}

/// `N` for 48 kHz, the one rate the sound driver plays, where the hardware's
/// own is not the one HDMI wants (`hdmi_aud_ncts_24bpp`).
const fn given_n(khz: u32) -> Option<u32> {
    match khz {
        296_703 => Some(5824),
        297_000 => Some(5120),
        _ => None,
    }
}

/// Lets sound through `pipe`, which runs. `frame` waits for its next frame.
pub fn on(
    w: &(impl Registers + Write),
    pipe: Pipe,
    carrier: Carrier,
    sound: &Sound,
    frame: &dyn Fn(),
) -> Option<()> {
    /// Where in the data the next word goes.
    const POSITION: u32 = 0x1f << 5;
    /// The hardware finds `M` by itself.
    const M_GIVEN: u32 = 3 << 20;
    let at = |reg: u32| reg + pipe as u32 * transcoder::SOUND_STRIDE;
    change(w, SOUND_MONITORS, 0, present(pipe))?;
    frame();
    change(w, SOUND_MONITORS, valid(pipe), 0)?;
    change(w, at(transcoder::SOUND_DATA_CTL), POSITION, 0)?;
    for word in sound.0 {
        w.write(at(transcoder::SOUND_DATA), word);
    }
    change(w, SOUND_MONITORS, 0, valid(pipe))?;

    let clear = N_INDEX | N_GIVEN | N_VALUE | PIXELS;
    let clock = match carrier {
        Carrier::DisplayPort => N_INDEX,
        Carrier::Hdmi(khz) => {
            let n = given_n(khz).map_or(0, |n| N_GIVEN | n >> 12 << 20 | (n & 0xfff) << 4);
            pixels(khz) | n
        }
    };
    change(w, at(transcoder::SOUND_CLOCK), clear, clock)?;
    change(w, at(transcoder::SOUND_M), M_GIVEN, 0)
}

/// Ends the sound through `pipe`, which still runs.
pub fn off(w: &(impl Registers + Write), pipe: Pipe, carrier: Carrier, frame: &dyn Fn()) {
    let clock = transcoder::SOUND_CLOCK + pipe as u32 * transcoder::SOUND_STRIDE;
    let index = match carrier {
        Carrier::DisplayPort => N_INDEX,
        Carrier::Hdmi(_) => 0,
    };
    let _ = change(w, clock, N_INDEX | N_VALUE, N_GIVEN | index);
    let _ = change(w, SOUND_MONITORS, valid(pipe), 0);
    frame();
    frame();
    let _ = change(w, SOUND_MONITORS, present(pipe), 0);
}

/// The registers above, for reports.
pub fn registers() -> impl Iterator<Item = u32> {
    let each = Pipe::ALL.into_iter().flat_map(|p| {
        [
            transcoder::SOUND_CLOCK,
            transcoder::SOUND_M,
            transcoder::SOUND_DATA_CTL,
        ]
        .map(|r| r + p as u32 * transcoder::SOUND_STRIDE)
    });
    [SOUND_MONITORS, SOUND_LINK_CLOCK].into_iter().chain(each)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn a_monitor_comes_and_goes() {
        let m = Model::from_capture("");
        for r in registers() {
            m.set(r, 0);
        }
        // Another pipe's, which stay.
        m.set(SOUND_MONITORS, 0x5);
        let sound = Sound::new(&[1, 2, 3, 4, 5]).unwrap();
        on(&m, Pipe::B, Carrier::Hdmi(148_500), &sound, &|| ()).unwrap();
        assert_eq!(m.get(SOUND_MONITORS), 0x55);
        assert_eq!(m.get(0x6_5100), 9 << 16);
        let words: std::vec::Vec<_> = m
            .take_log()
            .into_iter()
            .filter(|w| w.0 == 0x6_5150)
            .collect();
        assert_eq!(words.len(), WORDS);
        assert_eq!((words[0].1, words[1].1, words[2].1), (0x0403_0201, 5, 0));
        off(&m, Pipe::B, Carrier::Hdmi(148_500), &|| ());
        assert_eq!(m.get(SOUND_MONITORS), 0x5);
        assert_eq!(Sound::new(&[0; 85]), None);
    }

    #[test]
    fn clocks() {
        let m = Model::from_capture("");
        for r in registers() {
            m.set(r, 0);
        }
        let sound = Sound::new(&[]).unwrap();
        for (carrier, want) in [
            (Carrier::Hdmi(25_175), 0),
            (Carrier::Hdmi(65_000), 1 << 16),
            // N is 5120: 1 and 0x400.
            (
                Carrier::Hdmi(297_000),
                1 << 16 | 1 << 28 | 1 << 20 | 0x400 << 4,
            ),
            (Carrier::DisplayPort, 1 << 29),
        ] {
            on(&m, Pipe::A, carrier, &sound, &|| ()).unwrap();
            assert_eq!(m.get(0x6_5000), want, "{carrier:?}");
        }
    }
}
