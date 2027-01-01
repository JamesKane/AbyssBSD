// SPDX-License-Identifier: BSD-2-Clause
//! One decoder session, driven from here: a stream of one H.264 picture goes in, the picture
//! comes out and is summed (Iris specification 02 §5). A stage to try the codec by, like the
//! others of `dev.msm.N.video`; no program reaches it.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use qcom_iris::boot;
use qcom_iris::hfi;
use qcom_iris::session::{self, Buffer, Kind, Numbers, One, Port, Settings};
use qcom_iris::sizes::{self, Codec, Picture};
use sched::Sleepable;
use vm::dma::DmaCoherent;

use super::{Shared, State, Video};

/// A packet the firmware sent to a session, kept for the thread that runs the session.
#[derive(Clone, Copy)]
pub(super) struct Event {
    kind: u32,
    flags: u32,
    port: u32,
    id: u32,
    payload: [u32; 16],
    len: usize,
}

/// How many packets are kept for a session that does not take them.
pub(super) const EVENTS: usize = 256;

/// The session's name for the firmware: any number but zero.
const SESSION: u32 = 0x0AB5_5001;
/// How long the firmware may take over each step, in nanoseconds.
const STEP_NS: u64 = 3_000_000_000;
/// The pause between the answer to the last stop and the close.
const BEFORE_CLOSE_NS: u64 = 100_000_000;
/// In a packet's flags from the firmware: the session failed.
const SESSION_FAILED: u32 = 0xC;

/// Where a session has got to, from what the firmware sent.
struct Progress {
    settings: Settings,
    changed: bool,
    /// Commands the firmware answered: the command and its port.
    answered: Vec<(u32, u32)>,
    input_back: bool,
    picture: Option<Buffer>,
    /// The buffer that ends the drain came.
    last: bool,
    released: u32,
    /// What came beside buffers and answers: the kind, the packet's number, its first word.
    notes: Vec<(u32, u32, u32)>,
    error: Option<String>,
}

/// The buffers the firmware works in.
#[derive(Default)]
struct Working {
    all: Vec<DmaCoherent<u8>>,
}

impl Video {
    /// The codec's interrupt hands a session's packets on: errors first, then what comes
    /// with a buffer, then properties, then commands, so that what comes with a command is
    /// known when the command is acted on (02 §5.1).
    pub(super) fn keep(&self, message: &hfi::Message<'_>) {
        let rank = |kind: u32| match kind >> 24 {
            4 | 5 | 8 => 0,
            6 => 1,
            3 => 2,
            _ => 3,
        };
        let mut events = self.events.lock();
        for pass in 0..4 {
            for p in message.packets().filter(|p| rank(p.kind) == pass) {
                if events.len() >= EVENTS {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let mut payload = [0u32; 16];
                let len = p.payload.len().min(16);
                payload[..len].copy_from_slice(&p.payload[..len]);
                events.push_back(Event {
                    kind: p.kind,
                    flags: p.flags,
                    port: p.port,
                    id: p.id,
                    payload,
                    len,
                });
            }
        }
    }

    /// Sends a message, unless the firmware has failed: then the message before is the one
    /// to look at.
    fn post(&self, m: &Shared, one: &One) -> Result<(), String> {
        if let Some(why) = self.answers.lock().failed.clone() {
            let w = one.words();
            return Err(format!("before message {} (kind {:#x}): {why}", w[2], w[9]));
        }
        hfi::send(m, one.words()).map_err(|e| format!("a message not sent: {e:?}"))?;
        boot::ring(self);
        Ok(())
    }

    /// Takes what the firmware sent until `done`, or until it sends nothing for too long.
    fn pump(
        &self,
        s: &Sleepable,
        p: &mut Progress,
        what: &str,
        done: &dyn Fn(&Progress) -> bool,
    ) -> Result<(), String> {
        loop {
            let mut taken = Vec::with_capacity(EVENTS);
            taken.extend(self.events.lock().drain(..));
            for e in taken {
                let payload = &e.payload[..e.len];
                match e.kind >> 24 {
                    4 | 5 | 8 => p.error = Some(format!("error packet {:#x}", e.kind)),
                    6 => p.notes.push((e.kind, e.id, e.payload[0])),
                    3 => {
                        p.settings.take(e.kind, payload);
                    }
                    _ if e.flags & SESSION_FAILED != 0 => {
                        p.error = Some(format!("{:#x} answered with flags {:#x}", e.kind, e.flags));
                    }
                    _ if e.kind == session::SETTINGS_CHANGE => p.changed = true,
                    _ if e.kind == session::BUFFER => match Buffer::parse(payload) {
                        Some(b) if b.kind == Kind::Picture => {
                            p.last |= b.flags & session::LAST_OF_DRAIN != 0;
                            if b.data_bytes != 0 {
                                p.picture = Some(b);
                            }
                        }
                        Some(b) if b.kind == Kind::Stream => p.input_back = true,
                        Some(_) => p.released += 1,
                        None => p.notes.push((e.kind, e.id, e.payload[0])),
                    },
                    _ => p.answered.push((e.kind, e.port)),
                }
            }
            if let Some(failed) = self.answers.lock().failed.clone() {
                return Err(format!(
                    "{what}: {failed}; answered {:x?}, notes {:x?}, settings change {}, input \
                     back {}, released {}; it wrote: {}",
                    p.answered,
                    p.notes,
                    p.changed,
                    p.input_back,
                    p.released,
                    self.said_all()
                ));
            }
            if let Some(e) = p.error.take() {
                return Err(format!("{what}: {e}"));
            }
            if done(p) {
                return Ok(());
            }
            let came = bus::manager().wait_timeout(
                s,
                &self.answered,
                &mut || !self.events.lock().is_empty() || self.answers.lock().failed.is_some(),
                STEP_NS,
            );
            if !came {
                // Once by hand, as for the first messages.
                self.interrupt();
                if self.events.lock().is_empty() {
                    return Err(format!(
                        "{what}: nothing in 3 s; answered {:x?}, notes {:x?}, settings change \
                         {}, input back {}, released {}",
                        p.answered, p.notes, p.changed, p.input_back, p.released
                    ));
                }
            }
        }
    }

    /// What the firmware wrote to its debug queue, the last of it if it is long.
    fn said_all(&self) -> String {
        let Some(m) = self.shared.lock().clone() else {
            return String::new();
        };
        let mut all = String::new();
        for _ in 0..64 {
            let one = self.said(&m);
            if one == "nothing" {
                break;
            }
            all.push_str(&one);
            all.push_str(" | ");
        }
        let from = all.len().saturating_sub(1500);
        all.get(from..).unwrap_or(&all).into()
    }

    /// Makes a buffer of `bytes` the codec reaches and gives it to the firmware.
    fn give(
        &self,
        m: &Shared,
        n: &mut Numbers,
        keep: &mut Working,
        kind: Kind,
        index: u32,
        bytes: u64,
    ) -> Result<Buffer, String> {
        let len = usize::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        let memory = m
            .tag
            .coherent::<u8>(len)
            .map_err(|_| format!("no memory for a buffer of {bytes} bytes"))?;
        let size = u32::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        let b = Buffer::empty(kind, index, memory.bus_addr(), size);
        keep.all.push(memory);
        self.post(m, &n.buffer(SESSION, &b, false))?;
        Ok(b)
    }

    /// The buffers that follow the stream's size: made and given, in the order the firmware
    /// wants them. Returns them, to be asked back.
    fn working(
        &self,
        m: &Shared,
        n: &mut Numbers,
        keep: &mut Working,
        codec: Codec,
        round: u32,
        set: &Settings,
    ) -> Result<Vec<Buffer>, String> {
        let (w, h) = (set.width, set.height);
        let mut given = Vec::new();
        given.push(self.give(m, n, keep, Kind::Bin, round, sizes::bin(codec, w, h))?);
        if let Some(bytes) = sizes::comv(codec, w, h, set.pictures) {
            let count = n.word(SESSION, session::COMV_COUNT, Port::Stream, set.pictures);
            self.post(m, &count)?;
            given.push(self.give(m, n, keep, Kind::Comv, round, bytes)?);
        }
        if let Some(bytes) = sizes::non_comv(codec, w, h) {
            given.push(self.give(m, n, keep, Kind::NonComv, round, bytes)?);
        }
        given.push(self.give(m, n, keep, Kind::Line, round, sizes::line(codec, w, h))?);
        Ok(given)
    }

    /// Decodes `stream`, one H.264 picture with its parameter sets, and says what came of
    /// it: the picture's size and a sum of its visible samples (FNV-1a, 64 bits, the first
    /// plane's rows and then the second's).
    pub(crate) fn decode(&self, s: &Sleepable, stream: Result<Vec<u8>, String>) -> String {
        let now = *self.state.lock();
        let text = match self.decode_one(s, now, stream) {
            Ok(text) => format!("decoded: {text}"),
            Err(why) => format!("not decoded: {why}"),
        };
        self.settle(now, text)
    }

    fn decode_one(
        &self,
        s: &Sleepable,
        now: State,
        stream: Result<Vec<u8>, String>,
    ) -> Result<String, String> {
        let stream = stream?;
        if now != State::Running || self.answers.lock().version.is_none() {
            return Err("the firmware does not run: video=4 first".into());
        }
        let m = self.shared.lock().clone().ok_or("no shared memory")?;
        self.events.lock().clear();
        let codec = Codec::H264;
        let mut n = Numbers {
            message: self.messages.load(Ordering::Acquire),
            packet: self.packets.load(Ordering::Acquire),
        };
        let mut keep = Working::default();
        let result = self.session(s, &m, &mut n, &mut keep, codec, &stream);
        self.messages.store(n.message, Ordering::Release);
        self.packets.store(n.packet, Ordering::Release);
        if result.is_err() {
            // The firmware may still hold them.
            core::mem::forget(keep);
        }
        result
    }

    #[expect(clippy::too_many_lines, reason = "the session's steps, in their order")]
    fn session(
        &self,
        s: &Sleepable,
        m: &Shared,
        n: &mut Numbers,
        keep: &mut Working,
        codec: Codec,
        stream: &[u8],
    ) -> Result<String, String> {
        let mut p = Progress {
            settings: Settings::guess(codec),
            changed: false,
            answered: Vec::new(),
            input_back: false,
            picture: None,
            last: false,
            released: 0,
            notes: Vec::new(),
            error: None,
        };
        let list = session::settings(codec);
        let mut subscribed = alloc::vec![session::DECODE_ORDER];
        subscribed.extend_from_slice(list);

        // Open, and what the session decodes.
        self.post(m, &n.open(SESSION))?;
        self.post(
            m,
            &n.choice(SESSION, session::CODEC, Port::None, codec.number()),
        )?;
        self.post(
            m,
            &n.word(SESSION, session::DEFAULT_HEADER, Port::Stream, 0),
        )?;

        // The stream's port: guesses, the buffers the firmware works in, what to report.
        let guess = p.settings;
        for &property in list {
            if let Some(one) = guess.message(n, SESSION, property, Port::Stream) {
                self.post(m, &one)?;
            }
        }
        let (w, h) = (guess.width, guess.height);
        self.post(
            m,
            &n.word(SESSION, session::HOST_MAX_COUNT, Port::Stream, 64),
        )?;
        self.post(
            m,
            &n.word(SESSION, session::STAGE, Port::None, sizes::stages(w, h)),
        )?;
        self.post(
            m,
            &n.word(SESSION, session::PIPE, Port::None, sizes::PIPE_COUNT),
        )?;
        self.post(
            m,
            &n.word(SESSION, session::FROM_RANDOM_ACCESS, Port::Stream, 1),
        )?;
        self.give(m, n, keep, Kind::Persist, 0, sizes::persist(codec))?;
        let first = self.working(m, n, keep, codec, 0, &guess)?;
        self.post(
            m,
            &n.subscribe(SESSION, Port::Stream, session::ON_CHANGE, &subscribed),
        )?;
        let with = [session::NO_OUTPUT];
        self.post(
            m,
            &n.subscribe(SESSION, Port::Stream, session::WITH_BUFFERS, &with),
        )?;
        self.post(
            m,
            &n.command(SESSION, session::START, session::ANSWER, Port::Stream),
        )?;

        // The stream, in one buffer.
        let bytes = sizes::stream(codec, w, h);
        let len = usize::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        if stream.len() > len {
            return Err("the stream is larger than a stream buffer".into());
        }
        let memory = m
            .tag
            .coherent::<u8>(len)
            .map_err(|_| String::from("no memory for the stream"))?;
        for (at, &b) in stream.iter().enumerate() {
            memory.write(at, b);
        }
        let mut input = Buffer::empty(
            Kind::Stream,
            0,
            memory.bus_addr(),
            u32::try_from(bytes).unwrap_or(u32::MAX),
        );
        input.data_bytes = u32::try_from(stream.len()).unwrap_or(u32::MAX);
        input.stamp = 1;
        keep.all.push(memory);
        self.post(m, &n.buffer(SESSION, &input, false))?;
        self.pump(s, &mut p, "waiting for the stream's settings", &|p| {
            p.changed
        })?;

        let set = p.settings;
        if set.depth != 8 || !set.progressive {
            return Err(format!(
                "a stream this stage does not take: {} bits, progressive {}",
                set.depth, set.progressive
            ));
        }
        if set.width == 0 || set.height == 0 || set.width > 4096 || set.height > 4096 {
            return Err(format!("a picture of {}x{}", set.width, set.height));
        }
        if set.pictures == 0 || set.pictures > 32 {
            return Err(format!("{} reference pictures", set.pictures));
        }

        // The pictures' port, in the stream's real size.
        let format = Picture::Nv12;
        let (stride, lines) = format
            .stride_lines(set.width, set.height)
            .ok_or("no stride for the format")?;
        self.post(
            m,
            &n.word(SESSION, session::SEPARATE_OUTPUT, Port::Pictures, 1),
        )?;
        let color = n.choice(
            SESSION,
            session::COLOR_FORMAT,
            Port::Pictures,
            format.number(),
        );
        self.post(m, &color)?;
        let planes = [stride << 16 | lines, stride << 16 | (lines / 2)];
        self.post(
            m,
            &n.pair(SESSION, session::STRIDE_LINES, Port::Pictures, planes),
        )?;
        for b in &first {
            self.post(m, &n.buffer(SESSION, b, true))?;
        }
        self.working(m, n, keep, codec, 1, &set)?;
        let stages = sizes::stages(set.width, set.height);
        self.post(m, &n.word(SESSION, session::STAGE, Port::None, stages))?;
        self.post(
            m,
            &n.word(SESSION, session::PIPE, Port::None, sizes::PIPE_COUNT),
        )?;
        self.post(
            m,
            &n.resume(SESSION, Port::Stream, session::SETTINGS_CHANGE),
        )?;
        self.post(
            m,
            &n.subscribe(SESSION, Port::Pictures, session::ON_CHANGE, &subscribed),
        )?;
        for &property in list {
            if let Some(one) = set.message(n, SESSION, property, Port::Pictures) {
                self.post(m, &one)?;
            }
        }
        let with = [session::PICTURE_TYPE, session::CABAC];
        self.post(
            m,
            &n.subscribe(SESSION, Port::Pictures, session::WITH_BUFFERS, &with),
        )?;
        self.post(
            m,
            &n.command(SESSION, session::START, session::ANSWER, Port::Pictures),
        )?;
        let reference = format.reference().bytes(set.width, set.height);
        for i in 0..set.pictures {
            self.give(m, n, keep, Kind::Reference, i, reference)?;
        }
        let first_output = keep.all.len();
        let mut outputs = Vec::new();
        for i in 0..set.pictures {
            let bytes = format.bytes(set.width, set.height);
            outputs.push(self.give(m, n, keep, Kind::Picture, i, bytes)?);
        }
        // One picture is all the stream has: nothing more comes, and the firmware is to
        // let go of what it holds.
        self.post(
            m,
            &n.command(SESSION, session::DRAIN, session::ANSWER_KEEP, Port::Stream),
        )?;
        // The drain's end is waited for too: a port stopped while the firmware still drains
        // has left a close unanswered.
        let drained = (session::DRAIN, Port::Stream as u32);
        self.pump(s, &mut p, "waiting for the picture", &|p| {
            p.picture.is_some() && p.last && p.answered.contains(&drained)
        })?;

        let picture = p.picture.ok_or("no picture")?;
        let at = outputs
            .iter()
            .position(|o| o.address == picture.address)
            .ok_or_else(|| format!("a picture at {:#x}, which was not given", picture.address))?;
        let memory = &keep.all[first_output + at];
        let [left, top, right, bottom] = set.crop;
        let (width, height) = (
            set.width.saturating_sub(left + right) as usize,
            set.height.saturating_sub(top + bottom) as usize,
        );
        let (stride, lines) = (stride as usize, lines as usize);
        let start = picture.data_at as usize;
        let mut sum = 0xCBF2_9CE4_8422_2325_u64;
        let mut row = |from: usize| {
            for x in 0..width {
                let at = from + x;
                let b = if at < memory.len() {
                    memory.read(at)
                } else {
                    0
                };
                sum = (sum ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
            }
        };
        for y in 0..height {
            row(start + (top as usize + y) * stride + left as usize);
        }
        for y in 0..height / 2 {
            row(start + stride * lines + (top as usize / 2 + y) * stride + left as usize);
        }
        let text = format!(
            "{width}x{height} in {}x{} ({} reference pictures, profile {}, level {}), {} bytes \
             at {:#x}, flags {:#x}, stamp {}, sum {sum:#018x}",
            set.width,
            set.height,
            set.pictures,
            set.profile,
            set.level,
            picture.data_bytes,
            picture.address,
            picture.flags,
            picture.stamp,
        );

        // Both ports are stopped and the session closed before its memory goes.
        for port in [Port::Stream, Port::Pictures] {
            self.post(
                m,
                &n.command(SESSION, session::STOP, session::ANSWER_KEEP, port),
            )?;
            let want = (session::STOP, port as u32);
            self.pump(s, &mut p, "stopping a port", &|p| {
                p.answered.contains(&want)
            })
            .map_err(|e| format!("{text}; then {e}"))?;
        }
        // A close that follows the stops at once leaves the firmware of the Radxa Dragon Q8B
        // deaf, one time in some dozens: it answers neither that nor anything after.
        let _ = bus::manager().wait_timeout(s, &self.answered, &mut || false, BEFORE_CLOSE_NS);
        self.post(
            m,
            &n.command(SESSION, session::CLOSE, session::ANSWER_KEEP, Port::None),
        )?;
        let closed = |p: &Progress| p.answered.iter().any(|a| a.0 == session::CLOSE);
        self.pump(s, &mut p, "closing the session", &closed)
            .map_err(|e| format!("{text}; then {e}"))?;
        Ok(text)
    }
}
