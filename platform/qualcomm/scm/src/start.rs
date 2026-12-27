// SPDX-License-Identifier: BSD-2-Clause
//! Starting a processor with a signed image (the peripheral authentication service).
//!
//! The order matters for more than the result. An image has addresses of its own, and the
//! memory at them may be the kernel's: on the Radxa Dragon Q8B the audio DSP's are partly
//! ordinary memory. So the firmware is told where the image is before it is asked to take that
//! memory over, and [`start`] is the only way to ask.

use crate::call::{Arg, Call, Error, Monitor, call, call_checked};

/// A processor the secure world starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Peripheral {
    /// The audio DSP.
    Adsp,
}

impl Peripheral {
    /// Its number in the service.
    #[must_use]
    pub const fn id(self) -> u64 {
        match self {
            Self::Adsp => 1,
        }
    }
}

/// Why a processor was not started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// It runs already.
    Running,
    /// The firmware was asked to let it run before and refused, and may hold its memory: only a
    /// reset of the machine makes another start safe.
    Spent,
    /// The memory to load it to is not what the firmware map sets aside.
    Memory,
    /// The metadata is empty or too large, or there is no memory for it.
    Metadata,
    /// The firmware refused this step.
    Refused(Call, Error),
}

/// Asks whether the firmware has `which`.
///
/// # Errors
/// The firmware's status.
pub fn available(m: &dyn Monitor, which: Call) -> Result<bool, Error> {
    let [yes, ..] = call(m, Call::IsCallAvailable, &[Arg::Value(which.asked())])?;
    Ok(yes != 0)
}

/// Asks whether the firmware can start `p`.
///
/// # Errors
/// The firmware's status.
pub fn supported(m: &dyn Monitor, p: Peripheral) -> Result<bool, Error> {
    let [yes, ..] = call(m, Call::IsSupported, &[Arg::Value(p.id())])?;
    Ok(yes != 0)
}

/// Starts `p`: gives the firmware the metadata at physical address `metadata`, says that the
/// image is at `memory` (base and length), has `load` copy it there, and has the firmware check
/// it and let the processor run. The first refusal ends it, with the processor still held.
///
/// # Errors
/// The step that was refused, and the firmware's status.
pub fn start(
    m: &dyn Monitor,
    p: Peripheral,
    metadata: u64,
    memory: (u64, u64),
    load: &mut dyn FnMut(),
) -> Result<(), StartError> {
    let id = Arg::Value(p.id());
    let step = |which, args: &[Arg]| {
        call_checked(m, which, args).map_err(|e| StartError::Refused(which, e))
    };
    step(Call::InitImage, &[id, Arg::Buffer(metadata)])?;
    step(
        Call::MemorySetup,
        &[id, Arg::Value(memory.0), Arg::Value(memory.1)],
    )?;
    load();
    step(Call::AuthenticateAndReset, &[id])
}
