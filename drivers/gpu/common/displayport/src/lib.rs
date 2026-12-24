// SPDX-License-Identifier: BSD-2-Clause
//! DisplayPort, as far as it is the same for every transmitter: what a sink
//! says of itself, which link carries a mode, the messages on the side
//! channel, and link training.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod aux;
pub mod dpcd;
pub mod link;
pub mod train;

#[cfg(test)]
mod tests;
