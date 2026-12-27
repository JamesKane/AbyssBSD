// SPDX-License-Identifier: BSD-2-Clause
//! `qcom_glinkN`: the link to one processor, a child of the driver that starts it.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::errno::Errno;
use abi::sysctl::{ctlflag, ctltype};
use bus::{
    AttachCx, AttachError, Busy, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason,
};
use qcom_ipcc::doorbell::Signal;
use qcom_ipcc::smem::{Error, Item};
use qcom_ipcc::{Ipcc, Window};
use sched::{Sleepable, Thread, WaitQueue};
use sync::SpinLock;
use sysctl::Number;

use crate::link::Link;
use crate::pipe::{Broken, INDEXES, Pipes};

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
    running: AtomicBool,
    wake: WaitQueue,
}

impl Edge {
    /// The processor, which does not run yet.
    #[must_use]
    pub fn new(name: &'static str, host: u16, signal: Signal) -> Self {
        Self {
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

struct Shared {
    unit: u32,
    edge: Arc<Edge>,
    state: SpinLock<State>,
    link: SpinLock<Link>,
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
        let rung = Arc::new(move || {
            me.rang.store(true, Ordering::Release);
            me.edge.wake.wake_all();
        });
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
        let mut events = Vec::new();
        loop {
            // Taken before the ring is looked at: a later ring is about something later.
            self.rang.store(false, Ordering::Relaxed);
            core::sync::atomic::fence(Ordering::SeqCst);
            let (more, ring, blocked) = {
                let mut link = self.link.lock();
                let more = link.receive(pipes, &mut events)?;
                let ring = link.flush(pipes)?;
                (more, ring, link.blocked())
            };
            if ring {
                ipcc.doorbells.ring(self.edge.signal);
            }
            // No driver has a channel open, so there is nobody to tell of the rest.
            events.clear();
            *self.indexes.lock() = pipes.raw();
            self.now_up();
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
        let up = self.link.lock().up();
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
        let strays = self.link.lock().strays();
        if strays > 0 {
            out.extend_from_slice(alloc::format!(", {strays} stray messages").as_bytes());
        }
    }
}

/// `qcom_glinkN`.
pub struct Glink {
    shared: Arc<Shared>,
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
                link: SpinLock::new(Link::new()),
                indexes: SpinLock::new([0; 8]),
                rang: AtomicBool::new(false),
                stop: AtomicBool::new(false),
            }),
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
                let link = s.link.lock();
                for (n, name) in link.channels().enumerate() {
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
