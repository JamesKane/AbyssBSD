// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_lpassN`: brings the sound chip up once the DSP is ready.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::gpio::{GpioPins, PinMode, Pull};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, MmioGrant, StartCx, StopCx,
    StopReason,
};
use qcom_spf::Spf;
use qcom_spf::gpr::Error;
use qcom_spf::resource::Resource;
use regs::Bytes;
use sched::{Sleepable, Thread};
use sync::SpinLock;
use sysctl::Number;

use crate::blocks::{BLOCKS, Block, Io, Trouble, Unpowered};
use crate::soundwire::{DeviceId, Link, PLAYBACK, RECORDING};

/// The WCD9380 and WCD9385: Qualcomm's number among SoundWire makers, and the part's.
const CHIP: (u16, u16) = (0x0217, 0x010d);

/// How long the chip is held in reset, and then left alone.
const RESET_MS: u64 = 20;
/// How often a supply is asked for when the DSP does not answer.
const TRIES: u32 = 3;

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// For the DSP's sound service.
    Waiting,
    /// Powering the hardware up.
    Starting,
    /// The chip answers: its identities on the recording and the playback block's link.
    Found(DeviceId, DeviceId),
    /// Something else answers there.
    Unknown(DeviceId, DeviceId),
    /// What the controller saw and what the device says differ.
    Unsure(DeviceId, DeviceId),
    NoReset,
    Failed(&'static str, Trouble),
}

struct Shared {
    unit: u32,
    spf: Arc<Spf>,
    windows: [MmioGrant<Bytes>; BLOCKS],
    reset: GpioPins,
    state: SpinLock<State>,
    stop: AtomicBool,
}

/// The windows, while a thread that may sleep uses them.
struct Registers<'a>(&'a Shared, &'a Sleepable);

impl Io for Registers<'_> {
    fn read(&self, block: Block, at: usize) -> u32 {
        self.0.windows[block as usize].read32(at)
    }

    fn write(&self, block: Block, at: usize, v: u32) {
        self.0.windows[block as usize].write32(at, v);
    }

    fn wait_us(&self, us: u64) {
        if us < 1000 {
            bus::manager().delay_us(us);
        } else {
            bus::manager().sleep_ms(self.1, us.div_ceil(1000));
        }
    }

    fn alive(&self) -> bool {
        self.0.spf.is_ready()
    }
}

impl Shared {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("qcom_lpass{}: {what}", self.unit));
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn run(&self, s: &Sleepable) {
        if !self.spf.wait_ready(s, &|| self.stopping()) || self.stopping() {
            return;
        }
        *self.state.lock() = State::Starting;
        let state = self.bring_up(s);
        *self.state.lock() = state;
        let mut text = Vec::new();
        self.describe(&mut text);
        self.log(format_args!("{}", String::from_utf8_lossy(&text)));
    }

    /// Lets the chip out of reset, once and before its links have clocks.
    fn reset_chip(&self, s: &Sleepable) -> Result<(), bus::provider::ProviderError> {
        let low = PinMode::Output { high: false };
        self.reset.configure(s, 0, low, Pull::None)?;
        bus::manager().sleep_ms(s, RESET_MS);
        self.reset.set(s, 0, true)?;
        bus::manager().sleep_ms(s, RESET_MS);
        Ok(())
    }

    /// Asks for a supply again if the DSP did not answer, as it does not on some boots. It may
    /// count such a request; none is ever given back.
    fn request(&self, s: &Sleepable, what: Resource) -> Result<(), Error> {
        for _ in 1..TRIES {
            match self.spf.request(s, what) {
                Err(Error::Timeout) => {}
                other => return other,
            }
        }
        self.spf.request(s, what)
    }

    fn bring_up(&self, s: &Sleepable) -> State {
        if self.reset_chip(s).is_err() {
            return State::NoReset;
        }
        let hw = Unpowered::new(Registers(self, s));
        let hw = match hw.power(|r| self.request(s, r)) {
            Ok(hw) => hw,
            Err(e) => return State::Failed("power", e),
        };
        if let Err(e) = hw.start_clocks() {
            return State::Failed("clocks", e);
        }
        let mut ids = [None; 2];
        let links = [("recording link", &RECORDING), ("playback link", &PLAYBACK)];
        for (id, (name, place)) in ids.iter_mut().zip(links) {
            let both = Link::start(&hw, place).and_then(|l| Ok((l.device()?, l.ask_device()?)));
            match both {
                Ok((seen, told)) if seen != told => return State::Unsure(seen, told),
                Ok((seen, _)) => *id = Some(seen),
                Err(e) => return State::Failed(name, e),
            }
        }
        match ids {
            [Some(a), Some(b)] if [a, b].iter().all(|i| (i.maker(), i.part()) == CHIP) => {
                State::Found(a, b)
            }
            [Some(a), Some(b)] => State::Unknown(a, b),
            _ => State::Starting,
        }
    }

    fn describe(&self, out: &mut Vec<u8>) {
        let text = match *self.state.lock() {
            State::Waiting => "waiting for the DSP's sound service".into(),
            State::Starting => "starting".into(),
            State::Found(a, b) => alloc::format!("WCD938x sound chip, {a} and {b}"),
            State::Unknown(a, b) => alloc::format!("unknown sound chip, {a} and {b}"),
            State::Unsure(a, b) => alloc::format!("the sound chip is {a}, but says {b}"),
            State::NoReset => "the sound chip's reset pin cannot be driven".into(),
            State::Failed(what, e) => alloc::format!("{what} failed: {e:?}"),
        };
        out.extend_from_slice(text.as_bytes());
    }
}

/// `qcom_lpassN`.
pub struct Lpass {
    shared: Arc<Shared>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl core::fmt::Debug for Lpass {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Lpass")
            .field("state", &*self.shared.state.lock())
            .finish_non_exhaustive()
    }
}

impl Driver for Lpass {
    const NAME: &'static str = "qcom_lpass";
    const IDS: Ids = Ids::Nexus(&[qcom_spf::HARDWARE]);

    fn describe(_: &Ident) -> String {
        "Qualcomm sound hardware".into()
    }

    /// Touches no register: they have no power yet.
    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let spf = cx.bus_data_arc::<Spf>().ok_or(AttachError::Decline)?;
        let mut windows = Vec::with_capacity(BLOCKS);
        for i in 0..BLOCKS {
            windows.push(cx.mmio_bytes(i)?);
        }
        let windows = windows.try_into().map_err(|_| AttachError::Decline)?;
        Ok(Self {
            shared: Arc::new(Shared {
                unit: cx.unit(),
                spf,
                windows,
                reset: cx.gpio(0)?,
                state: SpinLock::new(State::Waiting),
                stop: AtomicBool::new(false),
            }),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let shared = Arc::clone(&self.shared);
        let thread = sched::spawn("qcom_lpass", sched::Priority::KERNEL, move |s| {
            shared.run(s);
        })
        .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
        let unit = self.shared.unit;
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let shared = Arc::clone(&self.shared);
            let _ = t.add_query(
                node,
                Number::Auto,
                "state",
                "The sound chip's state",
                ctltype::STRING | ctlflag::RD | ctlflag::MPSAFE,
                "A",
                Arc::new(move |written, out| {
                    if written.is_some() {
                        return Err(Errno::EPERM);
                    }
                    shared.describe(out);
                    out.push(0);
                    Ok(())
                }),
            );
        });
        Ok(())
    }

    /// Not once the chip was let out of reset: that is done only once.
    fn may_detach(&self) -> Result<(), Busy> {
        match *self.shared.state.lock() {
            State::Waiting => Ok(()),
            _ => Err(Busy),
        }
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.spf.wake();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Lpass>();
