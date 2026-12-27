// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_spfN`: follows the sound domain, and asks its service whether it is ready.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::mem::ManuallyDrop;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, Resource as Hardware, StartCx,
    StopCx, StopReason,
};
use qcom_glink::{Channels, Client, Port};
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use sysctl::Number;

use crate::domain::{State as Domain, Watch};
use crate::gpr::{self, Calls, Error, Packet};
use crate::memory::{self, Mapped, Memory};
use crate::resource::{self, Resource};
use crate::{bytes, word};

/// What the driver of the DSP names the link's user, and its description.
pub const CLASS: &str = "spf";
pub const DESC: &str = "Qualcomm DSP sound service";

/// What it names the driver of the sound hardware beside the DSP, whose bus data are the [`Spf`].
pub const HARDWARE: &str = "lpass";

/// The channels, and the receive buffers for each: how many, and of what size.
const ROUTER: (&str, (u32, u32)) = ("IPCRTR", (8, 1024));
const COMMANDS: (&str, (u32, u32)) = ("adsp_apps", (20, 512));

const SECOND: u64 = 1_000_000_000;
/// How long an answer may take, and how often a service that is not ready is asked again.
const ANSWER: u64 = 5 * SECOND;
const TRIES: u32 = 10;

/// How far the service is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// For the domain.
    Waiting,
    /// For the service's channel.
    Opening,
    Asking,
    Ready,
    Failed(Error),
}

/// Who gets the packets that answer no command. Called where the link's messages arrive: it must
/// not wait for another one.
pub trait Listener: Send + Sync {
    fn packet(&self, p: &Packet<'_>);
}

/// The sound service of a DSP.
pub struct Spf {
    unit: u32,
    channels: Arc<Channels>,
    router: SpinLock<Option<Arc<Port>>>,
    commands: SpinLock<Option<Arc<Port>>>,
    /// The commands' channel can be sent on.
    open: AtomicBool,
    watch: SpinLock<Watch>,
    calls: SpinLock<Calls>,
    /// The listener, and the number of this side its packets are for.
    listener: SpinLock<Option<(u32, Arc<dyn Listener>)>>,
    phase: SpinLock<Phase>,
    memory: Result<Memory, &'static str>,
    /// Whether the DSP was seen to reach it; an error if it was not.
    reached: SpinLock<Option<Result<(), Error>>>,
    stop: AtomicBool,
    /// Woken on every change of the above.
    wake: WaitQueue,
}

impl core::fmt::Debug for Spf {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Spf")
            .field("phase", &*self.phase.lock())
            .finish_non_exhaustive()
    }
}

/// The two channels' ends.
struct Router(Arc<Spf>);
struct Commands(Arc<Spf>);

impl Client for Router {
    fn ready(&self) {
        let hello = self.0.watch.lock().begin();
        self.0.route(&hello);
    }

    fn message(&self, data: &[u8]) {
        let (out, up) = {
            let mut watch = self.0.watch.lock();
            (watch.packet(data), watch.state() == Domain::Up)
        };
        for p in out {
            self.0.route(&p);
        }
        if !up {
            self.0.calls.lock().fail();
        }
        self.0.wake.wake_all();
    }

    fn closed(&self) {
        *self.0.watch.lock() = Watch::new();
        self.0.calls.lock().fail();
        self.0.wake.wake_all();
    }
}

impl Client for Commands {
    fn ready(&self) {
        self.0.open.store(true, Ordering::Release);
        self.0.wake.wake_all();
    }

    fn message(&self, data: &[u8]) {
        let Some(p) = gpr::parse(data) else { return };
        if self.0.calls.lock().packet(&p) {
            self.0.wake.wake_all();
            return;
        }
        let listener = self.0.listener.lock().clone();
        if let Some((_, l)) = listener.filter(|(to, _)| *to == p.to) {
            l.packet(&p);
        }
    }

    fn closed(&self) {
        self.0.open.store(false, Ordering::Release);
        self.0.calls.lock().fail();
        self.0.wake.wake_all();
    }
}

impl Spf {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("qcom_spf{}: {what}", self.unit));
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn domain_up(&self) -> bool {
        self.watch.lock().state() == Domain::Up
    }

    fn channel_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    fn route(&self, packet: &[u8]) {
        let port = self.router.lock().clone();
        if let Some(Err(e)) = port.map(|p| p.send(packet)) {
            self.log(format_args!("a message to the DSP was not sent: {e:?}"));
        }
    }

    /// Sends command `opcode` to module `to` and waits for its answer, whose opcode is `wanted`:
    /// that answer's payload.
    pub fn command(
        &self,
        s: &Sleepable,
        to: u32,
        how: (u32, u32),
        payload: &[u8],
    ) -> Result<Vec<u8>, Error> {
        self.command_as(s, (gpr::MANAGER, to), how, payload)
    }

    /// The same, from number `from` of this side.
    pub fn command_as(
        &self,
        s: &Sleepable,
        (from, to): (u32, u32),
        (opcode, wanted): (u32, u32),
        payload: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let port = self.commands.lock().clone().ok_or(Error::Down)?;
        let token = self.calls.lock().begin(to, opcode, wanted)?;
        // Looked at after the call is noted: a later end of the domain ends the call.
        let sent = if !self.domain_up() || !self.channel_open() || self.stopping() {
            Err(Error::Down)
        } else {
            let p = gpr::packet(from, to, token, opcode, payload);
            port.send(&p).map_err(|_| Error::Busy)
        };
        if sent.is_ok() {
            let mut done = || self.stopping() || self.calls.lock().answered(token);
            bus::manager().wait_timeout(s, &self.wake, &mut done, ANSWER);
        }
        let answer = self.calls.lock().end(token);
        sent.and(answer)
    }

    /// Sends a packet and does not wait: what answers it goes to the [`Listener`]. `token` has its
    /// highest bit set, which those of commands do not.
    pub fn post(
        &self,
        (from, to): (u32, u32),
        token: u32,
        opcode: u32,
        payload: &[u8],
    ) -> Result<(), Error> {
        let port = self.commands.lock().clone().ok_or(Error::Down)?;
        if !self.is_ready() {
            return Err(Error::Down);
        }
        let p = gpr::packet(from, to, token, opcode, payload);
        port.send(&p).map_err(|_| Error::Busy)
    }

    /// Has the packets for number `to` of this side go to `listener`, instead of any before it.
    pub fn listen(&self, to: u32, listener: Arc<dyn Listener>) {
        *self.listener.lock() = Some((to, listener));
    }

    /// Allocates `pages` of memory and has the DSP map them.
    pub fn map(&self, s: &Sleepable, pages: u32) -> Result<Mapped, Error> {
        let memory = self.memory.as_ref().map_err(|_| Error::NoMemory)?;
        let shared = memory.share(pages)?;
        let mapped = self.command(s, gpr::MANAGER, memory::MAP, &shared.map());
        match mapped.map(|m| word(&m, 0)) {
            Ok(Some(h)) if h != 0 => Ok(Mapped::new(shared, h)),
            other => {
                // It may be mapped all the same.
                core::mem::forget(shared);
                Err(other.err().unwrap_or(Error::Malformed))
            }
        }
    }

    /// Has the DSP forget memory that no graph uses any more, and frees it.
    pub fn unmap(&self, s: &Sleepable, m: Mapped) -> Result<(), Error> {
        let unmap = (memory::UNMAP, gpr::RESULT);
        self.command(s, gpr::MANAGER, unmap, &bytes(&[m.handle]))?;
        drop(ManuallyDrop::into_inner(m.shared));
        Ok(())
    }

    /// Whether the service takes commands.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        *self.phase.lock() == Phase::Ready && self.domain_up() && self.channel_open()
    }

    /// Waits until the service takes commands, or `over` holds, which [`Self::wake`] has looked
    /// at again. Whether it takes them.
    pub fn wait_ready(&self, s: &Sleepable, over: &dyn Fn() -> bool) -> bool {
        self.wake.wait_until(s, || over() || self.is_ready());
        self.is_ready()
    }

    /// Wakes who waits in [`Self::wait_ready`].
    pub fn wake(&self) {
        self.wake.wake_all();
    }

    /// Asks for a power domain or a clock of the sound hardware, which is on afterwards.
    pub fn request(&self, s: &Sleepable, what: Resource) -> Result<(), Error> {
        let how = (resource::REQUEST, resource::REQUESTED);
        what.answer(&self.command(s, resource::KEEPER, how, &what.request())?)
    }

    /// Gives back what [`Self::request`] got.
    pub fn release(&self, s: &Sleepable, what: Resource) -> Result<(), Error> {
        let how = (resource::RELEASE, resource::RELEASED);
        what.answer(&self.command(s, resource::KEEPER, how, &what.release())?)
    }

    /// Has the DSP read and write shared memory.
    fn check_memory(&self, s: &Sleepable) -> Result<(), Error> {
        let page = self.map(s, 1)?;
        let stop = (memory::STOP_GRAPHS, gpr::RESULT);
        let answer = self.command(s, gpr::MANAGER, stop, &page.shared.ask(page.handle));
        let reached = page.shared.reached(&answer);
        self.unmap(s, page)?;
        match answer {
            _ if reached => Ok(()),
            Err(e) => Err(e),
            Ok(_) => Err(Error::Malformed),
        }
    }

    /// The thread.
    fn run(self: &Arc<Self>, s: &Sleepable) {
        {
            // Held until the channel is kept: its client sends on it as soon as it is open.
            let mut router = self.router.lock();
            let client = Arc::new(Router(Arc::clone(self)));
            match self.channels.open(ROUTER.0, ROUTER.1, client) {
                Ok(p) => *router = Some(Arc::new(p)),
                Err(_) => {
                    drop(router);
                    return self.failed(Error::Busy);
                }
            }
        }
        while !self.stopping() {
            *self.phase.lock() = Phase::Waiting;
            *self.reached.lock() = None;
            self.wake
                .wait_until(s, || self.stopping() || self.domain_up());
            if self.stopping() {
                return;
            }
            *self.phase.lock() = Phase::Opening;
            if let Err(e) = self.open_commands() {
                return self.failed(e);
            }
            self.wake.wait_until(s, || {
                self.stopping() || !self.domain_up() || self.channel_open()
            });
            if self.stopping() || !self.domain_up() {
                continue;
            }
            *self.phase.lock() = Phase::Asking;
            match self.ask(s) {
                Ok(()) => {
                    *self.phase.lock() = Phase::Ready;
                    self.log(format_args!("sound service is ready"));
                    let reached = self.check_memory(s);
                    if let (Ok(_), Err(e)) = (&self.memory, reached) {
                        self.log(format_args!("it does not reach shared memory: {e:?}"));
                    }
                    *self.reached.lock() = Some(reached);
                    self.wake.wake_all();
                }
                Err(Error::Down) => continue,
                Err(e) => self.failed(e),
            }
            // Until it goes: a service that failed is not asked again before that.
            self.wake.wait_until(s, || {
                self.stopping() || !self.domain_up() || !self.channel_open()
            });
            if !self.stopping() && *self.phase.lock() == Phase::Ready {
                self.log(format_args!("sound service went down"));
            }
        }
    }

    fn failed(&self, e: Error) {
        self.log(format_args!("no sound service: {e:?}"));
        *self.phase.lock() = Phase::Failed(e);
    }

    /// Opens the commands' channel the first time.
    fn open_commands(self: &Arc<Self>) -> Result<(), Error> {
        let mut commands = self.commands.lock();
        if commands.is_none() {
            let client = Arc::new(Commands(Arc::clone(self)));
            let port = self.channels.open(COMMANDS.0, COMMANDS.1, client);
            *commands = Some(Arc::new(port.map_err(|_| Error::Busy)?));
        }
        Ok(())
    }

    /// Asks the service until it is ready.
    fn ask(&self, s: &Sleepable) -> Result<(), Error> {
        let mut last = Error::Timeout;
        for again in 0..TRIES {
            let answer = self.command(s, gpr::MANAGER, (gpr::GET_STATE, gpr::STATE), &[]);
            if gpr::is_ready(&answer)? {
                if again > 0 {
                    let n = again + 1;
                    self.log(format_args!("asked {n} times; before that: {last:?}"));
                }
                return Ok(());
            }
            last = answer.err().unwrap_or(Error::Timeout);
            let mut over = || self.stopping() || !self.domain_up();
            if bus::manager().wait_timeout(s, &self.wake, &mut over, SECOND) {
                return Err(Error::Down);
            }
        }
        Err(last)
    }

    fn describe(&self, out: &mut Vec<u8>) {
        let phase = *self.phase.lock();
        let domain = self.watch.lock().state();
        let text = match (phase, domain) {
            (Phase::Waiting, Domain::NoRegistry) => "waiting for the service registry".into(),
            (Phase::Waiting, Domain::Asked) => "waiting for the registry's answer".into(),
            (Phase::Waiting, Domain::Refused(e)) => {
                alloc::format!("the registry refused with error {e}")
            }
            (Phase::Waiting, _) => String::from("waiting for the sound domain"),
            (Phase::Opening, _) => "waiting for its channel".into(),
            (Phase::Asking, _) => "waiting for its answer".into(),
            (Phase::Ready, _) => "ready".into(),
            (Phase::Failed(e), _) => alloc::format!("failed ({e:?})"),
        };
        out.extend_from_slice(text.as_bytes());
    }

    fn describe_memory(&self, out: &mut Vec<u8>) {
        let text = match (&self.memory, *self.reached.lock()) {
            (Err(why), _) => alloc::format!("none: {why}"),
            (Ok(_), None) => "not checked yet".into(),
            (Ok(_), Some(Ok(()))) => "reached by the DSP".into(),
            (Ok(_), Some(Err(e))) => alloc::format!("not reached by the DSP ({e:?})"),
        };
        out.extend_from_slice(text.as_bytes());
    }

    fn services(&self, out: &mut Vec<u8>) {
        let watch = self.watch.lock();
        for (n, s) in watch.services().iter().enumerate() {
            let gap = if n > 0 { " " } else { "" };
            let text = alloc::format!(
                "{gap}{}/{:#x}@{}:{}",
                s.id,
                s.instance,
                s.at.node,
                s.at.port
            );
            out.extend_from_slice(text.as_bytes());
        }
    }
}

/// `qcom_spfN`.
#[derive(Debug)]
pub struct QcomSpf {
    spf: Arc<Spf>,
    hardware: Vec<Hardware>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl Driver for QcomSpf {
    const NAME: &'static str = "qcom_spf";
    const IDS: Ids = Ids::Nexus(&[CLASS]);

    fn describe(_: &Ident) -> String {
        DESC.into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let channels = cx.bus_data_arc::<Channels>().ok_or(AttachError::Decline)?;
        let memory = Memory::new(cx);
        if let Err(why) = &memory {
            bus::manager().log(format_args!(
                "qcom_spf{}: no memory to share with the DSP: {why}",
                cx.unit()
            ));
        }
        Ok(Self {
            spf: Arc::new(Spf {
                unit: cx.unit(),
                memory,
                reached: SpinLock::new(None),
                channels,
                router: SpinLock::new(None),
                commands: SpinLock::new(None),
                open: AtomicBool::new(false),
                watch: SpinLock::new(Watch::new()),
                calls: SpinLock::new(Calls::default()),
                listener: SpinLock::new(None),
                phase: SpinLock::new(Phase::Waiting),
                stop: AtomicBool::new(false),
                wake: WaitQueue::new(),
            }),
            hardware: cx.resources().to_vec(),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let spf = Arc::clone(&self.spf);
        let thread = sched::spawn("qcom_spf", sched::Priority::KERNEL, move |s| spf.run(s))
            .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
        if !self.hardware.is_empty() {
            let part = cx.add_child(
                Ident::AcpiChild {
                    class: HARDWARE,
                    desc: "Qualcomm sound hardware",
                },
                Some(Arc::clone(&self.spf) as Arc<dyn Any + Send + Sync>),
                self.hardware.clone(),
            );
            cx.hand_on_lines(part);
        }
        let unit = self.spf.unit;
        bus::manager().sysctl(cx.sleepable(), &mut |t| {
            let Some(node) = bus::device_node(t, Self::NAME, unit) else {
                return;
            };
            let mut add = |name, what, show: fn(&Spf, &mut Vec<u8>)| {
                let spf = Arc::clone(&self.spf);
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
                        show(&spf, out);
                        out.push(0);
                        Ok(())
                    }),
                );
            };
            add("state", "The sound service's state", Spf::describe);
            add("memory", "Memory shared with the DSP", Spf::describe_memory);
            add(
                "services",
                "Services the DSP offers: number/instance@node:port",
                Spf::services,
            );
        });
        Ok(())
    }

    /// Its channels cannot be closed, nor opened a second time.
    fn may_detach(&self) -> Result<(), Busy> {
        if self.spf.router.lock().is_some() {
            Err(Busy)
        } else {
            Ok(())
        }
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        self.spf.stop.store(true, Ordering::Release);
        self.spf.wake.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
        // Each refers back to this driver's state until it is dropped.
        let router = self.spf.router.lock().take();
        let commands = self.spf.commands.lock().take();
        drop((router, commands));
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<QcomSpf>();
