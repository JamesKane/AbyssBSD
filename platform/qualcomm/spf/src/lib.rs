// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_spf`: the sound service of a Qualcomm audio DSP, the "signal processing framework".
//!
//! The DSP runs its sound code in a domain of its own, which starts later than the DSP and can
//! stop without it. Two of the link's channels lead there:
//!
//! - `IPCRTR` carries small packets between numbered ports ([`qrtr`]), and on those the
//!   messages ([`qmi`]) of the DSP's service registry, which says when the domain is up
//!   ([`domain`]).
//! - `adsp_apps` carries the commands to the sound service ([`gpr`]): to its manager, and to
//!   the keeper of the sound hardware's clocks ([`resource`]).
//!
//! What is too large for a message lies in memory both sides reach ([`memory`]), as does the sound
//! that a graph of the DSP's modules plays ([`graph`]).
//!
//! The second channel is opened only once the domain is up: the Radxa Dragon Q8B's DSP stops
//! answering on some boots if it is sent commands before (docs/hardware/radxa-dragon-q8b/README.md
//! §2.3).
//!
//! FreeBSD has no driver for it. Behavior reference: Qualcomm's AudioReach headers
//! `gpr_packet.h`, `gpr_msg_if.h`, `apm_api.h`, `apm_memmap_api.h`, `apm_sub_graph_api.h`,
//! `apm_container_api.h`, `apm_module_api.h`, `wr_sh_mem_ep_api.h`, `prm_api.h`, `hw_core_api.h` and
//! `audio_hw_clk_api.h` (BSD-3-Clause, <https://github.com/AudioReach>); OpenBSD's
//! `sys/dev/ic/qwx.c` and `qwxreg.h` (Stefan Sperling, ISC, and Qualcomm Innovation Center,
//! BSD-3-Clause-Clear) for the router and its messages; the clean-room `qcom-sc8280xp`
//! specification (04 §6.2) for the registry's messages.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod domain;
mod driver;
pub mod gpr;
pub mod graph;
pub mod memory;
pub mod qmi;
pub mod qrtr;
pub mod resource;
#[cfg(test)]
mod tests;

pub use driver::{CLASS, DESC, DRIVER, HARDWARE, Listener, QcomSpf, Spf};

/// The little-endian word at `at`.
fn word(b: &[u8], at: usize) -> Option<u32> {
    let w = b.get(at..)?.first_chunk()?;
    Some(u32::from_le_bytes(*w))
}

fn half(b: &[u8], at: usize) -> Option<u16> {
    let h = b.get(at..)?.first_chunk()?;
    Some(u16::from_le_bytes(*h))
}

fn bytes(words: &[u32]) -> alloc::vec::Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}
