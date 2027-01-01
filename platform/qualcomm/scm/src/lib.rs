// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_scm`: Qualcomm's Secure Channel Manager, the calls into the secure world's firmware
//! that start its signed images (ACPI `QCOM04DD`).
//!
//! The driver issues no firmware call itself (docs/drivers/model.md §8.7). [`call`] holds the
//! calling convention and [`start`] the order an image is started in, both over a [`Monitor`]
//! that only the kernel implements; what drivers get is the kernel's [`Secure`], which offers
//! two harmless questions and the start of one processor. There is no way to stop one: that
//! needs a handshake with its firmware first, and without it the machine hangs
//! (docs/hardware/radxa-dragon-q8b/lessons.md).
//!
//! Behavior reference: the FreeBSD port's `sys/dev/qcom_scm/qcom_scm.c` (BSD-2-Clause) and
//! OpenBSD's `sys/dev/fdt/qcscm.c` (ISC), which agree on the function numbers and on how an
//! interrupted call goes on; the busy answer and the errors are the port's.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod call;
pub mod image;
pub mod start;
#[cfg(test)]
mod tests;

use alloc::string::String;
use core::sync::atomic::{AtomicBool, Ordering};

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx};
use devtree::ids::AcpiId;
use sched::Sleepable;
use sync::Once;

pub use call::{Call, Error, Monitor, Registers};
pub use start::{Peripheral, StartError, VideoProtection};

/// What the kernel lets drivers ask of the secure world.
pub trait Secure: Sync {
    /// Whether the firmware has `call`.
    fn available(&self, s: &Sleepable, call: Call) -> Result<bool, Error>;

    /// Whether the firmware says it can start `p`. Not to be relied on: firmware that says no
    /// has started it.
    fn supported(&self, s: &Sleepable, p: Peripheral) -> Result<bool, Error>;

    /// Starts `p` with a signed image: `metadata` (its pieces, in order) is the image's headers
    /// and hashes, `memory` the base and length of the memory set aside for it, and `load`
    /// copies the image there. It must leave that memory unmapped: the processor owns it from the
    /// next step on, and a CPU that touches it takes an error. A processor that runs cannot be
    /// started again, nor stopped.
    fn start(
        &self,
        s: &Sleepable,
        p: Peripheral,
        metadata: &[&[u8]],
        memory: (u64, u64),
        load: &mut dyn FnMut(),
    ) -> Result<(), StartError>;

    /// Lets the graphics processor's command processor write the table base of context bank
    /// `bank` of the graphics SMMU, which it does when it goes from one process's commands to
    /// another's. Only that register of that bank is opened, and nothing of the kernel's
    /// memory is named.
    fn allow_table_switches(&self, s: &Sleepable, bank: u8) -> Result<(), Error>;

    /// Tells the secure world which of the video codec's bus addresses are for protected
    /// content, after its processor was started. Only addresses of the codec's own address
    /// space are named, none of the kernel's memory. Returns the call's own answer.
    fn protect_video(&self, s: &Sleepable, p: VideoProtection) -> Result<u64, Error>;
}

static SECURE: Once<&'static dyn Secure> = Once::new();
/// Whether `qcom_scm0` found the firmware there and has not been detached.
static ATTACHED: AtomicBool = AtomicBool::new(false);

/// Gives the driver the kernel's calls, once, before drivers start.
pub fn set_secure(c: &'static dyn Secure) {
    let _ = SECURE.set(c);
}

/// The secure world, while `qcom_scm0` is attached.
#[must_use]
pub fn secure() -> Option<&'static dyn Secure> {
    // Acquire: pairs with the release in `start`.
    if ATTACHED.load(Ordering::Acquire) {
        SECURE.get().copied()
    } else {
        None
    }
}

/// `qcom_scm0`.
#[derive(Debug)]
pub struct Scm;

impl Driver for Scm {
    const NAME: &'static str = "qcom_scm";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM04DD")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm Secure Channel Manager".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let secure = SECURE.get().ok_or(AttachError::Decline)?;
        // Firmware with the 64-bit convention says that the question itself is available.
        match secure.available(cx.sleepable(), Call::IsCallAvailable) {
            Ok(true) => Ok(Self),
            _ => Err(AttachError::Device(
                "firmware lacks the 64-bit calling convention",
            )),
        }
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        if let (true, Some(secure)) = (bus::bootverbose(), SECURE.get()) {
            let (s, unit, m) = (cx.sleepable(), cx.unit(), bus::manager());
            for call in Call::ALL {
                m.log(format_args!(
                    "qcom_scm{unit}: {call:?}: {}",
                    answer(secure.available(s, call))
                ));
            }
            m.log(format_args!(
                "qcom_scm{unit}: starts the audio DSP: {}",
                answer(secure.supported(s, Peripheral::Adsp))
            ));
        }
        // Release: pairs with the acquire in `secure`.
        ATTACHED.store(true, Ordering::Release);
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: bus::StopReason) {
        ATTACHED.store(false, Ordering::Release);
    }
}

fn answer(r: Result<bool, Error>) -> &'static str {
    match r {
        Ok(true) => "yes",
        Ok(false) => "no",
        Err(_) => "refused",
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Scm>();
