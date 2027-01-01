// SPDX-License-Identifier: BSD-2-Clause
//! Qualcomm's Iris video codec (VPU 2.0) of the SC8280XP, without hardware: the order its
//! clocks and power domains are switched on and off in ([`power`]), and the queues its
//! firmware is spoken to through, with the first message ([`hfi`]).
//!
//! The codec and its clock controller are in the multimedia rail. **An access to either
//! while that rail is off resets the machine**, so [`power::up`] is for a caller that has
//! the rails voted up, and nothing here reads a register to find out whether it may.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/qcom-iris-vpu` (chapters 01 and 02).

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod hfi;
#[cfg(test)]
mod hfi_tests;
pub mod power;
#[cfg(test)]
mod tests;
