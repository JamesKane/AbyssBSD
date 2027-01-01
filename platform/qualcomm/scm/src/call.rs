// SPDX-License-Identifier: BSD-2-Clause
//! One call: the function number and the argument description, and the answers that mean "go
//! on" or "later" rather than a result.

/// `x0` to `x7`, before and after a call.
pub type Registers = [u64; 8];

/// What makes the calls. Only the kernel has one.
pub trait Monitor {
    /// One `smc` with `regs`; the registers after it.
    fn smc(&self, regs: &Registers) -> Registers;
    /// Sleeps for `ms` milliseconds.
    fn pause(&self, ms: u64);
}

/// The calls made: a service and a command of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Whether the firmware has a call.
    IsCallAvailable,
    /// Takes an image's metadata.
    InitImage,
    /// Says where the image is loaded.
    MemorySetup,
    /// Checks the loaded image and starts its processor.
    AuthenticateAndReset,
    /// Whether the firmware can start a processor.
    IsSupported,
    /// Opens a context bank's table base of the graphics SMMU to the graphics processor.
    AllowTableSwitches,
    /// Says which of the video codec's bus addresses are for protected content.
    ProtectVideo,
}

impl Call {
    /// Every call.
    pub const ALL: [Self; 7] = [
        Self::IsCallAvailable,
        Self::InitImage,
        Self::MemorySetup,
        Self::AuthenticateAndReset,
        Self::IsSupported,
        Self::AllowTableSwitches,
        Self::ProtectVideo,
    ];

    /// The service and the command.
    const fn number(self) -> u64 {
        let (service, command) = match self {
            Self::IsCallAvailable => (0x06, 0x01),
            Self::InitImage => (0x02, 0x01),
            Self::MemorySetup => (0x02, 0x02),
            Self::AuthenticateAndReset => (0x02, 0x05),
            Self::IsSupported => (0x02, 0x07),
            Self::AllowTableSwitches => (0x0C, 0x1B),
            Self::ProtectVideo => (0x0C, 0x08),
        };
        service << 8 | command
    }

    /// As [`Call::IsCallAvailable`] is asked about it: the function without the convention's
    /// bits (30 and 31).
    #[must_use]
    pub const fn asked(self) -> u64 {
        SILICON_PROVIDER | self.number()
    }

    /// The function, `x0`: a yielding call (bit 31 clear) with 64-bit registers.
    #[must_use]
    pub const fn function(self) -> u64 {
        1 << 30 | self.asked()
    }
}

/// The owner field of the SMC Calling Convention: the silicon provider's services.
const SILICON_PROVIDER: u64 = 2 << 24;

/// An argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    /// A value.
    Value(u64),
    /// The physical address of memory the firmware may read and write.
    Buffer(u64),
}

/// Why a call gave no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// An argument the firmware does not take.
    Argument,
    /// An address the firmware does not take.
    Address,
    /// A call the firmware does not have.
    Unsupported,
    /// The firmware is out of memory.
    NoMemory,
    /// The firmware stayed busy.
    Busy,
    /// Another status (`x0`), or the call's own (`x1`).
    Status(i32),
}

/// `x0`: the call was interrupted, and goes on when made again.
const INTERRUPTED: i32 = 1;
/// `x0`: the firmware is busy with something else.
const BUSY: i32 = -12;

/// How often a busy firmware is asked again, and after how long.
pub(crate) const BUSY_RETRIES: u32 = 20;
const BUSY_WAIT_MS: u64 = 30;
/// Interruptions in a row after which a call lets others have the CPU for a while each time.
pub(crate) const PATIENCE: u32 = 1000;

/// Makes `call`. Returns `x1` to `x3`.
///
/// An interrupted call is gone on with until it ends, however long that takes: the firmware
/// holds its state, and takes no other call until it is done.
///
/// # Errors
/// The firmware's status.
pub fn call(m: &dyn Monitor, call: Call, args: &[Arg]) -> Result<[u64; 3], Error> {
    let regs = registers(call, args).ok_or(Error::Argument)?;
    let mut tries = 0;
    loop {
        let out = to_the_end(m, regs);
        match status(&out) {
            0 => return Ok([out[1], out[2], out[3]]),
            BUSY if tries < BUSY_RETRIES => {
                tries += 1;
                m.pause(BUSY_WAIT_MS);
            }
            BUSY => return Err(Error::Busy),
            -2 => return Err(Error::Argument),
            -3 => return Err(Error::Address),
            -4 => return Err(Error::Unsupported),
            -5 => return Err(Error::NoMemory),
            other => return Err(Error::Status(other)),
        }
    }
}

/// [`call`] for one whose own status, in `x1`, is 0 when it did what was asked.
///
/// # Errors
/// The firmware's status, or the call's.
pub fn call_checked(m: &dyn Monitor, which: Call, args: &[Arg]) -> Result<(), Error> {
    let [own, ..] = call(m, which, args)?;
    if own == 0 {
        Ok(())
    } else {
        #[expect(clippy::cast_possible_truncation, reason = "shown only")]
        Err(Error::Status(own as i32))
    }
}

/// A call's status: the low half of `x0`, whatever the firmware leaves in the upper.
fn status(out: &Registers) -> i32 {
    #[expect(clippy::cast_possible_truncation, reason = "32 bits wide")]
    let status = out[0] as i32;
    status
}

/// The registers of `call`: the function, how many arguments there are and which are buffers,
/// and the arguments. `None` for more than the four that go in registers.
fn registers(call: Call, args: &[Arg]) -> Option<Registers> {
    let mut regs = [0; 8];
    regs[0] = call.function();
    regs[1] = args.len() as u64;
    for (i, a) in args.iter().enumerate() {
        let slot = regs.get_mut(2..6)?.get_mut(i)?;
        let kind: u64 = match *a {
            Arg::Value(v) => {
                *slot = v;
                0
            }
            Arg::Buffer(pa) => {
                *slot = pa;
                2
            }
        };
        regs[1] |= kind << (4 + 2 * i);
    }
    Some(regs)
}

/// Makes the call in `regs`, going on with it as long as it is interrupted: `x0` then has that
/// status again, `x6` what the firmware knows the call by, and the rest what they had.
fn to_the_end(m: &dyn Monitor, mut regs: Registers) -> Registers {
    let mut interruptions = 0u32;
    loop {
        let out = m.smc(&regs);
        if status(&out) != INTERRUPTED {
            return out;
        }
        regs[0] = u64::from(INTERRUPTED.unsigned_abs());
        regs[6] = out[6];
        interruptions = interruptions.saturating_add(1);
        if interruptions > PATIENCE {
            m.pause(1);
        }
    }
}
