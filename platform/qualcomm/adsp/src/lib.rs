// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_adsp`: starts the audio DSP of Qualcomm's SoCs (ACPI `QCOM061B`) with the board's
//! signed firmware. On the Radxa Dragon Q8B that firmware runs the fan, which is at full speed
//! until then.
//!
//! The platform description gives the device the memory set aside for the DSP, the registers of
//! the sound hardware, which go on to the driver of the DSP's sound service, and, in the
//! property `firmware-name`, the image's name in linux-firmware. The image is read once the root
//! file system is mounted and `qcom_scm0` is there, copied to that memory, and started by the
//! secure world ([`qcom_scm::Secure::start`]).
//!
//! Once it runs, its child `qcom_glink0` joins the message link that the DSP's services are
//! reached by. Nothing here hears of a crash of its firmware. Nor can it be stopped, which needs
//! a handshake; the driver stays attached while it runs, and it runs until the machine is reset.
//!
//! Behavior reference: the FreeBSD port's `sys/dev/qcom_adsp/qcom_adsp.c` (BSD-2-Clause);
//! OpenBSD's `sys/dev/fdt/qcpas.c` (ISC).

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod image;
#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, MmioGrant, Resource, StartCx,
    StopCx, StopReason,
};
use devtree::ids::AcpiId;
use qcom_glink::Edge;
use qcom_ipcc::doorbell::Signal;
use qcom_scm::{Peripheral, Secure, StartError};
use regs::Bytes;
use sched::{Sleepable, Thread, WaitQueue};
use sync::{Once, SpinLock};
use sysctl::Number;

/// What the driver needs of the kernel besides the secure world.
pub trait Files: Sync {
    /// Whether the root file system is mounted.
    fn mounted(&self) -> bool;
    /// The firmware image `name`, as `firmware(9)` finds it.
    fn read(&self, s: &Sleepable, name: &str) -> Result<Vec<u8>, Errno>;
}

static FILES: Once<&'static dyn Files> = Once::new();

/// Gives the driver the kernel's files, once, before drivers start.
pub fn set_files(f: &'static dyn Files) {
    let _ = FILES.set(f);
}

/// How long `qcom_scm0` is waited for once the root file system is mounted, in seconds.
const SCM_WAIT: u32 = 60;
const SECOND_NS: u64 = 1_000_000_000;

/// The DSP's number in the shared memory, and its doorbell for the message rings.
const HOST: u16 = 2;
const SIGNAL: Signal = Signal { client: 3, id: 0 };

/// How far the start got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// For the root file system or `qcom_scm0`.
    Waiting,
    Starting,
    Running,
    /// And why, which is logged too.
    Failed(&'static str),
    /// Detached before it began.
    Stopped,
}

impl State {
    const fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting for the root filesystem or SCM",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Failed(_) => "failed",
            Self::Stopped => "stopped",
        }
    }
}

/// The DSP's memory, mapped.
struct Window(MmioGrant<Bytes>);

impl image::Memory for Window {
    fn write8(&self, at: usize, v: u8) {
        self.0.write8(at, v);
    }
    fn write64(&self, at: usize, v: u64) {
        self.0.write64(at, v);
    }
}

struct Dsp {
    unit: u32,
    firmware: String,
    state: SpinLock<State>,
    /// Woken when the driver stops.
    wake: WaitQueue,
    /// The memory, until the image is in it.
    memory: SpinLock<Option<Window>>,
    /// The message link, for the child that joins it.
    edge: Arc<Edge>,
}

impl Dsp {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("qcom_adsp{}: {what}", self.unit));
    }

    fn stopped(&self) -> bool {
        *self.state.lock() == State::Stopped
    }

    /// Goes on to `Starting`, unless the driver stopped.
    fn begin(&self) -> bool {
        let mut state = self.state.lock();
        if *state != State::Waiting {
            return false;
        }
        *state = State::Starting;
        true
    }

    /// The thread: waits, then starts the DSP once.
    fn run(&self, s: &Sleepable) {
        let mut scm_wait = SCM_WAIT;
        loop {
            if self.stopped() {
                return;
            }
            if FILES.get().is_some_and(|f| f.mounted()) {
                if qcom_scm::secure().is_some() || scm_wait == 0 {
                    break;
                }
                scm_wait -= 1;
            }
            bus::manager().wait_timeout(s, &self.wake, &mut || self.stopped(), SECOND_NS);
        }
        if !self.begin() {
            return;
        }
        let end = match self.boot(s) {
            Ok(()) => {
                self.log(format_args!("running {}", self.firmware));
                self.edge.started();
                State::Running
            }
            Err(why) => State::Failed(why),
        };
        *self.state.lock() = end;
    }

    /// Starts the DSP. One that runs already is as good: a forced detach leaves it so.
    fn boot(&self, s: &Sleepable) -> Result<(), &'static str> {
        let fail = |why: &'static str| {
            self.log(format_args!("not started: {why}"));
            why
        };
        let secure: &dyn Secure =
            qcom_scm::secure().ok_or_else(|| fail("no Secure Channel Manager"))?;
        let files = FILES.get().ok_or_else(|| fail("no files"))?;
        let file = files.read(s, &self.firmware).map_err(|e| {
            self.log(format_args!("firmware {}: {e:?}", self.firmware));
            "no firmware"
        })?;
        // Taken in its own statement: unmapping it may sleep.
        let window = self.memory.lock().take();
        let window = window.ok_or_else(|| fail("no memory"))?;
        let image = image::parse(&file, window.0.len() as u64).map_err(|e| fail(e.0))?;
        let memory = (window.0.phys(), image.len);
        let mut window = Some(window);
        let started = secure.start(
            s,
            Peripheral::Adsp,
            &image.metadata,
            memory,
            // Unmapped before the DSP owns it: it is not the CPU's to touch after.
            &mut || {
                if let Some(w) = window.take() {
                    image::load(&image, &w);
                }
            },
        );
        started.or_else(|e| match e {
            StartError::Refused(step, e) => {
                self.log(format_args!("not started: {step:?} refused: {e:?}"));
                Err("refused by the secure world")
            }
            StartError::Running => Ok(()),
            StartError::Spent => Err(fail("refused before; restart the machine first")),
            StartError::Memory => Err(fail("its memory is not reserved")),
            StartError::Metadata => Err(fail("metadata too large")),
        })
    }
}

/// `qcom_adsp0`.
pub struct Adsp {
    dsp: Arc<Dsp>,
    /// The sound hardware, which belongs to the DSP's service.
    sound: Vec<Resource>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl core::fmt::Debug for Adsp {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Adsp")
            .field("state", &*self.dsp.state.lock())
            .finish_non_exhaustive()
    }
}

impl Driver for Adsp {
    const NAME: &'static str = "qcom_adsp";
    const IDS: Ids = Ids::Acpi(&[AcpiId::new("QCOM061B")]);

    fn describe(_: &Ident) -> String {
        "Qualcomm audio DSP".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let node = cx
            .bus_data::<acpi::AcpiDevice>()
            .ok_or(AttachError::Decline)?
            .node;
        let svc = acpi::service().ok_or(AttachError::Decline)?;
        let name = svc.run(cx.sleepable(), move |i, h| {
            acpi::properties::property(i, h, node, "firmware-name")
        });
        // Signed for one maker's boards: there is no name to guess.
        let Some(aml::Value::String(firmware)) = name else {
            return Err(AttachError::Device("no firmware known for this board"));
        };
        // The first window and the first interrupt are the DSP's own.
        let all = cx.resources().iter().copied();
        let windows = all.clone().filter(|r| matches!(r, Resource::Memory { .. }));
        let lines = all.filter(|r| matches!(r, Resource::Irq { .. }));
        Ok(Self {
            sound: windows.skip(1).chain(lines.skip(1)).collect(),
            dsp: Arc::new(Dsp {
                unit: cx.unit(),
                firmware,
                state: SpinLock::new(State::Waiting),
                wake: WaitQueue::new(),
                memory: SpinLock::new(Some(Window(cx.mmio_bytes(0)?))),
                edge: Arc::new(Edge::new(
                    "audio DSP",
                    HOST,
                    SIGNAL,
                    (qcom_spf::CLASS, qcom_spf::DESC),
                )),
            }),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let dsp = Arc::clone(&self.dsp);
        let thread = sched::spawn("qcom_adsp", sched::Priority::KERNEL, move |s| dsp.run(s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
        let link = cx.add_child(
            Ident::AcpiChild {
                class: qcom_glink::CLASS,
                desc: "Qualcomm GLINK channels",
            },
            Some(Arc::clone(&self.dsp.edge) as Arc<dyn Any + Send + Sync>),
            self.sound.clone(),
        );
        cx.hand_on_lines(link);
        let unit = self.dsp.unit;
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let dsp = Arc::clone(&self.dsp);
            let _ = t.add_query(
                node,
                Number::Auto,
                "state",
                "The DSP's state",
                ctltype::STRING | ctlflag::RD | ctlflag::MPSAFE,
                "A",
                Arc::new(move |written, out| {
                    if written.is_some() {
                        return Err(Errno::EPERM);
                    }
                    let state = *dsp.state.lock();
                    out.extend_from_slice(state.name().as_bytes());
                    if let State::Failed(why) = state {
                        out.extend_from_slice(b" (");
                        out.extend_from_slice(why.as_bytes());
                        out.push(b')');
                    }
                    out.push(0);
                    Ok(())
                }),
            );
        });
        Ok(())
    }

    fn may_detach(&self) -> Result<(), Busy> {
        match *self.dsp.state.lock() {
            State::Starting | State::Running => Err(Busy),
            State::Waiting | State::Failed(_) | State::Stopped => Ok(()),
        }
    }

    fn stop(&self, cx: &mut StopCx<'_>, why: StopReason) {
        {
            let mut state = self.dsp.state.lock();
            if *state == State::Waiting {
                *state = State::Stopped;
            }
        }
        self.dsp.wake.wake_all();
        // A start under way ends first, but a machine going down does not wait for the secure
        // world. A DSP that runs goes on doing so, in memory that is its own.
        let thread = self.thread.lock().take();
        if let Some(t) = thread.filter(|_| why != StopReason::Shutdown) {
            t.join(cx.sleepable());
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Adsp>();
