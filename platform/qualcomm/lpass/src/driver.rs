// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_lpassN`: brings the sound chip up once the DSP is ready, and plays.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::gpio::{GpioPins, PinMode, Pull};
use bus::{
    AttachCx, AttachError, Busy, DeviceId as Node, Driver, DriverDecl, Ident, Ids, MmioGrant,
    StartCx, StopCx, StopReason,
};
use qcom_spf::gpr::{self, Error, Packet};
use qcom_spf::memory::{self, Mapped};
use qcom_spf::resource::Resource;
use qcom_spf::{Listener, Spf};
use regs::Bytes;
use sched::{Sleepable, Thread};
use sound::dsp::Dir;
use sound::pcm::Pcm;
use sync::SpinLock;
use sysctl::Number;

use crate::blocks::{BLOCKS, Block, Io, Trouble, Unpowered};
use crate::chip::Chip;
use crate::pcm::{self, Face};
use crate::playback::{
    BLOCK_BYTES, BLOCK_FRAMES, BLOCKS as SOUND_BLOCKS, Failure, Playback, Returned, STREAM_PORT,
    Service,
};
use crate::route;
use crate::soundwire::{DeviceId, Link, PLAYBACK, RECORDING};

/// The WCD9380 and WCD9385: Qualcomm's number among SoundWire makers, and the part's.
const CHIP: (u16, u16) = (0x0217, 0x010d);

/// How long the chip is held in reset, and then left alone.
const RESET_MS: u64 = 20;
/// How often a supply is asked for when the DSP does not answer.
const TRIES: u32 = 3;

/// How often the thread looks whether a program plays, and how long it waits for the DSP to give
/// blocks back, which it does every 5 ms.
const IDLE_NS: u64 = 100_000_000;
const BUSY_NS: u64 = 20_000_000;
/// Without a block back for this long, playing has failed.
const STALLED_NS: u64 = 1_000_000_000;
/// How long silence is played after the last program closed the device: its last sound still
/// comes out, and the amplifiers are not switched between two short ones.
const LINGER_NS: u64 = 1_000_000_000;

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
    /// The DSP took no memory for the sound.
    NoMemory(Error),
}

/// What the headphones do.
#[derive(Clone, Copy, Debug)]
enum Playing {
    Idle,
    /// Nothing; the last stream was sent this many blocks, and ran dry so often.
    Done(u64, u32),
    /// The blocks sent so far, and how often the DSP had none left.
    Now(u64, u32),
    /// The last stream ended with this.
    Failed(Failure),
}

struct Shared {
    unit: u32,
    node: Node,
    spf: Arc<Spf>,
    windows: [MmioGrant<Bytes>; BLOCKS],
    reset: GpioPins,
    state: SpinLock<State>,
    playing: SpinLock<Playing>,
    face: Arc<Face>,
    stop: AtomicBool,
}

/// Notes what the DSP says of the stream's blocks.
struct Ears(Arc<Returned>, Arc<Face>);

impl Listener for Ears {
    fn packet(&self, p: &Packet<'_>) {
        if self.0.packet(p) {
            self.1.wake.wake_all();
        }
    }
}

/// The sound service, for the thread that may wait for it.
struct Dsp<'a> {
    spf: &'a Spf,
    s: &'a Sleepable,
    memory: Mapped,
}

impl Service for Dsp<'_> {
    fn command(&self, from: u32, to: u32, opcode: u32, payload: &[u8]) -> Result<(), Error> {
        let how = (opcode, gpr::RESULT);
        self.spf.command_as(self.s, (from, to), how, payload)?;
        Ok(())
    }

    fn play(&self, slot: u32, sound: &[u8], token: u32) -> Result<(), Error> {
        let block = self.memory.block(slot * BLOCK_BYTES, sound);
        let payload = block.ok_or(Error::NoMemory)?;
        let way = (STREAM_PORT, route::FIRST);
        self.spf.post(way, token, memory::PLAY, &payload)
    }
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
        if let Err(state) = self.work(s) {
            self.turned(state);
        }
    }

    /// Notes how far it is, and says so.
    fn turned(&self, state: State) {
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

    /// Brings the chip up, and plays until the driver stops.
    fn work(&self, s: &Sleepable) -> Result<(), State> {
        self.reset_chip(s).map_err(|_| State::NoReset)?;
        let hw = Unpowered::new(Registers(self, s))
            .power(|r| self.request(s, r))
            .map_err(|e| State::Failed("power", e))?;
        hw.start_clocks().map_err(|e| State::Failed("clocks", e))?;
        let find = |name, place| -> Result<_, State> {
            let failed = |e| State::Failed(name, e);
            let link = Link::start(&hw, place).map_err(failed)?;
            let seen = link.device().map_err(failed)?;
            let told = link.ask_device().map_err(failed)?;
            if seen == told {
                Ok((link, seen))
            } else {
                Err(State::Unsure(seen, told))
            }
        };
        let (registers, a) = find("recording link", &RECORDING)?;
        let (samples, b) = find("playback link", &PLAYBACK)?;
        if [a, b].iter().any(|i| (i.maker(), i.part()) != CHIP) {
            return Err(State::Unknown(a, b));
        }
        let chip = Chip::set_up(&hw, registers, samples)
            .map_err(|e| State::Failed("the chip's settings", e))?;
        self.turned(State::Found(a, b));
        let pages = (SOUND_BLOCKS * BLOCK_BYTES).div_ceil(memory::PAGE);
        let memory = self.spf.map(s, pages).map_err(State::NoMemory)?;
        let returned = Arc::new(Returned::default());
        let ears = Ears(Arc::clone(&returned), Arc::clone(&self.face));
        self.spf.listen(STREAM_PORT, Arc::new(ears));
        let face = Arc::clone(&self.face) as Arc<dyn Any + Send + Sync>;
        let ident = Ident::Nexus(pcm::CLASS);
        bus::manager().add_child(s, self.node, ident, Some(face), Vec::new(), &[]);
        let service = Dsp {
            spf: &self.spf,
            s,
            memory,
        };
        self.serve(s, &service, &chip, &returned);
        Ok(())
    }

    /// Plays what programs give the sound device.
    fn serve<I: Io>(&self, s: &Sleepable, dsp: &Dsp<'_>, chip: &Chip<'_, I>, back: &Returned) {
        let mut mixed = alloc::vec![0; BLOCK_FRAMES * 2];
        let mut stream = 0u32;
        // Tried for the programs that have the device open now, and did not work.
        let mut failed = false;
        while !self.stopping() {
            bus::manager().wait_timeout(
                s,
                &self.face.wake,
                &mut || self.stopping(),
                if failed { BUSY_NS } else { IDLE_NS },
            );
            let wanted = self.face.pcm().filter(|p| p.wants().1);
            let Some(pcm) = wanted else {
                failed = false;
                continue;
            };
            pcm.refuse(Dir::Play, failed);
            if failed {
                continue;
            }
            stream = stream.wrapping_add(1);
            let result = self.play(s, (dsp, chip, back), stream, &pcm, &mut mixed);
            if let Err(e) = result {
                self.log(format_args!("playback failed: {e:?}"));
                *self.playing.lock() = Playing::Failed(e);
                failed = true;
            }
        }
    }

    /// Plays one stream: until nobody has had the device open for [`LINGER_NS`].
    fn play<I: Io>(
        &self,
        s: &Sleepable,
        (dsp, chip, back): (&Dsp<'_>, &Chip<'_, I>, &Returned),
        stream: u32,
        pcm: &Arc<Pcm>,
        mixed: &mut [i32],
    ) -> Result<(), Failure> {
        let mut fill = |sound: &mut [u8]| {
            pcm.cycle_play(BLOCK_FRAMES, mixed);
            let _ = pcm.encode_mix(mixed, sound);
        };
        let mut volume = self.face.volume();
        let mut p = Playback::start(dsp, chip, back, stream, volume, &mut fill)?;
        let mut wanted = sched::now_ns();
        let mut moved = wanted;
        let result = loop {
            *self.playing.lock() = Playing::Now(p.blocks, p.dry);
            bus::manager().wait_timeout(
                s,
                &self.face.wake,
                &mut || self.stopping() || back.any() || self.face.volume() != volume,
                BUSY_NS,
            );
            let now = sched::now_ns();
            let attached = self.face.pcm().is_some_and(|c| Arc::ptr_eq(&c, pcm));
            if self.stopping() || !attached {
                break Ok(());
            }
            match p.refill(&mut fill) {
                Ok(0) if now.saturating_sub(moved) > STALLED_NS => break Err(Failure::Stalled),
                Ok(0) => {}
                Ok(_) => moved = now,
                Err(e) => break Err(e),
            }
            if self.face.volume() != volume {
                volume = self.face.volume();
                if let Err(e) = p.volume(volume) {
                    break Err(e);
                }
            }
            if pcm.wants().1 {
                wanted = now;
            } else if now.saturating_sub(wanted) > LINGER_NS {
                break Ok(());
            }
        };
        let (blocks, dry) = (p.blocks, p.dry);
        let stopped = p.stop();
        result.and(stopped)?;
        *self.playing.lock() = Playing::Done(blocks, dry);
        Ok(())
    }

    fn describe_playback(&self, out: &mut Vec<u8>) {
        let text = match *self.playing.lock() {
            Playing::Idle => "idle".into(),
            Playing::Done(blocks, dry) => {
                alloc::format!("idle, played {blocks} blocks, ran dry {dry} times")
            }
            Playing::Now(blocks, dry) => {
                alloc::format!("playing, {blocks} blocks, ran dry {dry} times")
            }
            Playing::Failed(e) => alloc::format!("failed: {e:?}"),
        };
        out.extend_from_slice(text.as_bytes());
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
            State::NoMemory(e) => alloc::format!("no memory for the sound: {e:?}"),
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
                playing: SpinLock::new(Playing::Idle),
                face: Arc::new(Face::new(cx.unit())),
                node: cx.node(),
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
            let mut add = |name, what, show: fn(&Shared, &mut Vec<u8>)| {
                let shared = Arc::clone(&self.shared);
                let _ = t.add_query(
                    node,
                    Number::Auto,
                    name,
                    what,
                    ctltype::STRING | ctlflag::RD | ctlflag::MPSAFE,
                    "A",
                    Arc::new(move |written, out| {
                        if written.is_some() {
                            return Err(Errno::EPERM);
                        }
                        show(&shared, out);
                        out.push(0);
                        Ok(())
                    }),
                );
            };
            add("state", "The sound chip's state", Shared::describe);
            add(
                "playback",
                "What the headphones play",
                Shared::describe_playback,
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
        self.shared.face.wake.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Lpass>();
