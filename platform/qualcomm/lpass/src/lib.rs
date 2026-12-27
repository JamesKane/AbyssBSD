// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_lpass`: the sound hardware beside a Qualcomm audio DSP ("low power audio subsystem"),
//! up to the WCD9385 sound chip on its SoundWire links. The chip drives the headphone jack.
//!
//! The hardware's power and clocks belong to the DSP. An access without them hangs the machine,
//! so the registers can be reached only through [`blocks::Powered`], which is what the DSP's
//! consent to all of them makes ([`blocks::Unpowered::power`]).
//!
//! What it does, once the DSP's sound service is ready: lets the chip out of reset, starts the
//! blocks' clocks ([`blocks`]) and the two links ([`soundwire`]), and reads which chip answers on
//! each. The chip's registers are behind the recording block's link; the playback block's carries
//! the samples. Nothing is played.
//!
//! FreeBSD has no driver for it. Behavior reference: the clean-room `qcom-sc8280xp` specification,
//! chapter 05 §3.4 and §5 to §7; the MIPI Alliance's SoundWire names for device registers.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod blocks;
mod driver;
pub mod soundwire;
#[cfg(test)]
mod tests;

pub use driver::{DRIVER, Lpass};
