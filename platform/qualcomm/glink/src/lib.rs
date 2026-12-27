// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_glink`: named channels to another processor of Qualcomm's SoCs ("GLINK"), over two
//! rings in the shared memory and a doorbell.
//!
//! The other processor offers its services as channels, each opened by name. This driver joins
//! the link once that processor runs, and keeps the list of the channels it announced
//! (`dev.qcom_glink.N.channels`). It opens one when the driver of a service, a child, asks for it
//! by name ([`Channels::open`]).
//!
//! - [`pipe`]: the two rings.
//! - [`link`]: the protocol, over the rings alone.
//! - `ports`: which driver has which channel.
//!
//! Two rules come from the Radxa Dragon Q8B's audio DSP, which otherwise stops answering on some
//! boots (docs/hardware/radxa-dragon-q8b/README.md §2.3): a channel is opened only after the
//! other side announced it, and never closed. So the driver cannot be detached once it joined.
//!
//! FreeBSD has no driver for it. Behavior reference: OpenBSD's `sys/dev/fdt/qcpas.c` (Patrick
//! Wildt, ISC licence); the clean-room `qcom-sc8280xp` specification (04 §5).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod driver;
pub mod link;
pub mod pipe;
mod ports;
#[cfg(test)]
mod tests;

pub use driver::{CLASS, Channels, DRIVER, Edge, Glink, Port};
pub use ports::Client;
