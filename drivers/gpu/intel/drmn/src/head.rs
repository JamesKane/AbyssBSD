// SPDX-License-Identifier: BSD-2-Clause
//! The pipes: the mode each runs, for whom, and what its planes show.
//!
//! Two take turns with them: the console, on firmware's picture, and a
//! client's commits. The planes may only be on while the pipe runs, so what a
//! client wants on them is kept, and shown once the pipe is up.
//!
//! A mode set sleeps, under [`Display::modes`]. A commit may; the last close of
//! the card may not, so the worker sets the console's mode then. A panic can
//! neither sleep nor take a lock: it asks the registers what runs.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Range;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use drm::kms::Fb;
use i915::display::{self, Pipe};
use i915::modeset::{self, Setup};
use i915::plane::{self, Cursor, Picture};
use i915::watermark::{self, Latency, Load, Share, Shares, Tiling, Timing};
use i915::{clock, dp, mailbox, sound};
use kms_check::Mode;
use sched::Sleepable;
use sched::lock::{LockClass, Mutex};
use sync::SpinLock;

use crate::global::{Global, Mapping};
use crate::irq::Irq;
use crate::machine::Io;
use crate::worker::Bell;

/// Taken in a commit, which holds the card's lock.
static MODES: LockClass = LockClass::new("i915 modes", 243);

/// A framebuffer the display reads, or did.
#[derive(Debug)]
struct Held {
    fb: Arc<Fb>,
    map: Arc<Mapping>,
    /// The frame count when another took its place.
    replaced: Option<u32>,
}

/// The framebuffers of a plane: at most one shown, and those it may still
/// read.
#[derive(Debug)]
pub(crate) struct Shown(SpinLock<Vec<Held>>);

impl Shown {
    fn new() -> Self {
        Self(SpinLock::new(Vec::new()))
    }

    /// The mapping of `fb`, if it is among them.
    pub(crate) fn find(&self, fb: &Arc<Fb>) -> Option<Arc<Mapping>> {
        let held = self.0.lock();
        let h = held.iter().find(|h| Arc::ptr_eq(&h.fb, fb))?;
        Some(Arc::clone(&h.map))
    }

    /// Notes that `new` is shown from the next frame on, instead of what was;
    /// `frame` is the count now. Buffers replaced long enough ago go.
    pub(crate) fn replace(&self, new: Option<(Arc<Fb>, Arc<Mapping>)>, frame: u32) {
        /// What was replaced during a frame is read to its end; one more, for
        /// a count read just before it changed.
        const FRAMES: u32 = 2;
        // Room made before the lock is taken; what goes, goes after it.
        let mut keep = Vec::with_capacity(8);
        let mut all;
        {
            let mut held = self.0.lock();
            all = core::mem::take(&mut *held);
            for h in &mut all {
                h.replaced.get_or_insert(frame);
            }
            let again = |h: &Held| new.as_ref().is_some_and(|(fb, _)| Arc::ptr_eq(&h.fb, fb));
            let read = |h: &Held| h.replaced.is_none_or(|at| frame.wrapping_sub(at) < FRAMES);
            keep.extend(all.extract_if(.., |h| read(h) && !again(h)));
            keep.extend(new.map(|(fb, map)| Held {
                fb,
                map,
                replaced: None,
            }));
            *held = keep;
        }
        drop(all);
    }

    /// Lets go of those replaced: the pipe has stopped, and its count of
    /// frames begins anew.
    fn stopped(&self) {
        let mut gone = Vec::with_capacity(8);
        gone.extend(self.0.lock().extract_if(.., |h| h.replaced.is_some()));
        drop(gone);
    }

    /// Lets go of all: the display reads none.
    pub(crate) fn clear(&self) {
        let gone = core::mem::take(&mut *self.0.lock());
        drop(gone);
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.lock().len()
    }
}

/// A mode, and how it is sent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Running {
    pub(crate) mode: Mode,
    /// `None` for firmware's link when it is not one this driver sets up: it
    /// is left as it is, and no other mode is set.
    pub(crate) setup: Option<Setup>,
}

/// Whose turn it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Console,
    Client,
}

/// A pipe's part of the display buffer, in blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) blocks: Range<u32>,
    /// No other pipe runs.
    pub(crate) alone: bool,
}

impl Part {
    pub(crate) const WHOLE: Self = Self {
        blocks: 0..watermark::BLOCKS,
        alone: true,
    };

    fn overlaps(&self, other: &Self) -> bool {
        self.blocks.start < other.blocks.end && other.blocks.start < self.blocks.end
    }

    /// Its shares in `mode`, for a plane that fills the pipe and this cursor:
    /// one for each [`Tiling`], empty where memory is too slow for it, all of
    /// the same blocks. The plane's is that of the deepest pixels, so that it
    /// does not change while the cursor reads its own.
    pub(crate) fn shares(
        &self,
        mode: &Mode,
        latency: &Latency,
        cursor: Option<Load>,
    ) -> Option<Shares> {
        let timing = timing(mode);
        let mut each = Tiling::ALL.into_iter().map(|tiling| {
            let whole = Load {
                width: u32::from(mode.hdisplay),
                height: u32::from(mode.vdisplay),
                bytes_per_pixel: 4,
                tiling,
            };
            let blocks = self.blocks.clone();
            watermark::share(blocks, self.alone, &timing, latency, &[Some(whole)], cursor)
        });
        // The console and the cursor are linear.
        let mut all = each.next()??;
        for s in each {
            let s = s.filter(|s| s.cursor == all.cursor);
            all.memory_clock_may_change &= s.as_ref().is_none_or(|s| s.memory_clock_may_change);
            let share = s.and_then(|s| s.planes.into_iter().next());
            all.planes.push(share.unwrap_or_default());
        }
        Some(all)
    }
}

#[derive(Debug)]
struct Now {
    /// `None` when the pipe is off.
    running: Option<Running>,
    turn: Turn,
    part: Part,
    /// The part, shared out in the mode that runs with no cursor.
    shares: Shares,
    /// What a client last asked for.
    wanted: Option<Running>,
    picture: Option<Picture>,
    /// With its share, by the mode that runs.
    cursor: Option<(Cursor, Share)>,
}

/// The console, kept ready: a panic can neither compute nor wait.
#[derive(Debug)]
pub(crate) struct Console {
    pub(crate) running: Running,
    pub(crate) picture: Picture,
    /// Of the whole buffer.
    pub(crate) shares: Shares,
}

/// Why a mode does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The link is firmware's, and stays so.
    Fixed,
    /// Another pipe sends to the port.
    PortInUse,
    /// Memory is too slow for it.
    Watermarks,
    Hardware(modeset::Error),
}

/// One pipe.
#[derive(Debug)]
pub(crate) struct Head {
    pub(crate) io: Io,
    pub(crate) global: Arc<Global>,
    pub(crate) irq: Arc<Irq>,
    pub(crate) pipe: Pipe,
    latency: Latency,
    /// The console, on the pipe that shows it.
    console: Option<Arc<Console>>,
    pub(crate) shown: [Arc<Shown>; 2],
    now: SpinLock<Now>,
    bell: Arc<Bell>,
    /// Somebody waits for a frame of a pipe that has none.
    starved: AtomicBool,
    /// The frame count when something was last programmed.
    programmed: AtomicU32,
}

impl Head {
    pub(crate) fn frames(&self) -> u32 {
        // A GPU that is gone reads nothing any more.
        plane::frames(&self.io, self.pipe).unwrap_or(0)
    }

    /// The mode it runs, or did.
    fn mode(&self) -> Option<Mode> {
        let now = self.now.lock();
        now.running.or(now.wanted).map(|r| r.mode)
    }

    /// Whether a cursor that loads the buffer so gets enough of it.
    pub(crate) fn takes_cursor(&self, load: Load) -> bool {
        let part = self.now.lock().part.clone();
        self.mode()
            .is_none_or(|m| part.shares(&m, &self.latency, Some(load)).is_some())
    }

    /// Whether memory is fast enough for a picture laid out so.
    pub(crate) fn takes(&self, tiling: Tiling) -> bool {
        let part = self.now.lock().part.clone();
        let mode = self.mode();
        let shares = mode.map(|m| part.shares(&m, &self.latency, None));
        shares.is_none_or(|s| {
            s.is_some_and(|s| {
                let share = s.planes.get(tiling.index());
                share.is_some_and(|s| !s.blocks.is_empty())
            })
        })
    }

    /// Notes that something was programmed.
    pub(crate) fn touched(&self) {
        // Release: whoever sees this count has the writes behind it.
        self.programmed.store(self.frames(), Ordering::Release);
    }

    /// Whether the display has taken what was programmed. One that is off
    /// has: it reads nothing.
    pub(crate) fn taken(&self) -> bool {
        self.frames() != self.programmed.load(Ordering::Acquire)
            || self.now.lock().running.is_none()
    }

    /// Somebody waits for frames, or no more.
    pub(crate) fn wait_for_frames(&self, on: bool) {
        self.irq.vblank(self.pipe, on);
        let none = self.now.lock().running.is_none();
        if on && none {
            self.starved.store(true, Ordering::Release);
            self.bell.ring();
        }
    }

    /// Whether a frame has to be made up, for the pipe is off.
    pub(crate) fn take_starved(&self) -> bool {
        self.starved.swap(false, Ordering::AcqRel)
    }

    /// A client's picture, shown at once if its pipe runs.
    pub(crate) fn set_picture(&self, picture: Option<Picture>) {
        let mut now = self.now.lock();
        now.picture = picture;
        if now.turn == Turn::Client {
            self.program_picture(&now);
        }
    }

    /// A client's cursor, the same.
    pub(crate) fn set_cursor(&self, cursor: Option<Cursor>) {
        let cursor = self.with_share(cursor);
        let mut now = self.now.lock();
        now.cursor = cursor;
        if now.turn == Turn::Client {
            self.program_cursor(&now);
        }
    }

    /// `cursor` and its share, worked out with no spinlock held, for it
    /// allocates.
    fn with_share(&self, cursor: Option<Cursor>) -> Option<(Cursor, Share)> {
        let c = cursor?;
        let load = cursor_load(c.size, c.height);
        let part = self.now.lock().part.clone();
        let shares = part.shares(&self.mode()?, &self.latency, Some(load))?;
        Some((c, shares.cursor))
    }

    fn program_picture(&self, now: &Now) {
        let Some(running) = &now.running else { return };
        let picture = match now.turn {
            Turn::Client => now.picture.as_ref(),
            Turn::Console => self.console.as_ref().map(|c| &c.picture),
        };
        let share = picture.and_then(|p| now.shares.planes.get(p.tiling.index()));
        match (picture, share) {
            (Some(p), Some(share)) if !share.blocks.is_empty() => {
                let p = Picture {
                    limited: running.limited(),
                    ..*p
                };
                plane::show(&self.io, self.pipe, 0, &p, share);
            }
            _ => plane::hide(&self.io, self.pipe, 0),
        }
    }

    fn program_cursor(&self, now: &Now) {
        let Some(running) = &now.running else { return };
        match &now.cursor {
            Some((c, share)) if now.turn == Turn::Client => {
                let c = Cursor {
                    limited: running.limited(),
                    ..*c
                };
                plane::show_cursor(&self.io, self.pipe, &c, share);
            }
            _ => plane::hide_cursor(&self.io, self.pipe, &now.shares.cursor),
        }
    }

    /// Shows what is to be shown, on a pipe that runs.
    fn program(&self) {
        let cursor = self.now.lock().cursor.as_ref().map(|(c, _)| *c);
        let cursor = self.with_share(cursor);
        let mut now = self.now.lock();
        now.cursor = cursor;
        self.program_picture(&now);
        self.program_cursor(&now);
        drop(now);
        self.touched();
    }

    /// Whether a client's commits go to the screen.
    pub(crate) fn is_clients(&self) -> bool {
        self.now.lock().turn == Turn::Client
    }

    fn running(&self) -> Option<Running> {
        self.now.lock().running
    }

    /// Whether it runs what the console's picture fits.
    fn runs_console(&self) -> bool {
        let running = self.running();
        self.console
            .as_ref()
            .is_some_and(|c| running.is_some_and(|r| r.same_picture(&c.running)))
    }

    /// The console's turn: whether there is more to do than that.
    fn return_console(&self) -> bool {
        let runs = self.runs_console();
        let mut now = self.now.lock();
        now.turn = Turn::Console;
        now.picture = None;
        now.cursor = None;
        if runs {
            self.program_picture(&now);
            self.program_cursor(&now);
        }
        let rest = !runs && (now.running.is_some() || self.console.is_some());
        drop(now);
        self.touched();
        rest
    }

    /// Takes `part` for `mode`; whether it is enough.
    fn take_part(&self, part: Part, mode: &Mode) -> bool {
        let Some(shares) = part.shares(mode, &self.latency, None) else {
            return false;
        };
        let old = {
            let mut now = self.now.lock();
            now.part = part;
            core::mem::replace(&mut now.shares, shares)
        };
        drop(old);
        true
    }

    fn pause(&self, s: &Sleepable, us: u32) {
        if us >= 1000 {
            self.io.0.sleep_ms(s, us.div_ceil(1000));
        } else {
            self.io.0.delay_us(us);
        }
    }

    /// Waits for the display to take what was programmed; whether it did.
    pub(crate) fn settle(&self, s: &Sleepable) -> bool {
        const LIMIT_MS: u32 = 100;
        for _ in 0..LIMIT_MS {
            if self.taken() {
                return true;
            }
            self.io.0.sleep_ms(s, 1);
        }
        false
    }

    fn start(&self, s: &Sleepable, wanted: Running) -> Result<(), Refused> {
        let setup = wanted.setup.ok_or(Refused::Fixed)?;
        modeset::enable(&self.io, self.pipe, &setup, &|us| self.pause(s, us))
            .map_err(Refused::Hardware)?;
        plane::checksums(&self.io, self.pipe, true);
        self.start_sound(s, &setup);
        self.now.lock().running = Some(wanted);
        self.irq.errors(self.pipe, true);
        Ok(())
    }

    /// Tells the codec of the monitor, if that takes sound.
    fn start_sound(&self, s: &Sleepable, setup: &Setup) {
        if let Some(data) = &setup.sound {
            let frame = || self.next_frame(s);
            let _ = sound::on(&self.io, self.pipe, setup.carrier(), data, &frame);
        }
    }

    fn next_frame(&self, s: &Sleepable) {
        const LIMIT_MS: u32 = 100;
        let now = self.frames();
        for _ in 0..LIMIT_MS {
            if self.frames() != now {
                return;
            }
            self.io.0.sleep_ms(s, 1);
        }
    }

    /// Turns the pipe off. Firmware's own link could not be brought back: only
    /// its planes go.
    fn stop(&self, s: &Sleepable) {
        let was = {
            let mut now = self.now.lock();
            let Some(was) = now.running else { return };
            let Some(setup) = was.setup else {
                plane::hide(&self.io, self.pipe, 0);
                plane::hide_cursor(&self.io, self.pipe, &now.shares.cursor);
                return;
            };
            now.running = None;
            setup
        };
        self.irq.errors(self.pipe, false);
        let pause = |us| self.pause(s, us);
        if was.sound.is_some() {
            let frame = || self.next_frame(s);
            sound::off(&self.io, self.pipe, was.carrier(), &frame);
        }
        // While it still hears.
        if let Some(sink) = was.sink {
            dp::wake(&self.io, &sink, false, &pause);
        }
        if modeset::disable(&self.io, self.pipe, &pause) {
            for shown in &self.shown {
                shown.stopped();
            }
        } else {
            self.io.0.log(format_args!(
                "pipe {} did not stop in time",
                self.pipe.letter()
            ));
        }
    }
}

/// The pipes together, and what they share: the display buffer, the clock and
/// the ports.
#[derive(Debug)]
pub(crate) struct Display {
    pub(crate) io: Io,
    pub(crate) latency: Latency,
    pub(crate) console: Arc<Console>,
    pub(crate) heads: Vec<Arc<Head>>,
    pub(crate) bell: Arc<Bell>,
    /// Held while a pipe goes off or on.
    modes: Mutex<()>,
    /// The console's mode failed: not tried again before the next client.
    given_up: AtomicBool,
}

impl Display {
    /// The pipes, of which `pipe` shows the console. Only that one, if
    /// firmware's link has to stay as it is.
    pub(crate) fn new(
        io: Io,
        global: &Arc<Global>,
        irq: &Arc<Irq>,
        pipe: Pipe,
        latency: Latency,
        console: Console,
    ) -> Self {
        let console = Arc::new(console);
        let bell = Arc::new(Bell::new());
        let fixed = console.running.setup.is_none();
        let heads = Pipe::ALL
            .into_iter()
            .filter(|p| !fixed || *p == pipe)
            .map(|p| {
                let console = (p == pipe).then_some(&console);
                Arc::new(Head {
                    io: io.clone(),
                    global: Arc::clone(global),
                    irq: Arc::clone(irq),
                    pipe: p,
                    latency,
                    console: console.cloned(),
                    shown: [(); 2].map(|()| Arc::new(Shown::new())),
                    now: SpinLock::new(Now {
                        running: console.map(|c| c.running),
                        turn: Turn::Console,
                        part: Part::WHOLE,
                        shares: console.map(|c| c.shares.clone()).unwrap_or_default(),
                        wanted: None,
                        picture: None,
                        cursor: None,
                    }),
                    bell: Arc::clone(&bell),
                    starved: AtomicBool::new(false),
                    programmed: AtomicU32::new(0),
                })
            })
            .collect();
        Self {
            io,
            latency,
            console,
            heads,
            bell,
            modes: Mutex::new(&MODES, ()),
            given_up: AtomicBool::new(false),
        }
    }

    /// The head that shows the console.
    pub(crate) fn main(&self) -> &Arc<Head> {
        let main = self.heads.iter().find(|h| h.console.is_some());
        main.unwrap_or(&self.heads[0])
    }

    /// Whether `mode` can run on a pipe that is alone.
    pub(crate) fn takes(&self, mode: &Mode) -> bool {
        clock::most(&self.io).is_some_and(|most| mode.clock_khz <= most)
            && Part::WHOLE.shares(mode, &self.latency, None).is_some()
    }

    fn others(&self, head: &Head) -> impl Iterator<Item = &Arc<Head>> {
        let pipe = head.pipe;
        self.heads.iter().filter(move |h| h.pipe != pipe)
    }

    /// Runs `wanted` on `head` for a client, with its planes; `None` for what
    /// it wanted last. Nothing but the planes changes if that runs already.
    ///
    /// # Errors
    ///
    /// [`Refused`]: the pipe is off then.
    pub(crate) fn run_client(
        &self,
        s: &Sleepable,
        head: &Head,
        wanted: Option<Running>,
    ) -> Result<(), Refused> {
        let guard = self.modes.lock(s);
        let (wanted, runs) = {
            let mut now = head.now.lock();
            let wanted = wanted.or(now.wanted).unwrap_or(self.console.running);
            now.wanted = Some(wanted);
            now.turn = Turn::Client;
            (wanted, now.running.is_some_and(|r| r.is(&wanted)))
        };
        let done = if runs {
            Ok(())
        } else {
            self.run(s, head, wanted)
        };
        head.program();
        drop(guard);
        done
    }

    /// Turns `head` off, for a client: the monitor sleeps.
    pub(crate) fn stop_client(&self, s: &Sleepable, head: &Head) {
        let guard = self.modes.lock(s);
        head.now.lock().turn = Turn::Client;
        head.stop(s);
        self.balance(s, None);
        drop(guard);
    }

    /// Sets `wanted` on `head`, whatever runs there. The caller holds
    /// [`Display::modes`], and programs the planes.
    fn run(&self, s: &Sleepable, head: &Head, wanted: Running) -> Result<(), Refused> {
        let setup = wanted.setup.ok_or(Refused::Fixed)?;
        for other in self.others(head) {
            let port = other.running().and_then(|r| Some(r.setup?.to.port));
            if port == Some(setup.to.port) {
                if other.is_clients() {
                    head.stop(s);
                    self.balance(s, None);
                    return Err(Refused::PortInUse);
                }
                // The console makes way.
                other.stop(s);
            }
        }
        head.stop(s);
        let done = self.run_beside(s, head, wanted);
        if done.is_err() {
            self.balance(s, None);
        }
        done
    }

    fn run_beside(&self, s: &Sleepable, head: &Head, wanted: Running) -> Result<(), Refused> {
        self.set_clock(s, head, wanted.display_khz());
        let part = self
            .balance(s, Some((head, &wanted.mode)))
            .ok_or(Refused::Watermarks)?;
        if !head.take_part(part, &wanted.mode) {
            return Err(Refused::Watermarks);
        }
        // Memory's clock stays where it is under planes that cannot do
        // without memory for so long as a change of it takes.
        let may = self
            .heads
            .iter()
            .filter(|h| h.pipe == head.pipe || h.running().is_some())
            .all(|h| h.now.lock().shares.memory_clock_may_change);
        let pause = |us| head.pause(s, us);
        if let Err(e) = mailbox::memory_clock_may_change(&self.io, may, &pause)
            && !may
        {
            self.io
                .0
                .log(format_args!("memory's clock may still change: {e:?}"));
        }
        head.start(s, wanted)
    }

    /// Has the display's clock be as slow as `khz` on `head`, which is off,
    /// and the other pipes' modes allow. It changes with no pipe on: others
    /// stop for a moment, but only if it has to be faster.
    fn set_clock(&self, s: &Sleepable, head: &Head, khz: u32) {
        let others: Vec<_> = self
            .others(head)
            .filter_map(|h| Some((h, h.running()?)))
            .collect();
        let khz = others
            .iter()
            .map(|(_, r)| r.display_khz())
            .fold(khz, u32::max);
        let (Some(now), Some(wanted)) = (display::cdclk(&self.io), clock::enough(&self.io, khz))
        else {
            return;
        };
        if now == wanted || (now > wanted && !others.is_empty()) {
            return;
        }
        for (h, _) in &others {
            h.stop(s);
        }
        if let Err(e) = clock::set(&self.io, wanted, &|us| head.pause(s, us)) {
            self.io.0.log(format_args!(
                "the display clock stays at {now} kHz, not {wanted}: {e:?}"
            ));
        }
        for (h, running) in others {
            match h.start(s, running) {
                Ok(()) => h.program(),
                Err(e) => self.io.0.log(format_args!(
                    "pipe {} does not come back: {e:?}",
                    h.pipe.letter()
                )),
            }
        }
    }

    /// Shares the display buffer out anew among the pipes that run and
    /// `with`, by width; what `with` gets. No block may be two pipes' at any
    /// moment, so each moves when what it moves to has become free
    /// (`skl_commit_modeset_enables`). `None` if somebody's part is not
    /// enough.
    fn balance(&self, s: &Sleepable, with: Option<(&Head, &Mode)>) -> Option<Part> {
        let new = |h: &Head| with.filter(|(w, _)| w.pipe == h.pipe).map(|(_, m)| *m);
        let modes = Pipe::ALL.map(|p| {
            let h = self.heads.iter().find(|h| h.pipe == p)?;
            new(h).or_else(|| h.running().map(|r| r.mode))
        });
        let alone = modes.iter().flatten().count() == 1;
        let parts = watermark::split(modes.map(|m| m.map(|m| u32::from(m.hdisplay))))
            .map(|blocks| Part { blocks, alone });
        let part = |h: &Head| parts[h.pipe as usize].clone();
        let runs = |h: &&Arc<Head>| new(h).is_none() && h.running().is_some();

        let mut left: Vec<_> = self.heads.iter().filter(runs).collect();
        left.retain(|h| h.now.lock().part != part(h));
        while !left.is_empty() {
            let free = |h: &Arc<Head>| {
                let mut others = self.others(h).filter(runs);
                others.all(|o| !o.now.lock().part.overlaps(&part(h)))
            };
            // The parts are in the pipes' order before and after: one can
            // always move.
            let next = left.iter().position(|h| free(h))?;
            let head = left.remove(next);
            if !head.take_part(part(head), &head.mode()?) {
                return None;
            }
            head.program();
            if !head.settle(s) {
                self.io.0.log(format_args!(
                    "pipe {} takes no new share",
                    head.pipe.letter()
                ));
            }
        }
        with.map(|(h, _)| part(h))
    }

    /// The console's turn, when a client has left. Its picture is shown at
    /// once if its mode runs; the worker sees to the rest.
    pub(crate) fn return_console(&self) {
        // Each is asked, whatever the first says.
        let rest = self.heads.iter().filter(|h| h.return_console()).count();
        self.given_up.store(false, Ordering::Release);
        if rest != 0 {
            self.bell.ring();
        }
    }

    /// Sets the console's mode, if it is the console's turn and it does not
    /// run, and turns the other pipes off. Whether the console is on the
    /// screen, or need not be.
    pub(crate) fn restore_console(&self, s: &Sleepable) -> bool {
        let guard = self.modes.lock(s);
        let left: Vec<_> = self
            .heads
            .iter()
            .filter(|h| !h.is_clients() && h.running().is_some() && !h.runs_console())
            .collect();
        for h in &left {
            h.stop(s);
        }
        let main = self.main();
        // While a client has any pipe, the console's stays as that left it.
        let needed = self.heads.iter().all(|h| !h.is_clients())
            && !self.given_up.load(Ordering::Acquire)
            && !main.runs_console();
        let mut done = true;
        if needed {
            match self.run(s, main, self.console.running) {
                Ok(()) => main.program(),
                Err(e) => {
                    done = false;
                    self.given_up.store(true, Ordering::Release);
                    self.io
                        .0
                        .log(format_args!("the console's mode does not run: {e:?}"));
                }
            }
        } else if !left.is_empty() {
            self.balance(s, None);
        }
        drop(guard);
        done
    }

    /// The console, whatever goes on: in a panic, with every other processor
    /// stopped. No lock, no sleep; a mode set spins for some 30 ms.
    pub(crate) fn panic(&self) {
        let spin = |us| self.io.0.delay_us(us);
        let (c, main) = (&self.console, self.main());
        if let Some(setup) = &c.running.setup {
            let on = |h: &Head| modeset::is_on(&self.io, h.pipe);
            for other in self.others(main).filter(|h| on(h)) {
                sound::off(&self.io, other.pipe, setup.carrier(), &|| ());
                modeset::disable(&self.io, other.pipe, &spin);
            }
            if !modeset::runs(&self.io, main.pipe, setup) {
                sound::off(&self.io, main.pipe, setup.carrier(), &|| ());
                modeset::disable(&self.io, main.pipe, &spin);
                if display::cdclk(&self.io).is_some_and(|k| k < c.running.mode.clock_khz)
                    && let Some(khz) = clock::enough(&self.io, c.running.mode.clock_khz)
                {
                    let _ = clock::set(&self.io, khz, &spin);
                }
                let _ = modeset::enable(&self.io, main.pipe, setup, &spin);
            }
        }
        plane::hide_cursor(&self.io, main.pipe, &c.shares.cursor);
        if let Some(share) = c.shares.planes.first() {
            let picture = Picture {
                limited: modeset::limited(&self.io, main.pipe),
                ..c.picture
            };
            plane::show(&self.io, main.pipe, 0, &picture, share);
        }
    }

    /// Shows the console on the pipe that runs its mode, as firmware left it.
    pub(crate) fn take_over(&self) {
        let main = self.main();
        let mut now = main.now.lock();
        // What firmware said of the colours is in the registers.
        if let Some(setup) = now.running.as_mut().and_then(|r| r.setup.as_mut()) {
            setup.limited = modeset::limited(&self.io, main.pipe);
        }
        drop(now);
        main.program();
        self.settled_errors(main);
    }

    /// Lets sound through the link firmware left up. Whether there is any.
    pub(crate) fn start_sound(&self, s: &Sleepable) -> bool {
        let guard = self.modes.lock(s);
        let main = self.main();
        let setup = main.running().and_then(|r| r.setup);
        let setup = setup.filter(|s| s.sound.is_some());
        if let Some(setup) = &setup {
            main.start_sound(s, setup);
        }
        drop(guard);
        setup.is_some()
    }

    fn settled_errors(&self, head: &Head) {
        head.irq.errors(head.pipe, true);
        plane::checksums(&self.io, head.pipe, true);
    }

    /// Runs `f` while no mode is set, and so nobody else uses the side
    /// channels.
    pub(crate) fn between_modes<R>(&self, s: &Sleepable, f: impl FnOnce() -> R) -> R {
        let guard = self.modes.lock(s);
        let r = f();
        drop(guard);
        r
    }

    /// Sets a mode anew whose DisplayPort sink has lost its link: it was
    /// unplugged for a moment, or switched off.
    pub(crate) fn mend_links(&self, s: &Sleepable) {
        let guard = self.modes.lock(s);
        for head in &self.heads {
            let Some(running) = head.running() else {
                continue;
            };
            let Some((port, sink)) = running.setup.and_then(|p| Some((p.to.port, p.sink?))) else {
                continue;
            };
            if dp::holds(&self.io, port, &sink, &|us| head.pause(s, us)) == Some(false) {
                let done = self.run(s, head, running);
                self.io
                    .0
                    .log(format_args!("the link was lost; anew: {done:?}"));
                head.program();
            }
        }
        drop(guard);
    }
}

impl Running {
    /// The slowest display clock it runs with.
    fn display_khz(&self) -> u32 {
        let link = self.setup.map_or(0, |s| s.display_khz());
        self.mode.clock_khz.max(link)
    }

    fn limited(&self) -> bool {
        self.setup.is_some_and(|s| s.limited)
    }

    /// Whether it is `other` in all that the monitor sees.
    fn is(&self, other: &Self) -> bool {
        self.setup == other.setup
    }

    /// Whether `other`'s picture fits it: the same timings on the same port.
    fn same_picture(&self, other: &Self) -> bool {
        match (&self.setup, &other.setup) {
            (Some(a), Some(b)) => a.same_timings(b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

/// The timing the watermarks go by.
fn timing(mode: &Mode) -> Timing {
    Timing {
        pixel_khz: mode.clock_khz,
        htotal: u32::from(mode.htotal),
        vblank: u32::from(mode.vtotal - mode.vdisplay),
    }
}

/// The cursor's load on the buffer.
pub(crate) fn cursor_load(size: plane::CursorSize, height: u32) -> Load {
    Load {
        width: size.width(),
        height,
        bytes_per_pixel: 4,
        tiling: Tiling::Linear,
    }
}
