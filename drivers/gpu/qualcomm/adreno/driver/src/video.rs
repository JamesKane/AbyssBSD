// SPDX-License-Identifier: BSD-2-Clause
//! The video codec the same ACPI device stands for (Iris, VPU 2.0), brought up by hand
//! (`dev.msm.N.video`) in stages: its power, which ends with the codec saying its version; the
//! memory it shares with its firmware, through the main SMMU; and its firmware, which the
//! secure world loads and which answers the first message with its own version.
//!
//! The codec and its clock controller reset the machine when touched without the multimedia
//! rail (docs/hardware/radxa-dragon-q8b/lessons.md §1), and the hypervisor does for a write to
//! the SMMU it does not allow. So nothing here is read or written before the power manager
//! answered both votes, nothing after a start that was never asked for, and the SMMU is
//! written only when a stage that needs the codec's memory is asked for.

use alloc::format;
use alloc::string::String;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use alloc::sync::Arc;
use bus::iommu::{Context, Want};
use bus::{AttachCx, DeviceId, MmioGrant};
use qcom_iris::boot::{self, Failed};
use qcom_iris::hfi::{self, Queue};
use qcom_iris::power::{self, Reg};
use qcom_rpmh::{Error, Rail};
use qcom_scm::{Peripheral, StartError, VideoProtection, image};
use regs::Bytes;
use sched::{Sleepable, WaitQueue};
use sync::SpinLock;
use vm::dma::{Backend, DmaCoherent, DmaConstraints, DmaTag};

mod decode;
pub(crate) mod encoder;
pub(crate) mod program;
mod session;

use crate::engine;

/// Of the device's memory resources, the codec's registers, and the memory set aside for its
/// firmware, which the platform description adds after the zap shader's.
const WINDOW: usize = 9;
const FIRMWARE_WINDOW: usize = 11;

/// How long the firmware may take to answer the first messages, in nanoseconds.
const ANSWER_NS: u64 = 1_000_000_000;

/// What the firmware has answered.
#[derive(Default)]
struct Answers {
    /// Messages read, and whether one answered the first command with success.
    messages: u32,
    first: bool,
    version: Option<String>,
    failed: Option<String>,
    /// Interrupts taken, by the line or by hand. Kept across first messages.
    interrupts: u32,
}
/// The boundary the queues start on: the size the firmware is told they have.
const QUEUE_ALIGN: u64 = 0x40_0000;
/// The bandwidth voted for the codec's traffic to memory from before its firmware is loaded:
/// the most there is to ask for, as Linux votes at power-on (Iris specification 02 §5.9).
/// A session of a small stream needs 416,000 before its first buffer.
const BANDWIDTH_KBPS: u64 = 15_000_000;

/// The memory shared with the firmware, as the codec reaches it through the main SMMU.
struct Shared {
    queues: DmaCoherent<u32>,
    failure: DmaCoherent<u8>,
    /// Where a session's buffers come from: memory the codec reaches.
    tag: DmaTag,
    /// The same memory by its physical address: the pieces of a buffer too large to be had
    /// in one run, which the codec is then shown as one.
    pieces: DmaTag,
}

impl hfi::Shared for Shared {
    fn read(&self, word: usize) -> u32 {
        if word < self.queues.len() {
            self.queues.read(word)
        } else {
            0
        }
    }

    fn write(&self, word: usize, value: u32) {
        if word < self.queues.len() {
            self.queues.write(word, value);
        }
    }

    fn barrier(&self) {
        hal::dma::doorbell_barrier();
    }
}

/// The codec's power, as far as the driver made it so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// As boot firmware left it, or switched off again.
    Off,
    On,
    /// On, and its firmware was started.
    Running,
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
    /// The device, for its streams' context.
    node: DeviceId,
    /// Memory for the device by physical address: what the codec's is derived from.
    tag: DmaTag,
    /// The same, for the queues.
    queue_tag: DmaTag,
    /// The memory shared with the firmware, from the first stage that needs it on. It stays:
    /// a firmware that was started may write it at any time.
    shared: SpinLock<Option<Arc<Shared>>>,
    /// Where the secure world loads the firmware, until it has.
    firmware: SpinLock<Option<engine::Window>>,
    /// Whether the firmware was started since the machine was. It is then loaded for good,
    /// and starting it a second time needs a handshake this driver does not make.
    started: AtomicBool,
    /// The next message's number, and the next packet's.
    messages: AtomicU32,
    packets: AtomicU32,
    /// What the firmware answered since the last first message, and who waits for it.
    answers: SpinLock<Answers>,
    /// The sessions that are open.
    sessions: SpinLock<alloc::vec::Vec<Arc<session::Session>>>,
    /// Sessions opened so far: the next one's name. And the turn to send a message.
    opened: AtomicU32,
    sending: SpinLock<()>,
    answered: WaitQueue,
    /// A program's open is starting the firmware.
    starting: AtomicBool,
    /// The decoder's files that need the driver's thread: to start their pictures, and to
    /// close their sessions.
    attention: SpinLock<alloc::vec::Vec<Arc<program::Ctx>>>,
    closing: SpinLock<alloc::vec::Vec<Arc<dyn program::Closing>>>,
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
        // Physical addresses, and nothing of the SMMU written: the codec's streams are made
        // to go through it when a stage asks for its memory.
        let tag = cx
            .dma_tag_pass_through(DmaConstraints {
                addr_bits: 32,
                align: 0x1000,
                ..DmaConstraints::UNLIMITED
            })
            .map_err(|_| "no memory can be had for it")?;
        // The queues start on a boundary of the size the firmware is told they have.
        let queue_tag = cx
            .dma_tag_pass_through(DmaConstraints {
                addr_bits: 32,
                align: QUEUE_ALIGN,
                ..DmaConstraints::UNLIMITED
            })
            .map_err(|_| "no memory can be had for it")?;
        Ok(Self {
            node: cx.node(),
            tag,
            queue_tag,
            shared: SpinLock::new(None),
            started: AtomicBool::new(false),
            messages: AtomicU32::new(0),
            packets: AtomicU32::new(0),
            answers: SpinLock::new(Answers::default()),
            sessions: SpinLock::new(alloc::vec::Vec::with_capacity(session::SESSIONS)),
            opened: AtomicU32::new(1),
            sending: SpinLock::new(()),
            answered: WaitQueue::new(),
            starting: AtomicBool::new(false),
            attention: SpinLock::new(alloc::vec::Vec::new()),
            closing: SpinLock::new(alloc::vec::Vec::new()),
            firmware: SpinLock::new(cx.mmio_bytes(FIRMWARE_WINDOW).ok().map(engine::Window)),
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
            (State::On | State::Running, true) => return "on already".into(),
            (State::Off, false) => return "off already".into(),
            (State::Running, false) => {
                return "its firmware is loaded: it stays on until the machine restarts".into();
            }
            (_, true) => self.up(s),
            (_, false) => match self.down(now) {
                Ok(()) => (State::Off, "off".into()),
                Err(e) => (State::Between, format!("not off: {} did not come", e.0)),
            },
        };
        self.settle(state, text)
    }

    fn settle(&self, state: State, text: String) -> String {
        *self.state.lock() = state;
        *self.status.lock() = text.clone();
        text
    }

    /// Switches the codec off. One whose firmware the secure world has loaded is left as it
    /// is: the Radxa Dragon Q8B resets when its power is taken without the secure world's
    /// shutdown call first, which this driver does not make.
    fn down(&self, now: State) -> Result<(), power::Stuck> {
        if now == State::Running || self.started.load(Ordering::Acquire) {
            return Ok(());
        }
        power::down(self)
    }

    /// The memory shared with the firmware, made the first time: the codec's two streams are
    /// sent through a context bank of the main SMMU, and the queues and the failure buffer
    /// mapped where the codec may use them.
    fn shared(&self, s: &Sleepable) -> Result<Arc<Shared>, String> {
        if let Some(m) = self.shared.lock().clone() {
            return Ok(m);
        }
        let context = bus::manager()
            .iommu_context(s, self.node, Want::Translate)
            .map_err(|e| format!("the main SMMU does not translate its streams: {e:?}"))?;
        let Some(Context::Translated(domain)) = context else {
            return Err("no SMMU is described for its streams".into());
        };
        let tag = self.tag.through(domain.clone());
        if tag.backend() != Backend::Iommu {
            return Err("its memory would not go through the SMMU".into());
        }
        let queues = self
            .queue_tag
            .through(domain.clone())
            .coherent::<u32>(hfi::BYTES / 4);
        let failure = tag.coherent::<u8>(hfi::FAILURE_BYTES);
        let (Ok(queues), Ok(failure)) = (queues, failure) else {
            return Err("no memory for its queues".into());
        };
        let usable = |at: u64, bytes: usize| {
            at >= u64::from(boot::PROTECTED.1) && at + bytes as u64 <= boot::REACH
        };
        if !usable(queues.bus_addr(), hfi::BYTES) || !usable(failure.bus_addr(), hfi::FAILURE_BYTES)
        {
            return Err(format!(
                "its memory is at {:#x} and {:#x}, where it cannot use it",
                queues.bus_addr(),
                failure.bus_addr()
            ));
        }
        let m = Arc::new(Shared {
            queues,
            failure,
            tag,
            pieces: self.tag.clone(),
        });
        *self.shared.lock() = Some(Arc::clone(&m));
        Ok(m)
    }

    /// The stage before the firmware: the codec's memory through the SMMU, and nothing of
    /// the codec. Says where the memory is.
    pub(crate) fn memory(&self, s: &Sleepable) -> String {
        let text = match self.shared(s) {
            Ok(m) => format!(
                "memory shared: queues at {:#x}, failure buffer at {:#x}; the codec is as it was",
                m.queues.bus_addr(),
                m.failure.bus_addr()
            ),
            Err(why) => format!("memory not shared: {why}"),
        };
        *self.status.lock() = text.clone();
        text
    }

    /// Starts the firmware and sends it the first message. Says how far that got.
    pub(crate) fn run(&self, s: &Sleepable, file: Result<alloc::vec::Vec<u8>, String>) -> String {
        let now = *self.state.lock();
        if now == State::Running {
            // The first message again, to a firmware that runs.
            let Some(m) = self.shared.lock().clone() else {
                return "its firmware was started already".into();
            };
            let text = match self.greet(s, &m) {
                Ok(version) => format!("firmware running: {version}"),
                Err(why) => format!("firmware running; first message: {why}"),
            };
            return self.settle(State::Running, text);
        }
        if self.started.load(Ordering::Acquire) {
            let text = "its firmware was started and stopped; restart the machine first";
            return self.settle(now, text.into());
        }
        // Nothing is touched for a firmware that is not there.
        let file = match file {
            Ok(f) => f,
            Err(why) => return self.settle(now, format!("firmware not started: {why}")),
        };
        if now != State::On {
            let (state, text) = self.up(s);
            if state != State::On {
                return self.settle(state, text);
            }
            *self.state.lock() = State::On;
        }
        let m = match self.shared(s) {
            Ok(m) => m,
            Err(why) => return self.settle(State::On, format!("on; firmware not started: {why}")),
        };
        let (Ok(queues), Ok(failure)) = (
            u32::try_from(m.queues.bus_addr()),
            u32::try_from(m.failure.bus_addr()),
        ) else {
            return self.settle(State::On, "on; its memory is above 4 GiB".into());
        };
        for word in 0..m.queues.len() {
            m.queues.write(word, 0);
        }
        for byte in 0..m.failure.len() {
            m.failure.write(byte, 0);
        }
        // The failure buffer begins with its own size (`hfi::FAILURE_BYTES`).
        for (byte, v) in 0x1000u32.to_le_bytes().into_iter().enumerate() {
            m.failure.write(byte, v);
        }
        hfi::init(&*m, queues);
        // The codec's own traffic to memory: the one bus vote no other device shares.
        if let Err(e) = qcom_rpmh::video_bandwidth(s, BANDWIDTH_KBPS) {
            bus::manager().log(format_args!(
                "msm: video codec: no bus bandwidth vote ({e:?}); gone on without"
            ));
        }
        // From here on the secure world has, or may have, a firmware in the codec: its power
        // stays as it is until the machine restarts.
        self.started.store(true, Ordering::Release);
        *self.state.lock() = State::Running;
        if let Err(why) = self.load(s, &file) {
            return self.settle(State::Running, format!("on; firmware not started: {why}"));
        }
        let memory = boot::Memory {
            queues,
            queues_bytes: hfi::BYTES_32,
            failure,
        };
        if let Err(e) = boot::start(self, &memory) {
            let why = match e {
                Failed::Status(v) => format!(
                    "it failed with status {v:#x}: {}; it wrote: {}",
                    self.reason(&m),
                    self.said(&m)
                ),
                Failed::Silent(v) => format!("it said nothing in time (status {v:#x})"),
            };
            return self.settle(
                State::Running,
                format!("firmware loaded, not running: {why}"),
            );
        }
        boot::hand_over(self);
        let text = match self.greet(s, &m) {
            Ok(version) => format!("firmware running: {version}"),
            Err(why) => format!("firmware running; first message: {why}"),
        };
        self.settle(State::Running, text)
    }

    /// Has the secure world load and start the firmware, and tells it which of the codec's
    /// addresses are for protected content.
    fn load(&self, s: &Sleepable, file: &[u8]) -> Result<(), String> {
        let secure = qcom_scm::secure().ok_or("no Secure Channel Manager")?;
        // Taken in its own statement: the lock is not held while the image is loaded.
        let window = self.firmware.lock().take();
        let window = window.ok_or("the memory for it is not the device's, or was used")?;
        let image = match image::parse(file, window.0.len() as u64) {
            Ok(i) => i,
            Err(e) => {
                *self.firmware.lock() = Some(window);
                return Err(format!("not an image: {}", e.0));
            }
        };
        let memory = (window.0.phys(), window.0.len() as u64);
        let mut window = Some(window);
        let started = secure.start(
            s,
            Peripheral::Video,
            &image.metadata,
            memory,
            // Unmapped before the secure world owns it.
            &mut || {
                if let Some(w) = window.take() {
                    image::load(&image, &w);
                }
            },
        );
        match started {
            // One that a driver before this one started runs on.
            Ok(()) | Err(StartError::Running) => {}
            Err(e) => {
                // Not asked to let it run: the memory is still the device's.
                if let Some(w) = window.take() {
                    *self.firmware.lock() = Some(w);
                }
                return Err(format!("the secure world: {e:?}"));
            }
        }
        let protection = VideoProtection {
            all: boot::PROTECTED,
            not_pictures: boot::PROTECTED_NOT_PICTURES,
        };
        secure
            .protect_video(s, protection)
            .map_err(|e| format!("its protected addresses were refused: {e:?}"))
    }

    /// The codec's interrupt, in its thread, and the same by hand: takes the interrupt back
    /// and reads what the firmware answered. Nothing of the codec is touched before the
    /// secure world was asked for its firmware; from then on its power stays.
    pub(crate) fn interrupt(&self) {
        if !self.started.load(Ordering::Acquire) {
            return;
        }
        let Some(m) = self.shared.lock().clone() else {
            return;
        };
        let mut words = alloc::boxed::Box::new([0u32; hfi::LONGEST]);
        let mut a = self.answers.lock();
        a.interrupts += 1;
        let what = boot::interrupt(self);
        if what.failed {
            a.failed = Some(format!("the firmware failed: {}", self.reason(&m)));
        }
        loop {
            let got = match hfi::receive(&*m, Queue::Message, &mut words) {
                Ok(Some(got)) => got,
                Ok(None) => break,
                Err(e) => {
                    a.failed = Some(format!("its message queue: {e:?}"));
                    break;
                }
            };
            a.messages += 1;
            let Ok(message) = hfi::Message::parse(&words[..got.words]) else {
                continue;
            };
            if message.session != 0 {
                self.keep(&message);
                continue;
            }
            for p in message.packets() {
                if p.kind == hfi::SYSTEM_ERROR {
                    a.failed = Some(format!("it answered with an error, flags {:#x}", p.flags));
                }
                a.first |= hfi::COMMANDS.contains(&p.kind) && p.flags & hfi::SUCCESS != 0;
                if p.kind == hfi::IMAGE_VERSION && p.payload_is == hfi::PAYLOAD_STRING {
                    let mut text = [0u8; 160];
                    let n = p.text(&mut text);
                    a.version = Some(String::from_utf8_lossy(&text[..n]).into_owned());
                }
            }
        }
        drop(a);
        self.answered.wake_all();
    }

    /// How many times the codec's interrupt came, or was read by hand.
    pub(crate) fn interrupts(&self) -> u32 {
        self.answers.lock().interrupts
    }

    /// The first of what the firmware wrote to its debug queue, as text.
    fn said(&self, m: &Shared) -> String {
        let mut words = alloc::boxed::Box::new([0u32; hfi::LONGEST]);
        match hfi::receive(m, Queue::Debug, &mut words) {
            Ok(Some(got)) => {
                let bytes: alloc::vec::Vec<u8> = words[..got.words.min(40)]
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .map(|b| {
                        if b.is_ascii_graphic() || b == b' ' {
                            b
                        } else {
                            b'.'
                        }
                    })
                    .collect();
                String::from_utf8_lossy(&bytes).into_owned()
            }
            Ok(None) => "nothing".into(),
            Err(e) => format!("a queue that cannot be read: {e:?}"),
        }
    }

    /// What the firmware wrote of its failure.
    fn reason(&self, m: &Shared) -> String {
        let mut text = [0u8; 160];
        let n = boot::reason(m.failure.len(), &|at| m.failure.read(at), &mut text);
        String::from_utf8_lossy(&text[..n]).into_owned()
    }

    /// Sends the first messages and waits for the firmware's version in answer.
    fn greet(&self, s: &Sleepable, m: &Shared) -> Result<String, String> {
        {
            let mut a = self.answers.lock();
            let interrupts = a.interrupts;
            *a = Answers {
                interrupts,
                ..Answers::default()
            };
        }
        // Three messages one after the other, the doorbell after each whether asked for or
        // not, and numbered on from the last.
        let _turn = self.sending.lock();
        let first = self.messages.fetch_add(3, Ordering::AcqRel);
        let packet = self
            .packets
            .fetch_add(hfi::SYSTEM_INIT_PACKETS + 2, Ordering::AcqRel);
        let after = packet + hfi::SYSTEM_INIT_PACKETS;
        let all: [&[u32]; 3] = [
            &hfi::system_init(first, packet),
            &hfi::version_request(first + 1, after),
            &hfi::collapse_between_frames(first + 2, after + 1),
        ];
        for message in all {
            hfi::send(m, message).map_err(|e| format!("not sent: {e:?}"))?;
            boot::ring(self);
        }
        // The answers come with the codec's interrupt. Where none comes in time the queue is
        // looked at once by hand, which tells an interrupt that is lost from a firmware that
        // is silent.
        let done = |a: &Answers| a.version.is_some() || a.failed.is_some();
        let in_time = bus::manager().wait_timeout(
            s,
            &self.answered,
            &mut || done(&self.answers.lock()),
            ANSWER_NS,
        );
        if !in_time {
            self.interrupt();
        }
        let (answered, seen, version, failed) = {
            let a = self.answers.lock();
            (a.first, a.messages, a.version.clone(), a.failed.clone())
        };
        if let Some(why) = failed {
            return Err(why);
        }
        if let Some(version) = version {
            return Ok(if in_time {
                format!("{version} (its interrupt came {} times)", self.interrupts())
            } else {
                format!("{version} (read by hand: its interrupt did not come)")
            });
        }
        let (status, waiting) = boot::status(self);
        Err(format!(
            "no version in {seen} messages within a second (the first answered: {answered}, {} interrupts); status {status:#x}, interrupts \
             {waiting:#x}, queues (read, write) {:?} {:?} {:?}; it wrote: {}",
            self.interrupts(),
            hfi::positions(m, Queue::Command),
            hfi::positions(m, Queue::Message),
            hfi::positions(m, Queue::Debug),
            self.said(m)
        ))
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
                    Error::NoManager(_) => "the Command DB lacks a bus manager",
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
        let now = *self.state.lock();
        if self.started.load(Ordering::Acquire) {
            // The firmware may still write to what it shares: that memory stays.
            if let Some(m) = self.shared.lock().take() {
                core::mem::forget(m);
            }
            return;
        }
        if now != State::Off {
            let _ = self.down(now);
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
