// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_glinkN`: the link to one processor, a child of the driver that starts it.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, Resource, StartCx, StopCx,
    StopReason,
};
use qcom_ipcc::doorbell::Signal;
use qcom_ipcc::smem::{Error, Item};
use qcom_ipcc::{Ipcc, Window};
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use sysctl::Number;

use crate::link::{Link, Refused};
use crate::pipe::{Broken, INDEXES, Pipes};
use crate::ports::{Client, Ports};

/// What the driver that starts a processor names its child.
pub const CLASS: &str = "glink";

/// The shared memory items of a link: the indexes, this side's ring, the other side's.
const ITEM_INDEXES: u16 = 478;
const ITEM_TX: u16 = 479;
const ITEM_RX: u16 = 480;
const RING: u32 = 16384;

const MS: u64 = 1_000_000;

/// The processor at the other end: the bus data of a [`CLASS`] child.
#[derive(Debug)]
pub struct Edge {
    /// Its number in the shared memory.
    pub host: u16,
    /// Its doorbell for the message rings.
    pub signal: Signal,
    /// What it is, in messages.
    pub name: &'static str,
    /// The class and description of the child that uses its channels. Its bus data are the
    /// [`Channels`].
    pub user: (&'static str, &'static str),
    running: AtomicBool,
    wake: WaitQueue,
}

impl Edge {
    /// The processor, which does not run yet.
    #[must_use]
    pub fn new(
        name: &'static str,
        host: u16,
        signal: Signal,
        user: (&'static str, &'static str),
    ) -> Self {
        Self {
            user,
            host,
            signal,
            name,
            running: AtomicBool::new(false),
            wake: WaitQueue::new(),
        }
    }

    /// Says that the processor runs, for good.
    pub fn started(&self) {
        self.running.store(true, Ordering::Release);
        self.wake.wake_all();
    }
}

/// How far the link got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// For the processor to be started.
    Waiting,
    /// For its half of the rings.
    Joining,
    /// For its version.
    Greeting,
    Up,
    /// And why, which is logged too.
    Failed(&'static str),
    /// Detached before it began.
    Stopped,
}

/// The link and its users, which change together.
struct Wired {
    link: Link,
    ports: Ports,
}

struct Shared {
    unit: u32,
    edge: Arc<Edge>,
    state: SpinLock<State>,
    link: SpinLock<Wired>,
    /// The indexes when they were last looked at.
    indexes: SpinLock<[u32; 8]>,
    /// The doorbell rang.
    rang: AtomicBool,
    stop: AtomicBool,
}

fn why(e: Error) -> &'static str {
    match e {
        Error::Unsupported => "unknown shared memory",
        Error::NoPartition => "no shared memory with it",
        Error::NoItem => "a shared memory item is missing",
        Error::Full => "the shared memory is full",
        Error::Corrupt => "the shared memory is damaged",
        Error::Locked => "the shared memory stays locked",
    }
}

impl Shared {
    fn log(&self, what: core::fmt::Arguments<'_>) {
        bus::manager().log(format_args!("qcom_glink{}: {what}", self.unit));
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Something is to be done, besides what the doorbell says.
    fn poke(&self) {
        self.rang.store(true, Ordering::Release);
        self.edge.wake.wake_all();
    }

    fn sleep(&self, s: &Sleepable, ms: u64) {
        bus::manager().wait_timeout(s, &self.edge.wake, &mut || self.stopping(), ms * MS);
    }

    /// The thread.
    fn run(self: &Arc<Self>, s: &Sleepable) {
        let up = || self.edge.running.load(Ordering::Acquire);
        self.edge.wake.wait_until(s, || self.stopping() || up());
        {
            let mut state = self.state.lock();
            if self.stopping() {
                *state = State::Stopped;
                return;
            }
            *state = State::Joining;
        }
        let Some(ipcc) = qcom_ipcc::service() else {
            return self.failed("no doorbells");
        };
        let mut pipes = match self.join(s, &ipcc) {
            Ok(Some(p)) => p,
            Ok(None) => return,
            Err(e) => return self.failed(e),
        };
        let me = Arc::clone(self);
        let rung = Arc::new(move || me.poke());
        if !ipcc.doorbells.listen(self.edge.signal, rung) {
            return self.failed("its doorbell is taken");
        }
        *self.state.lock() = State::Greeting;
        // What was written before anyone listened.
        self.rang.store(true, Ordering::Relaxed);
        let end = self.serve(s, &ipcc, &mut pipes);
        ipcc.doorbells.unlisten(self.edge.signal);
        if let Err(Broken(e)) = end {
            self.failed(e);
            let calls = self.link.lock().ports.end();
            for call in calls {
                call.make();
            }
        }
    }

    fn failed(&self, why: &'static str) {
        self.log(format_args!("no link to the {}: {why}", self.edge.name));
        *self.state.lock() = State::Failed(why);
    }

    /// The rings, once the other side made its own. `None` if the driver stops first.
    fn join(
        &self,
        s: &Sleepable,
        ipcc: &Ipcc,
    ) -> Result<Option<Pipes<Item<Window>>>, &'static str> {
        let host = self.edge.host;
        let mut pause = || bus::manager().sleep_ms(s, 1);
        let smem = &ipcc.smem;
        let indexes = smem
            .get_or_allocate(host, ITEM_INDEXES, INDEXES, true, &mut pause)
            .map_err(why)?;
        let tx = smem
            .get_or_allocate(host, ITEM_TX, RING, false, &mut pause)
            .map_err(why)?;
        if indexes.len() < INDEXES as usize {
            return Err("its shared indexes are too small");
        }
        let rx = loop {
            match smem.get(host, ITEM_RX, &mut pause) {
                Ok(rx) => break rx,
                Err(Error::NoItem) => {}
                Err(e) => return Err(why(e)),
            }
            self.sleep(s, 100);
            if self.stopping() {
                return Ok(None);
            }
        };
        let (tx_len, rx_len) = (tx.len(), rx.len());
        Pipes::new(indexes, (tx, tx_len), (rx, rx_len))
            .map(Some)
            .map_err(|e| e.0)
    }

    /// Answers the other side until the driver stops.
    fn serve(
        &self,
        s: &Sleepable,
        ipcc: &Ipcc,
        pipes: &mut Pipes<Item<Window>>,
    ) -> Result<(), Broken> {
        let (mut events, mut calls) = (Vec::new(), Vec::new());
        loop {
            // Taken before the ring is looked at: a later ring is about something later.
            self.rang.store(false, Ordering::Relaxed);
            core::sync::atomic::fence(Ordering::SeqCst);
            let (more, ring, blocked) = {
                let mut wired = self.link.lock();
                let Wired { link, ports } = &mut *wired;
                let more = link.receive(pipes, &mut events)?;
                calls.extend(events.drain(..).filter_map(|e| ports.event(e)));
                ports.open(link);
                let ring = link.flush(pipes)?;
                (more, ring, link.blocked())
            };
            if ring {
                ipcc.doorbells.ring(self.edge.signal);
            }
            *self.indexes.lock() = pipes.raw();
            self.now_up();
            for call in calls.drain(..) {
                call.make();
            }
            if self.stopping() {
                return Ok(());
            }
            if more {
                continue;
            }
            let due = || self.stopping() || self.rang.load(Ordering::Acquire);
            if blocked {
                // The other side does not say when it has read.
                bus::manager().wait_timeout(s, &self.edge.wake, &mut || due(), 10 * MS);
            } else {
                self.edge.wake.wait_until(s, due);
            }
        }
    }

    fn now_up(&self) {
        let up = self.link.lock().link.up();
        let mut state = self.state.lock();
        let news = up && *state == State::Greeting;
        if news {
            *state = State::Up;
        }
        drop(state);
        if news {
            self.log(format_args!("link to the {} is up", self.edge.name));
        }
    }

    fn describe(&self, out: &mut Vec<u8>) {
        let state = *self.state.lock();
        out.extend_from_slice(match state {
            State::Waiting => b"waiting for the processor".as_slice(),
            State::Joining => b"waiting for its half of the rings",
            State::Greeting => b"waiting for its version",
            State::Up => b"up",
            State::Failed(_) => b"failed",
            State::Stopped => b"stopped",
        });
        if let State::Failed(why) = state {
            out.extend_from_slice(alloc::format!(" ({why})").as_bytes());
        }
        if state != State::Up {
            let indexes = *self.indexes.lock();
            out.extend_from_slice(alloc::format!(", indexes {indexes:x?}").as_bytes());
        }
        let strays = self.link.lock().link.strays();
        if strays > 0 {
            out.extend_from_slice(alloc::format!(", {strays} stray messages").as_bytes());
        }
    }
}

/// The channels of a link: the bus data of its [`Edge::user`].
pub struct Channels(Arc<Shared>);

impl core::fmt::Debug for Channels {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Channels").field(&self.0.edge.name).finish()
    }
}

impl Channels {
    /// Opens channel `name` for `client`, with `count` receive buffers of `size` bytes, once the
    /// other side offers it: then [`Client::ready`] is called. No channel is ever closed, so
    /// there is one driver for each.
    pub fn open(
        &self,
        name: &'static str,
        (count, size): (u32, u32),
        client: Arc<dyn Client>,
    ) -> Result<Port, Refused> {
        let mut wired = self.0.link.lock();
        let port = wired.ports.want(name, (count, size), client)?;
        drop(wired);
        self.0.poke();
        Ok(Port {
            shared: Arc::clone(&self.0),
            port,
        })
    }
}

/// An open channel, or one that will be. Its driver is told no more once this is dropped.
pub struct Port {
    shared: Arc<Shared>,
    port: usize,
}

impl core::fmt::Debug for Port {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Port").field(&self.port).finish()
    }
}

impl Port {
    /// Sends a message, in order with the others.
    pub fn send(&self, data: &[u8]) -> Result<(), Refused> {
        let mut wired = self.shared.link.lock();
        let local = wired.ports.local(self.port).ok_or(Refused::NoChannel)?;
        wired.link.send(local, data)?;
        drop(wired);
        self.shared.poke();
        Ok(())
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        // Dropped without the lock: it may hold the last of what it refers to.
        let client = self.shared.link.lock().ports.release(self.port);
        drop(client);
    }
}

/// `qcom_glinkN`.
pub struct Glink {
    shared: Arc<Shared>,
    /// The processor's hardware beside it, for the link's user.
    resources: Vec<Resource>,
    thread: SpinLock<Option<Arc<Thread>>>,
}

impl core::fmt::Debug for Glink {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Glink")
            .field("edge", &self.shared.edge)
            .field("state", &*self.shared.state.lock())
            .finish_non_exhaustive()
    }
}

impl Driver for Glink {
    const NAME: &'static str = "qcom_glink";
    const IDS: Ids = Ids::Nexus(&[CLASS]);

    fn describe(_: &Ident) -> String {
        "Qualcomm GLINK channels".into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let edge = cx.bus_data_arc::<Edge>().ok_or(AttachError::Decline)?;
        Ok(Self {
            shared: Arc::new(Shared {
                unit: cx.unit(),
                edge,
                state: SpinLock::new(State::Waiting),
                link: SpinLock::new(Wired {
                    link: Link::new(),
                    ports: Ports::default(),
                }),
                indexes: SpinLock::new([0; 8]),
                rang: AtomicBool::new(false),
                stop: AtomicBool::new(false),
            }),
            resources: cx.resources().to_vec(),
            thread: SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let shared = Arc::clone(&self.shared);
        let thread = sched::spawn("qcom_glink", sched::Priority::KERNEL, move |s| {
            shared.run(s);
        })
        .map_err(|_| AttachError::NoMemory)?;
        *self.thread.lock() = Some(thread);
        let (class, desc) = self.shared.edge.user;
        let channels: Arc<dyn Any + Send + Sync> = Arc::new(Channels(Arc::clone(&self.shared)));
        let user = cx.add_child(
            Ident::AcpiChild { class, desc },
            Some(channels),
            self.resources.clone(),
        );
        cx.hand_on_lines(user);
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
            add("state", "The link's state", Shared::describe);
            add("channels", "Channels the processor offers", |s, out| {
                let wired = s.link.lock();
                for (n, name) in wired.link.channels().enumerate() {
                    if n > 0 {
                        out.push(b' ');
                    }
                    out.extend_from_slice(name.as_bytes());
                }
            });
        });
        Ok(())
    }

    /// The other side cannot be told to begin again, so a link that was joined stays.
    fn may_detach(&self) -> Result<(), Busy> {
        match *self.shared.state.lock() {
            State::Joining | State::Greeting | State::Up => Err(Busy),
            State::Waiting | State::Failed(_) | State::Stopped => Ok(()),
        }
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.edge.wake.wake_all();
        let thread = self.thread.lock().take();
        if let Some(t) = thread {
            t.join(cx.sleepable());
        }
    }
}

/// The declaration for the build's driver table.
pub const DRIVER: DriverDecl = DriverDecl::of::<Glink>();
