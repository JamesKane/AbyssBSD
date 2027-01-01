// SPDX-License-Identifier: BSD-2-Clause
//! The video codec the same ACPI device stands for (Iris, VPU 2.0): its power, switched by
//! hand (`dev.msm.N.video`), which ends with the codec saying its version.
//!
//! The codec and its clock controller reset the machine when touched without the multimedia
//! rail (docs/hardware/radxa-dragon-q8b/lessons.md §1). So nothing here is read or written
//! before the power manager answered both votes, and nothing after a start that was never
//! asked for.

use alloc::format;
use alloc::string::String;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};

use bus::{AttachCx, MmioGrant};
use qcom_iris::power::{self, Reg};
use qcom_rpmh::{Error, Rail};
use regs::Bytes;
use sched::Sleepable;
use sync::SpinLock;

/// Of the device's memory resources, the codec's registers.
const WINDOW: usize = 9;

/// The codec's power, as far as the driver made it so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// As boot firmware left it, or switched off again.
    Off,
    On,
    /// A step did not come, on the way up or down.
    Between,
}

pub(crate) struct Video {
    /// The codec's registers and the video clock controller's.
    regs: MmioGrant<Bytes>,
    /// The video block's clocks in the global clock controller.
    global: MmioGrant<Bytes>,
    pub(crate) state: SpinLock<State>,
    pub(crate) status: SpinLock<String>,
    /// Whether a start got as far as the clock controller: its registers may be read from
    /// then on, as the rails and the register bus clocks stay.
    reached: AtomicBool,
}

impl Video {
    /// Maps the codec's registers with its clock controller, and its bus clock, and touches
    /// none.
    /// Firmware's own code may name regions inside the codec's registers, as it does inside
    /// the graphics core's.
    pub(crate) fn new(cx: &mut AttachCx<'_>) -> Result<Self, &'static str> {
        let regs = cx
            .mmio_bytes_shared(WINDOW)
            .map_err(|_| "its registers cannot be mapped")?;
        if regs.len() < power::WINDOW {
            return Err("its register window is too small for its clock controller");
        }
        let (base, len) = power::GLOBAL_WINDOW;
        let global = cx
            .mmio_bytes_at(base, len)
            .map_err(|_| "its clocks in the global clock controller cannot be mapped")?;
        Ok(Self {
            regs,
            global,
            state: SpinLock::new(State::Off),
            status: SpinLock::new("off: never switched on".into()),
            reached: AtomicBool::new(false),
        })
    }

    fn place(&self, r: Reg) -> Option<(&MmioGrant<Bytes>, usize)> {
        let (grant, base, at, len) = match r {
            Reg::Global(at) => (&self.global, 0, at, self.global.len()),
            Reg::Clock(at) => (&self.regs, power::CLOCKS_AT, at, power::CLOCKS_LEN),
            Reg::Video(at) => (&self.regs, 0, at, power::VIDEO_LEN),
        };
        let at = at as usize;
        (at.checked_add(4)? <= len).then_some((grant, base + at))
    }

    /// Switches the codec on or off and says how that went.
    pub(crate) fn set(&self, s: &Sleepable, on: bool) -> String {
        let now = *self.state.lock();
        let (state, text) = match (now, on) {
            (State::On, true) => return "on already".into(),
            (State::Off, false) => return "off already".into(),
            (_, true) => self.up(s),
            (_, false) => match power::down(self) {
                Ok(()) => (State::Off, "off".into()),
                Err(e) => (State::Between, format!("not off: {} did not come", e.0)),
            },
        };
        *self.state.lock() = state;
        *self.status.lock() = text.clone();
        text
    }

    /// Raises the two rails the codec needs, and touches nothing of the codec. Says what did
    /// not go.
    pub(crate) fn rails(s: &Sleepable) -> Result<(), String> {
        let rails = [
            (Rail::Mx, power::MEMORY_RAIL, "the memories' rail"),
            (Rail::Mmcx, power::MULTIMEDIA_RAIL, "the multimedia rail"),
        ];
        for (rail, level, name) in rails {
            if let Err(e) = qcom_rpmh::raise(s, rail, level) {
                let why = match e {
                    Error::Refused(_) => "the Command DB has no such rail or level",
                    Error::Hardware(_) => "the request was not carried out",
                    Error::Failed => "an earlier request went unanswered",
                    Error::Absent => "no power manager to vote at",
                };
                return Err(format!("{name}: {why}"));
            }
        }
        Ok(())
    }

    fn up(&self, s: &Sleepable) -> (State, String) {
        if let Err(why) = Self::rails(s) {
            // Nothing of the codec was touched.
            return (*self.state.lock(), format!("not on: {why}"));
        }
        // As firmware, or an earlier start, left the register bus clocks.
        let (bus, reference) = power::register_clocks(self);
        bus::manager().log(format_args!(
            "msm: video codec: register bus clocks read {bus:#x} and {reference:#x} before"
        ));
        self.reached.store(true, Ordering::Release);
        match power::up(self) {
            Ok(version) => {
                let known = if version == power::SC8280XP_VERSION {
                    ""
                } else {
                    ", not the SC8280XP's"
                };
                (
                    State::On,
                    format!("on: wrapper version {version:#x}{known}"),
                )
            }
            Err(e) => (State::Between, format!("not on: {} did not come", e.0)),
        }
    }

    /// The registers that say how far the power is, once a start reached them.
    pub(crate) fn registers(&self, out: &mut String) {
        if !self.reached.load(Ordering::Acquire) {
            out.push_str("not read: the codec was never switched on");
            return;
        }
        for (name, v) in power::state(self) {
            let _ = write!(out, "{name} {v:#x}; ");
        }
    }

    /// Takes the power the driver gave, before it goes.
    pub(crate) fn stop(&self) {
        if *self.state.lock() != State::Off {
            let _ = power::down(self);
            *self.state.lock() = State::Off;
        }
    }
}

impl power::Io for Video {
    fn read(&self, r: Reg) -> u32 {
        // A register outside its window is not there.
        self.place(r).map_or(u32::MAX, |(g, at)| g.read32(at))
    }

    fn write(&self, r: Reg, v: u32) {
        if let Some((g, at)) = self.place(r) {
            g.write32(at, v);
        }
    }

    fn delay_us(&self, us: u32) {
        bus::manager().delay_us(u64::from(us));
    }

    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }
}
