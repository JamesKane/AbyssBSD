// SPDX-License-Identifier: BSD-2-Clause
//! High Definition Audio, as FreeBSD's `snd_hda` lays it out in the device
//! tree: `hdac` (the controller, on PCI), `hdacc` (a codec on its link), and
//! `hdaa` (the codec's audio function group). `hdac` attaches on PCI, and on
//! ACPI for the CIX Sky1's controller.
//!
//! This is the controller and the codec's graph. Streams, the mixer and the
//! `pcm` devices wait for the sound engine (docs/devices/audio.md §7.2).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod audio;
mod codec;
mod commit;
mod controller;
mod jack;
mod names;
mod sky1;
mod tone;
mod tree;

pub use audio::HDAPCM;
pub use codec::{HDAA, HDACC, tone_test};
pub use controller::{HDAC, HDAC_SKY1};
pub use tone::Report;
