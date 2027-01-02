// SPDX-License-Identifier: BSD-2-Clause
//! Decoder sessions of the video codec's firmware (Iris specification 02 §5): what a user of
//! the codec asks of one, in the order the firmware wants it, and what the firmware sends
//! back, sorted as it comes in the codec's interrupt thread.
//!
//! A session's user gives it buffers by their address as the codec sees it and takes back
//! what is done: stream buffers that were read, pictures, and the stream's settings when
//! the firmware has found them or they change. The buffers the firmware works in, and the
//! pictures it keeps for reference, are the session's own.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use qcom_iris::boot;
use qcom_iris::hfi;
use qcom_iris::session::{self, Buffer, Kind, Numbers, One, Port, Settings};
use qcom_iris::sizes::{self, Codec, Picture};
use sched::Sleepable;
use sync::SpinLock;
use vm::dma::{DmaCoherent, Lent};

use super::{Shared, State, Video};

/// How many sessions the firmware takes at once (Iris specification 03 §1).
pub(crate) const SESSIONS: usize = 16;
/// How many of each thing a session keeps until its user takes it.
const KEPT: usize = 64;
/// How long the firmware may take to answer a command, in nanoseconds.
const ANSWER_NS: u64 = 3_000_000_000;
/// The pause between the answer to the last stop and the close: a close that follows the
/// stops at once leaves the firmware of the Radxa Dragon Q8B deaf, one time in some dozens.
const BEFORE_CLOSE_NS: u64 = 100_000_000;
/// In a packet's flags from the firmware: the command failed.
const FAILED: u32 = 0xC;
/// Picture types that are not shown (Iris specification 03 §5.3).
const NOT_SHOWN: u32 = 0x40;

/// What went wrong with a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// The firmware does not run, or failed: nothing works until the machine restarts.
    Firmware(String),
    /// No answer in time to this.
    Silent(&'static str),
    /// The firmware refused a command or reported an error: the packet's kind and flags.
    Refused(u32, u32),
    NoMemory,
    /// Too many sessions, or a step out of its order.
    Busy(&'static str),
}

impl Trouble {
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Firmware(why) => why.clone(),
            Self::Silent(what) => format!("no answer in 3 s to {what}"),
            Self::Refused(kind, flags) => format!("{kind:#x} came with flags {flags:#x}"),
            Self::NoMemory => "no memory for a buffer".into(),
            Self::Busy(why) => (*why).into(),
        }
    }
}

/// A picture the firmware has filled, or given back empty.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Done {
    pub index: u32,
    pub data_at: u32,
    pub bytes: u32,
    pub stamp: u64,
    /// The last of a drain, or the last before the stream's settings change.
    pub last: bool,
    /// The last of a drain.
    pub drained: bool,
    /// Not to be shown: damaged, or empty with no reason.
    pub bad: bool,
    /// The firmware's picture type (1 IDR, 2 P, 4 B, 8 I, ...), 0 if it did not say.
    pub kind: u32,
}

/// What the interrupt thread keeps of a session, all of it made before the session starts.
struct Seen {
    settings: Settings,
    /// The settings came, or changed, and the user has not taken them.
    change: bool,
    /// The stream's port waits for the user to take a change.
    paused: bool,
    answered: VecDeque<(u32, u32)>,
    stream_back: VecDeque<u32>,
    pictures: VecDeque<Done>,
    /// Addresses of the session's own buffers that the firmware has let go.
    released: VecDeque<(Kind, u32, u64)>,
    /// An encoder's: what comes back filled is the stream, and what comes back read is a
    /// picture. The two are kept where a decoder's pictures and stream buffers are.
    encoder: bool,
    /// The pictures' port runs, and the firmware has yet to say on it that the stream's
    /// settings changed: until it has, it is not done with the pictures of the old ones.
    pictures_run: bool,
    owed: bool,
    /// What came with the buffer that follows in the same message.
    picture_kind: u32,
    damaged: bool,
    error: Option<(u32, u32)>,
    dropped: u32,
}

impl Seen {
    fn push<T>(queue: &mut VecDeque<T>, one: T, dropped: &mut u32) {
        if queue.len() < KEPT {
            queue.push_back(one);
        } else {
            *dropped += 1;
        }
    }
}

/// One of the session's own buffers.
struct Own {
    kind: Kind,
    buffer: Buffer,
    /// Asked back from the firmware, which has not yet let it go.
    asked_back: bool,
    /// Held for the firmware; freed with the entry.
    _memory: Lent,
}

/// How long the firmware is given to finish the pictures before a change of settings when
/// their port is stopped under it.
const CHANGE_NS: u64 = 500_000_000;

/// The most of a session's own buffer that is asked for as one run of memory.
const PIECE: u64 = 2 << 20;

/// Zeroed memory of `bytes` for the firmware alone, which sees it as one run from the
/// address the lease has: runs of at most [`PIECE`], since a working buffer is tens of
/// megabytes and the memory is not to be had in one run of that.
fn own_memory(m: &Shared, bytes: u64) -> Result<Lent, Trouble> {
    let domain = m.tag.domain().ok_or(Trouble::NoMemory)?;
    let bytes = bytes.max(1).next_multiple_of(0x1000);
    let mut pieces: Vec<DmaCoherent<u8>> = Vec::new();
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    let mut left = bytes;
    while left != 0 {
        let now = left.min(PIECE);
        let len = usize::try_from(now).map_err(|_| Trouble::NoMemory)?;
        let piece = m
            .pieces
            .coherent::<u8>(len)
            .map_err(|_| Trouble::NoMemory)?;
        ranges.push((piece.phys_addr(), now));
        pieces.push(piece);
        left -= now;
    }
    Lent::new(domain, &ranges, true, m.tag.constraints(), Arc::new(pieces))
        .map_err(|_| Trouble::NoMemory)
}

/// A session of the firmware: a decoder's, or an encoder's.
pub(crate) struct Session {
    pub(crate) id: u32,
    pub(crate) codec: Codec,
    seen: SpinLock<Seen>,
    own: SpinLock<Vec<Own>>,
    /// What was done once: the pictures' port subscribed, the stream's port started.
    steps: SpinLock<Steps>,
    /// Who is told, in the interrupt thread, that the firmware sent something.
    watcher: SpinLock<Option<Arc<dyn Watcher>>>,
    /// It makes a stream from pictures (02 §6).
    encoder: bool,
}

/// A session's user that takes what the firmware sends as it comes.
pub(crate) trait Watcher: Send + Sync {
    /// Something came for `session`: in the codec's interrupt thread, with no lock held.
    /// Nothing here may wait for the firmware.
    fn came(&self, session: &Session);
}

#[derive(Default)]
struct Steps {
    stream_started: bool,
    /// The stream's port runs now.
    stream_running: bool,
    pictures_subscribed: bool,
    pictures_started: bool,
    /// How many rounds of working buffers were given: their index for the firmware.
    rounds: u32,
    format: Option<Picture>,
}

impl Video {
    /// Sends the message `make` numbers, in its turn among the sessions' messages.
    pub(super) fn send(
        &self,
        m: &Shared,
        make: impl FnOnce(&mut Numbers) -> One,
    ) -> Result<(), Trouble> {
        self.send_if(m, |n| Some(make(n)))
    }

    /// The same, of a message there may be none of.
    fn send_if(
        &self,
        m: &Shared,
        make: impl FnOnce(&mut Numbers) -> Option<One>,
    ) -> Result<(), Trouble> {
        if let Some(why) = self.answers.lock().failed.clone() {
            return Err(Trouble::Firmware(why));
        }
        let _turn = self.sending.lock();
        let mut n = Numbers {
            message: self.messages.load(Ordering::Acquire),
            packet: self.packets.load(Ordering::Acquire),
        };
        let Some(one) = make(&mut n) else {
            return Ok(());
        };
        self.messages.store(n.message, Ordering::Release);
        self.packets.store(n.packet, Ordering::Release);
        hfi::send(m, one.words())
            .map_err(|e| Trouble::Firmware(format!("a message not sent: {e:?}")))?;
        boot::ring(self);
        Ok(())
    }

    /// The memory shared with a firmware that runs.
    pub(super) fn running(&self) -> Result<Arc<Shared>, Trouble> {
        let runs = *self.state.lock() == State::Running && self.answers.lock().version.is_some();
        if !runs {
            return Err(Trouble::Firmware("the firmware does not run".into()));
        }
        self.shared
            .lock()
            .clone()
            .ok_or_else(|| Trouble::Firmware("no shared memory".into()))
    }

    /// The codec's interrupt hands a session's packets to it: errors first, then what comes
    /// with a buffer, then properties, then commands, so that what comes with a command is
    /// known when the command is acted on (02 §5.1).
    pub(super) fn keep(&self, message: &hfi::Message<'_>) {
        let rank = |kind: u32| match kind >> 24 {
            4 | 5 | 8 => 0,
            6 => 1,
            3 => 2,
            _ => 3,
        };
        let Some(session) = self
            .sessions
            .lock()
            .iter()
            .find(|s| s.id == message.session)
            .cloned()
        else {
            return;
        };
        {
            let mut seen = session.seen.lock();
            // What comes with a buffer comes in the buffer's own message.
            seen.damaged = false;
            seen.picture_kind = 0;
            for pass in 0..4 {
                for p in message.packets().filter(|p| rank(p.kind) == pass) {
                    seen.take(&p);
                }
            }
        }
        let watcher = session.watcher.lock().clone();
        if let Some(w) = watcher {
            w.came(&session);
        }
    }

    /// Opens a session for `codec`.
    pub(crate) fn open(&self, s: &Sleepable, codec: Codec) -> Result<Arc<Session>, Trouble> {
        self.open_as(s, codec, false)
    }

    /// Opens a session that decodes `codec`, or with `encoder` makes a stream of it.
    pub(crate) fn open_as(
        &self,
        s: &Sleepable,
        codec: Codec,
        encoder: bool,
    ) -> Result<Arc<Session>, Trouble> {
        let number = if encoder {
            qcom_iris::encode::number(codec).ok_or(Trouble::Busy("a codec it does not encode"))?
        } else {
            codec.number()
        };
        let m = self.running()?;
        let id = 0x0AB5_0000 | (self.opened.fetch_add(1, Ordering::AcqRel) & 0xFFFF).max(1);
        let session = Arc::new(Session {
            id,
            codec,
            seen: SpinLock::new(Seen {
                settings: Settings::guess(codec),
                change: false,
                paused: false,
                answered: VecDeque::with_capacity(KEPT),
                stream_back: VecDeque::with_capacity(KEPT),
                pictures: VecDeque::with_capacity(KEPT),
                released: VecDeque::with_capacity(KEPT),
                encoder,
                pictures_run: false,
                owed: false,
                picture_kind: 0,
                damaged: false,
                error: None,
                dropped: 0,
            }),
            own: SpinLock::new(Vec::new()),
            steps: SpinLock::new(Steps::default()),
            watcher: SpinLock::new(None),
            encoder,
        });
        {
            let mut all = self.sessions.lock();
            if all.len() >= SESSIONS {
                return Err(Trouble::Busy("the firmware takes no more sessions"));
            }
            all.push(Arc::clone(&session));
        }
        let opened = self
            .send(&m, |n| n.open(id))
            .and_then(|()| session.answer(self, s, session::OPEN, Port::None, "the opening"))
            .and_then(|()| self.send(&m, |n| n.choice(id, session::CODEC, Port::None, number)));
        if let Err(e) = opened {
            self.forget(&session);
            return Err(e);
        }
        Ok(session)
    }

    fn forget(&self, session: &Arc<Session>) {
        self.sessions.lock().retain(|s| !Arc::ptr_eq(s, session));
    }
}

impl Seen {
    fn take(&mut self, p: &hfi::Packet<'_>) {
        match p.kind >> 24 {
            4 | 5 | 8 => self.error = Some((p.kind, p.flags)),
            6 => self.damaged |= p.kind == session::DATA_CORRUPT || p.kind == session::OVERFLOW,
            3 => {
                if p.kind == session::PICTURE_TYPE {
                    self.picture_kind = p.payload.first().copied().unwrap_or(0);
                } else {
                    self.settings.take(p.kind, p.payload);
                }
            }
            _ if p.flags & FAILED != 0 => self.error = Some((p.kind, p.flags)),
            // The firmware says it again on the pictures' port once that is subscribed:
            // the stream's is the one that counts.
            _ if p.kind == session::SETTINGS_CHANGE => {
                if p.port == Port::Stream as u32 {
                    self.change = true;
                    self.paused = true;
                    self.owed = self.pictures_run;
                } else {
                    self.owed = false;
                }
            }
            _ if p.kind == session::BUFFER => self.buffer(p.payload),
            _ => Self::push(&mut self.answered, (p.kind, p.port), &mut self.dropped),
        }
    }

    fn buffer(&mut self, payload: &[u32]) {
        let Some(b) = Buffer::parse(payload) else {
            return;
        };
        match b.kind {
            Kind::Picture if self.encoder => {
                Self::push(&mut self.stream_back, b.index, &mut self.dropped);
            }
            Kind::Stream if !self.encoder => {
                Self::push(&mut self.stream_back, b.index, &mut self.dropped);
            }
            Kind::Picture | Kind::Stream => {
                let last = b.flags & (session::LAST_OF_DRAIN | session::LAST_BEFORE_CHANGE) != 0;
                let done = Done {
                    index: b.index,
                    data_at: b.data_at,
                    bytes: b.data_bytes,
                    stamp: b.stamp,
                    last,
                    drained: b.flags & session::LAST_OF_DRAIN != 0,
                    bad: !self.encoder
                        && (self.damaged
                            || self.picture_kind & NOT_SHOWN != 0
                            || (b.data_bytes == 0 && !last)),
                    kind: self.picture_kind,
                };
                self.picture_kind = 0;
                self.damaged = false;
                Self::push(&mut self.pictures, done, &mut self.dropped);
            }
            // A buffer of the session's own that comes back is let go, whether it was asked
            // back or its port stopped (02 §5.3).
            kind => Self::push(
                &mut self.released,
                (kind, b.index, b.address),
                &mut self.dropped,
            ),
        }
    }
}

impl Session {
    /// Sets who is told of what the firmware sends, or nobody.
    pub(crate) fn watch(&self, watcher: Option<Arc<dyn Watcher>>) {
        *self.watcher.lock() = watcher;
    }

    /// Waits until `done` says so of what the firmware sent, for at most `ns`. True if it
    /// did; an error if the firmware or the session failed meanwhile.
    fn wait(
        &self,
        v: &Video,
        s: &Sleepable,
        ns: u64,
        done: &mut dyn FnMut(&mut Seen) -> bool,
    ) -> Result<bool, Trouble> {
        let mut check = || -> Option<Result<bool, Trouble>> {
            if let Some(why) = v.answers.lock().failed.clone() {
                return Some(Err(Trouble::Firmware(why)));
            }
            let mut seen = self.seen.lock();
            if let Some((kind, flags)) = seen.error {
                return Some(Err(Trouble::Refused(kind, flags)));
            }
            done(&mut seen).then_some(Ok(true))
        };
        let mut result = check();
        if result.is_none() {
            let came = bus::manager().wait_timeout(
                s,
                &v.answered,
                &mut || {
                    result = check();
                    result.is_some()
                },
                ns,
            );
            if !came {
                // Once by hand, should the interrupt not have come.
                v.interrupt();
                result = check();
            }
        }
        result.unwrap_or(Ok(false))
    }

    /// Waits for the firmware's answer to `command` on `port`.
    fn answer(
        &self,
        v: &Video,
        s: &Sleepable,
        command: u32,
        port: Port,
        what: &'static str,
    ) -> Result<(), Trouble> {
        let want = (command, port as u32);
        let came = self.wait(v, s, ANSWER_NS, &mut |seen| {
            let at = seen.answered.iter().position(|a| *a == want);
            at.and_then(|at| seen.answered.remove(at)).is_some()
        })?;
        if came {
            Ok(())
        } else {
            Err(Trouble::Silent(what))
        }
    }

    /// Waits up to `ns` for something to take: a change of settings, a stream buffer back
    /// or a picture. False if nothing came.
    pub(crate) fn wait_any(&self, v: &Video, s: &Sleepable, ns: u64) -> Result<bool, Trouble> {
        self.wait(v, s, ns, &mut |seen| {
            seen.change || !seen.stream_back.is_empty() || !seen.pictures.is_empty()
        })
    }

    /// The stream's settings, if they came or changed since they were last taken.
    pub(crate) fn take_change(&self) -> Option<Settings> {
        let mut seen = self.seen.lock();
        core::mem::take(&mut seen.change).then_some(seen.settings)
    }

    /// The settings as the firmware last gave them, or the guess before it has.
    pub(crate) fn settings(&self) -> Settings {
        self.seen.lock().settings
    }

    /// A stream buffer the firmware has read: its index.
    pub(crate) fn take_stream_back(&self) -> Option<u32> {
        self.seen.lock().stream_back.pop_front()
    }

    /// A picture the firmware is done with.
    pub(crate) fn take_picture(&self) -> Option<Done> {
        self.seen.lock().pictures.pop_front()
    }

    /// Frees the session's own buffers that the firmware has let go.
    fn reap(&self) {
        let mut gone = Vec::new();
        {
            let mut seen = self.seen.lock();
            let mut own = self.own.lock();
            // By kind and number as well as address: one that went another way (a
            // reference, when its port stopped) may have left its address to a new one.
            while let Some((kind, index, address)) = seen.released.pop_front() {
                let the_one = |o: &Own| {
                    o.kind == kind && o.buffer.index == index && o.buffer.address == address
                };
                if let Some(at) = own.iter().position(the_one) {
                    gone.push(own.swap_remove(at));
                }
            }
        }
        drop(gone);
    }

    /// Makes a buffer of the session's own and gives it to the firmware.
    fn give(
        &self,
        v: &Video,
        m: &Shared,
        kind: Kind,
        index: u32,
        bytes: u64,
    ) -> Result<(), Trouble> {
        self.give_on(v, m, kind, index, bytes, kind.port())
    }

    /// The same, on a port that is not the kind's own.
    fn give_on(
        &self,
        v: &Video,
        m: &Shared,
        kind: Kind,
        index: u32,
        bytes: u64,
        port: Port,
    ) -> Result<(), Trouble> {
        let size = u32::try_from(bytes).map_err(|_| Trouble::NoMemory)?;
        let memory = own_memory(m, bytes)?;
        let buffer = Buffer::empty(kind, index, memory.addr(), size);
        self.own.lock().push(Own {
            kind,
            buffer,
            asked_back: false,
            _memory: memory,
        });
        v.send(m, |n| n.buffer_on(self.id, &buffer, false, port))
    }

    /// Asks the firmware for the session's own buffers of these kinds back.
    fn ask_back(&self, v: &Video, m: &Shared, kinds: &[Kind]) -> Result<(), Trouble> {
        let mut asked = Vec::new();
        for o in self.own.lock().iter_mut() {
            if kinds.contains(&o.kind) && !o.asked_back {
                o.asked_back = true;
                asked.push(o.buffer);
            }
        }
        for b in &asked {
            v.send(m, |n| n.buffer(self.id, b, true))?;
        }
        Ok(())
    }

    /// The buffers that follow the stream's size, in the order the firmware wants them.
    fn working(&self, v: &Video, m: &Shared, set: &Settings) -> Result<(), Trouble> {
        let round = {
            let mut steps = self.steps.lock();
            steps.rounds += 1;
            steps.rounds
        };
        let (codec, w, h) = (self.codec, set.width, set.height);
        self.give(v, m, Kind::Bin, round, sizes::bin(codec, w, h))?;
        if let Some(bytes) = sizes::comv(codec, w, h, set.pictures) {
            // The firmware of the Radxa Dragon Q8B answers this with "unsupported".
            v.send(m, |n| {
                n.word(self.id, session::COMV_COUNT, Port::Stream, set.pictures)
            })?;
            self.give(v, m, Kind::Comv, round, bytes)?;
        }
        if let Some(bytes) = sizes::non_comv(codec, w, h) {
            self.give(v, m, Kind::NonComv, round, bytes)?;
        }
        self.give(v, m, Kind::Line, round, sizes::line(codec, w, h))
    }

    /// Starts the stream's port for a stream thought to be of `width` by `height`: after
    /// this stream buffers are taken, and the firmware answers the first of them with the
    /// stream's real settings.
    pub(crate) fn start_stream(
        &self,
        v: &Video,
        s: &Sleepable,
        width: u32,
        height: u32,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        let id = self.id;
        let first = !core::mem::replace(&mut self.steps.lock().stream_started, true);
        if first {
            let guess = {
                let mut seen = self.seen.lock();
                seen.settings.width = width;
                seen.settings.height = height;
                seen.settings
            };
            let list = session::settings(self.codec);
            v.send(&m, |n| n.word(id, session::DEFAULT_HEADER, Port::Stream, 0))?;
            for &property in list {
                v.send_if(&m, |n| guess.message(n, id, property, Port::Stream))?;
            }
            let stages = sizes::stages(width, height);
            v.send(&m, |n| {
                n.word(id, session::HOST_MAX_COUNT, Port::Stream, 64)
            })?;
            v.send(&m, |n| n.word(id, session::STAGE, Port::None, stages))?;
            v.send(&m, |n| {
                n.word(id, session::PIPE, Port::None, sizes::PIPE_COUNT)
            })?;
            v.send(&m, |n| {
                n.word(id, session::FROM_RANDOM_ACCESS, Port::Stream, 1)
            })?;
            self.give(v, &m, Kind::Persist, 0, sizes::persist(self.codec))?;
            self.working(v, &m, &guess)?;
            let mut subscribed = alloc::vec![session::DECODE_ORDER];
            subscribed.extend_from_slice(list);
            v.send(&m, |n| {
                n.subscribe(id, Port::Stream, session::ON_CHANGE, &subscribed)
            })?;
            let with_buffers = [session::NO_OUTPUT];
            v.send(&m, |n| {
                n.subscribe(id, Port::Stream, session::WITH_BUFFERS, &with_buffers)
            })?;
            self.answer(v, s, session::SUBSCRIBE, Port::Stream, "a subscription")?;
            self.answer(v, s, session::SUBSCRIBE, Port::Stream, "a subscription")?;
        } else {
            // A later start, as after a seek: the stream's settings as they are now known,
            // and working buffers anew (02 §5.4 steps 1 and 4).
            let set = self.seen.lock().settings;
            for &property in session::settings(self.codec) {
                v.send_if(&m, |n| set.message(n, id, property, Port::Stream))?;
            }
            self.reap();
            self.ask_back(v, &m, &[Kind::Bin, Kind::Comv, Kind::NonComv, Kind::Line])?;
            self.working(v, &m, &set)?;
        }
        v.send(&m, |n| {
            n.command(id, session::START, session::ANSWER, Port::Stream)
        })?;
        self.answer(
            v,
            s,
            session::START,
            Port::Stream,
            "the start of the stream's port",
        )?;
        self.steps.lock().stream_running = true;
        Ok(())
    }

    /// Gives the firmware a stream buffer of `bytes` at `address`, its first `used` bytes
    /// filled. It comes back by [`Session::take_stream_back`] with its `index`.
    pub(crate) fn queue_stream(
        &self,
        v: &Video,
        index: u32,
        address: u64,
        bytes: u32,
        used: u32,
        stamp: u64,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        self.reap();
        let mut b = Buffer::empty(Kind::Stream, index, address, bytes);
        b.data_bytes = used;
        b.stamp = stamp;
        v.send(&m, |n| n.buffer(self.id, &b, false))
    }

    /// Starts the pictures' port in the stream's settings as the firmware last gave them,
    /// for pictures of `format`. The settings are returned: the pictures' buffers must be
    /// of their size, and at least as many as they say are to be given.
    pub(crate) fn start_pictures(
        &self,
        v: &Video,
        s: &Sleepable,
        format: Picture,
    ) -> Result<Settings, Trouble> {
        let m = v.running()?;
        let id = self.id;
        let (set, paused) = {
            let mut seen = self.seen.lock();
            seen.change = false;
            (seen.settings, core::mem::take(&mut seen.paused))
        };
        if set.width == 0 || set.height == 0 || set.width > 8192 || set.height > 8192 {
            return Err(Trouble::Busy("a stream of no size the codec takes"));
        }
        if set.pictures == 0 || set.pictures > 32 {
            return Err(Trouble::Busy("a stream of more reference pictures than 32"));
        }
        let (stride, lines) = format
            .stride_lines(set.width, set.height)
            .ok_or(Trouble::Busy("a picture format with no lines"))?;
        v.send(&m, |n| {
            n.word(id, session::SEPARATE_OUTPUT, Port::Pictures, 1)
        })?;
        v.send(&m, |n| {
            n.choice(id, session::COLOR_FORMAT, Port::Pictures, format.number())
        })?;
        let planes = [stride << 16 | lines, stride << 16 | (lines / 2)];
        v.send(&m, |n| {
            n.pair(id, session::STRIDE_LINES, Port::Pictures, planes)
        })?;
        // The working buffers of the old size go, and those of the new come.
        self.ask_back(v, &m, &[Kind::Bin, Kind::Comv, Kind::NonComv, Kind::Line])?;
        self.working(v, &m, &set)?;
        let stages = sizes::stages(set.width, set.height);
        v.send(&m, |n| n.word(id, session::STAGE, Port::None, stages))?;
        v.send(&m, |n| {
            n.word(id, session::PIPE, Port::None, sizes::PIPE_COUNT)
        })?;
        if paused {
            v.send(&m, |n| n.resume(id, Port::Stream, session::SETTINGS_CHANGE))?;
        }
        let list = session::settings(self.codec);
        let first = !core::mem::replace(&mut self.steps.lock().pictures_subscribed, true);
        if first {
            let mut subscribed = alloc::vec![session::DECODE_ORDER];
            subscribed.extend_from_slice(list);
            v.send(&m, |n| {
                n.subscribe(id, Port::Pictures, session::ON_CHANGE, &subscribed)
            })?;
        }
        for &property in list {
            v.send_if(&m, |n| set.message(n, id, property, Port::Pictures))?;
        }
        if first {
            let with_buffers = [session::PICTURE_TYPE, session::CABAC];
            let with_buffers = if self.codec == Codec::H264 {
                &with_buffers[..]
            } else {
                &with_buffers[..1]
            };
            v.send(&m, |n| {
                n.subscribe(id, Port::Pictures, session::WITH_BUFFERS, with_buffers)
            })?;
        }
        v.send(&m, |n| {
            n.command(id, session::START, session::ANSWER, Port::Pictures)
        })?;
        self.answer(
            v,
            s,
            session::START,
            Port::Pictures,
            "the start of the pictures' port",
        )?;
        let reference = format.reference().bytes(set.width, set.height);
        for i in 0..set.pictures {
            self.give(v, &m, Kind::Reference, i, reference)?;
        }
        self.seen.lock().pictures_run = true;
        let mut steps = self.steps.lock();
        steps.pictures_started = true;
        steps.format = Some(format);
        Ok(set)
    }

    /// Gives the firmware a buffer of `bytes` at `address` to put a picture in.
    pub(crate) fn queue_picture(
        &self,
        v: &Video,
        index: u32,
        address: u64,
        bytes: u32,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        self.reap();
        let b = Buffer::empty(Kind::Picture, index, address, bytes);
        v.send(&m, |n| n.buffer(self.id, &b, false))
    }

    /// Tells the firmware that the stream has ended for now: the pictures it still holds
    /// come, the last of them marked.
    pub(crate) fn drain(&self, v: &Video, s: &Sleepable) -> Result<(), Trouble> {
        let m = v.running()?;
        v.send(&m, |n| {
            n.command(self.id, session::DRAIN, session::ANSWER_KEEP, Port::Stream)
        })?;
        self.answer(v, s, session::DRAIN, Port::Stream, "the drain")
    }

    /// The same, without waiting for the answer: the firmware gives it only when it has a
    /// buffer for the last picture, which the user may not have given yet. The user takes
    /// the answer by [`Session::take_drained`].
    pub(crate) fn begin_drain(&self, v: &Video) -> Result<(), Trouble> {
        let m = v.running()?;
        v.send(&m, |n| {
            n.command(self.id, session::DRAIN, session::ANSWER_KEEP, Port::Stream)
        })
    }

    /// Whether the firmware has answered a drain since this was last asked.
    pub(crate) fn take_drained(&self) -> bool {
        let want = (session::DRAIN, Port::Stream as u32);
        let mut seen = self.seen.lock();
        let before = seen.answered.len();
        seen.answered.retain(|a| *a != want);
        seen.answered.len() != before
    }

    /// Goes on after a drain.
    pub(crate) fn resume(&self, v: &Video) -> Result<(), Trouble> {
        let m = v.running()?;
        for port in [Port::Stream, Port::Pictures] {
            v.send(&m, |n| n.resume(self.id, port, session::DRAIN))?;
        }
        Ok(())
    }

    /// Stops a port: the firmware gives back every buffer of it, and the session's user
    /// may take its own back when this returns.
    pub(crate) fn stop(&self, v: &Video, s: &Sleepable, port: Port) -> Result<(), Trouble> {
        let m = v.running()?;
        {
            let mut steps = self.steps.lock();
            match port {
                Port::Pictures if !core::mem::take(&mut steps.pictures_started) => return Ok(()),
                Port::Stream if !core::mem::take(&mut steps.stream_running) => return Ok(()),
                _ => {}
            }
        }
        if port == Port::Pictures && !self.encoder {
            // A program may stop its queue the moment it hears of a change. The firmware
            // is then still at the pictures of the old settings, and a port stopped under
            // it gives no pictures when it starts again: it is given the time to say so.
            let _ = self.wait(v, s, CHANGE_NS, &mut |seen| !seen.owed);
            let mut seen = self.seen.lock();
            seen.owed = false;
            seen.pictures_run = false;
        }
        v.send(&m, |n| {
            n.command(self.id, session::STOP, session::ANSWER_KEEP, port)
        })?;
        self.answer(v, s, session::STOP, port, "the stop of a port")?;
        let mut seen = self.seen.lock();
        if self.encoder {
            // An encoder's pictures come back as a decoder's stream buffers do.
            if port == Port::Pictures {
                seen.stream_back.clear();
            } else {
                seen.pictures.clear();
            }
        } else if port == Port::Pictures {
            seen.pictures.clear();
            // The reference pictures are of the size that was; the next start makes new ones.
            // The firmware gave them back before it answered.
            seen.released.retain(|r| r.0 != Kind::Reference);
            drop(seen);
            let mut old = Vec::new();
            let mut own = self.own.lock();
            while let Some(at) = own.iter().position(|o| o.kind == Kind::Reference) {
                old.push(own.swap_remove(at));
            }
            drop(own);
            drop(old);
        } else {
            seen.stream_back.clear();
        }
        Ok(())
    }

    /// Stops what runs and closes the session. Its own memory goes only if the firmware
    /// answered: one that did not may still write to it.
    pub(crate) fn close(self: &Arc<Self>, v: &Video, s: &Sleepable) -> Result<(), Trouble> {
        let closed = self.close_in_order(v, s);
        v.forget(self);
        let own = core::mem::take(&mut *self.own.lock());
        if closed.is_err() {
            core::mem::forget(own);
        }
        closed
    }

    fn close_in_order(&self, v: &Video, s: &Sleepable) -> Result<(), Trouble> {
        let m = v.running()?;
        // An error of the session does not keep it from being closed.
        self.seen.lock().error = None;
        let stream = self.stop(v, s, Port::Stream);
        let pictures = self.stop(v, s, Port::Pictures);
        if matches!(stream, Err(Trouble::Firmware(_))) {
            return stream;
        }
        if matches!(pictures, Err(Trouble::Firmware(_))) {
            return pictures;
        }
        self.seen.lock().error = None;
        let _ = bus::manager().wait_timeout(s, &v.answered, &mut || false, BEFORE_CLOSE_NS);
        v.send(&m, |n| {
            n.command(self.id, session::CLOSE, session::ANSWER_KEEP, Port::None)
        })?;
        self.answer(v, s, session::CLOSE, Port::None, "the close")
    }

    /// How much of what the firmware sent was dropped because the user did not take it.
    pub(crate) fn dropped(&self) -> u32 {
        self.seen.lock().dropped
    }
}

mod encode;
