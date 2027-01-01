// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_rpmh`: votes for the power rails of Qualcomm's power manager (RPMh), through the
//! coordinator the operating system's requests go to. No ACPI device stands for it: it is the
//! business of Windows' power engine, and the platform's description names its registers.
//!
//! [`hw`] holds a request's way through the registers and [`rails`] what is asked of each
//! rail; the driver has the Command DB, which says where each resource is, and gives it to
//! the drivers that tell their own hardware of the same resources ([`table`]).
//!
//! It raises rails and never lowers one ([`rails`]), takes no votes for the hardware's sleep
//! and wake-up sequences, which this system's CPUs never start, and waits for an answer by
//! reading, as votes are rare.
//!
//! Behavior reference: the clean-room specification in
//! `~/Projects/OS/chinese-wall/specs/qcom-sc8280xp` (chapter 03 §3 and §4).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod bandwidth;
pub mod hw;
pub mod rails;
#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx};
use regs::Bytes;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;

pub use rails::Rail;

/// The Command DB: where boot firmware leaves it, and how much of it is read.
pub const COMMAND_DB: (u64, u64) = (0x8086_0000, 0x2000);

/// Why a rail was not raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Refused(rails::Refused),
    Hardware(hw::Error),
    /// An earlier request went unanswered, and none is sent after it.
    Failed,
    /// `qcom_rpmh0` is not attached.
    Absent,
    /// The Command DB has no such bus clock manager.
    NoManager(&'static str),
}

static COORDINATOR: SpinLock<Option<Arc<Coordinator>>> = SpinLock::new(None);

fn coordinator() -> Option<Arc<Coordinator>> {
    COORDINATOR.lock().clone()
}

/// Has `rail` at `level` or above, and returns when it is. The vote stays for good.
pub fn raise(s: &Sleepable, rail: Rail, level: u16) -> Result<(), Error> {
    coordinator().ok_or(Error::Absent)?.raise(s, rail, level)
}

/// Votes `kbps` of bandwidth, average and peak, for the video codec's traffic to memory, at
/// the one bus clock manager the codec alone uses ([`bandwidth::VIDEO_OWN`]); 0 takes the vote
/// back. Returns when the power manager has answered.
pub fn video_bandwidth(s: &Sleepable, kbps: u64) -> Result<(), Error> {
    coordinator()
        .ok_or(Error::Absent)?
        .bandwidth(s, bandwidth::VIDEO_OWN, kbps)
}

/// The Command DB's bytes, while `qcom_rpmh0` is attached.
#[must_use]
pub fn table() -> Option<Vec<u8>> {
    Some(coordinator()?.table.clone())
}

/// One request at a time. Held by a driver that raises a rail, above its own locks.
static REQUEST: LockClass = LockClass::new("rpmh request", 263);

struct Window(MmioGrant<Bytes>);

impl hw::Io for Window {
    fn read(&self, at: usize) -> u32 {
        self.0.read32(at)
    }
    fn write(&self, at: usize, v: u32) {
        self.0.write32(at, v);
    }
    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }
}

struct State {
    rails: rails::Rails,
    failed: bool,
}

struct Coordinator {
    unit: u32,
    regs: Window,
    table: Vec<u8>,
    state: Mutex<State>,
}

impl Coordinator {
    fn bandwidth(&self, s: &Sleepable, path: &[bandwidth::Ask], kbps: u64) -> Result<(), Error> {
        let table = qcom_cmddb::Table::new(&self.table).map_err(|_| Error::Absent)?;
        let find = |name: &str| bandwidth::Manager::find(&table, name);
        let commands = bandwidth::commands(path, kbps, kbps, &find)
            .map_err(|unknown| Error::NoManager(unknown.0))?;
        let mut state = self.state.lock(s);
        if state.failed {
            return Err(Error::Failed);
        }
        let sent = hw::send(&self.regs, &commands);
        for c in &commands {
            bus::manager().log(format_args!(
                "qcom_rpmh{}: bus bandwidth of {kbps} kB/s: {:#x} to {:#x}: {}",
                self.unit,
                c.data,
                c.addr,
                match sent {
                    Ok(()) => "done",
                    Err(hw::Error::Silent) => "no answer; no more requests are sent",
                    Err(_) => "not sent",
                },
            ));
        }
        sent.map_err(|e| {
            state.failed |= e == hw::Error::Silent;
            Error::Hardware(e)
        })
    }

    fn raise(&self, s: &Sleepable, rail: Rail, level: u16) -> Result<(), Error> {
        let mut state = self.state.lock(s);
        if state.failed {
            return Err(Error::Failed);
        }
        let Some((command, index)) = state.rails.raise(rail, level).map_err(Error::Refused)? else {
            return Ok(());
        };
        let sent = hw::send(&self.regs, &[command]);
        bus::manager().log(format_args!(
            "qcom_rpmh{}: {} to level {level} or above (index {index} at {:#x}): {}",
            self.unit,
            rail.name(),
            command.addr,
            match sent {
                Ok(()) => "done",
                Err(hw::Error::Silent) => "no answer; no more requests are sent",
                Err(_) => "not sent",
            },
        ));
        match sent {
            Ok(()) => {
                state.rails.sent(rail, index);
                Ok(())
            }
            Err(e) => {
                state.failed |= e == hw::Error::Silent;
                Err(Error::Hardware(e))
            }
        }
    }
}

/// `qcom_rpmh0`.
pub struct Rpmh {
    coordinator: Arc<Coordinator>,
    version: (u32, u32),
}

impl core::fmt::Debug for Rpmh {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Rpmh")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl Driver for Rpmh {
    const NAME: &'static str = "qcom_rpmh";
    const IDS: Ids = Ids::Nexus(&["rpmh"]);

    fn describe(_: &Ident) -> String {
        "Qualcomm RPMh power manager votes".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let regs = cx.mmio_bytes(0)?;
        if regs.len() < hw::WINDOW {
            return Err(AttachError::Device("register window too small"));
        }
        let regs = Window(regs);
        let version = hw::version(&regs)
            .map_err(|_| AttachError::Device("not the register layout of version 2"))?;
        let db = cx
            .mmio_bytes_at(COMMAND_DB.0, COMMAND_DB.1)
            .map_err(|_| AttachError::Device("the Command DB cannot be mapped"))?;
        let table: Vec<u8> = (0..db.len()).map(|i| db.read8(i)).collect();
        let rails = rails::Rails::new(
            &qcom_cmddb::Table::new(&table)
                .map_err(|_| AttachError::Device("the Command DB is not well formed"))?,
        );
        Ok(Self {
            coordinator: Arc::new(Coordinator {
                unit: cx.unit(),
                regs,
                table,
                state: Mutex::new(
                    &REQUEST,
                    State {
                        rails,
                        failed: false,
                    },
                ),
            }),
            version,
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let (m, unit) = (bus::manager(), self.coordinator.unit);
        m.log(format_args!(
            "qcom_rpmh{unit}: version {}.{}",
            self.version.0, self.version.1
        ));
        let state = self.coordinator.state.lock(cx.sleepable());
        for rail in Rail::ALL {
            match state.rails.known(rail) {
                Some((addr, levels)) => m.log(format_args!(
                    "qcom_rpmh{unit}: {} at {addr:#x}, levels {:?}",
                    rail.name(),
                    levels.as_slice()
                )),
                None => m.log(format_args!(
                    "qcom_rpmh{unit}: the Command DB lists no rail {}",
                    rail.name()
                )),
            }
        }
        drop(state);
        *COORDINATOR.lock() = Some(self.coordinator.clone());
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: bus::StopReason) {
        // What was voted stays: the hardware that was given power may still run.
        *COORDINATOR.lock() = None;
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Rpmh>();
