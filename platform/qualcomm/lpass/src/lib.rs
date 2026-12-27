// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_lpass`: the sound hardware beside a Qualcomm audio DSP ("low power audio subsystem"),
//! with the WCD9385 sound chip on its SoundWire links, which drives the headphone jack.
//!
//! The hardware's power and clocks belong to the DSP. An access without them hangs the machine,
//! so the registers can be reached only through [`blocks::Powered`], which is what the DSP's
//! consent to all of them makes ([`blocks::Unpowered::power`]).
//!
//! What it does, once the DSP's sound service is ready: lets the chip out of reset, starts the
//! blocks' clocks ([`blocks`]) and the two links ([`soundwire`]), and reads which chip answers on
//! each. The chip's registers ([`chip`]) are behind the recording block's link; the playback
//! block's carries the samples. Then it adds the sound device ([`pcm`]), and while a program plays
//! it runs the DSP's graphs ([`route`]) and keeps them in sound ([`playback`]).
//!
//! When nothing plays, the links and the clocks stop. The chip then says by an interrupt that a
//! plug went into the jack or out of it; while they run, the driver looks once a second.
//!
//! FreeBSD has no driver for it. Behavior reference: the clean-room `qcom-sc8280xp` specification,
//! chapter 05 §3.4 and §4 to §8; the MIPI Alliance's SoundWire names for device registers; the
//! `audioreach-topology` project (Linaro, BSD-3-Clause,
//! <https://github.com/linux-msm/audioreach-topology>) for the board's graphs.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod blocks;
pub mod chip;
mod driver;
pub mod pcm;
pub mod playback;
pub mod route;
pub mod soundwire;
#[cfg(test)]
mod tests;

pub use driver::{DRIVER, Lpass};
pub use pcm::PCM;
