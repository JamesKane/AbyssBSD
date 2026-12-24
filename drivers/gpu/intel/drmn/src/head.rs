// SPDX-License-Identifier: BSD-2-Clause
//! The pipe: the mode it runs, for whom, and what its planes show.
//!
//! Two take turns with it: the console, on firmware's picture, and a
//! client's commits. The planes may only be on while the pipe runs, so what a
//! client wants on them is kept, and shown once the pipe is up.
//!
//! A mode set sleeps, under [`Head::modes`]. A commit may; the last close of
//! the card may not, so the worker sets the console's mode then. A panic can
//! neither sleep nor take a lock: it asks the registers what runs.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use drm::kms::Fb;
use i915::display::Pipe;
use i915::modeset::{self, Setup};
use i915::plane::{self, Cursor, Picture};
use i915::watermark::{self, Latency, Load, Share, Shares, Timing};
use i915::{dp, mailbox};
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

#[derive(Debug)]
struct Now {
    /// `None` when the pipe is off.
    running: Option<Running>,
    turn: Turn,
    /// The mode's parts of the display buffer, for a plane that fills the
    /// pipe and no cursor.
    shares: Shares,
    /// What a client last asked for.
    wanted: Option<Running>,
    picture: Option<Picture>,
    /// With its part of the buffer, by the mode that runs.
    cursor: Option<(Cursor, Share)>,
}

/// The console, kept ready: a panic can neither compute nor wait.
#[derive(Debug)]
pub(crate) struct Console {
    pub(crate) running: Running,
    pub(crate) picture: Picture,
    pub(crate) shares: Shares,
}

/// Why a mode does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The link is firmware's, and stays so.
    Fixed,
    /// Memory is too slow for it.
    Watermarks,
    Hardware(modeset::Error),
}

#[derive(Debug)]
pub(crate) struct Head {
    pub(crate) io: Io,
    pub(crate) global: Arc<Global>,
    pub(crate) irq: Arc<Irq>,
    pub(crate) pipe: Pipe,
    pub(crate) latency: Latency,
    pub(crate) console: Console,
    pub(crate) shown: [Arc<Shown>; 2],
    pub(crate) bell: Bell,
    /// Held while the pipe goes off or on.
    modes: Mutex<()>,
    now: SpinLock<Now>,
    /// Somebody waits for a frame of a pipe that has none.
    starved: AtomicBool,
    /// The console's mode failed: not tried again before the next client.
    given_up: AtomicBool,
    /// The frame count when something was last programmed.
    programmed: AtomicU32,
}

impl Head {
    pub(crate) fn new(
        io: Io,
        global: Arc<Global>,
        irq: Arc<Irq>,
        pipe: Pipe,
        latency: Latency,
        console: Console,
    ) -> Self {
        let now = Now {
            running: Some(console.running),
            turn: Turn::Console,
            shares: console.shares.clone(),
            wanted: None,
            picture: None,
            cursor: None,
        };
        Self {
            io,
            global,
            irq,
            pipe,
            latency,
            console,
            shown: [(); 2].map(|()| Arc::new(Shown::new())),
            bell: Bell::new(),
            modes: Mutex::new(&MODES, ()),
            now: SpinLock::new(now),
            starved: AtomicBool::new(false),
            given_up: AtomicBool::new(false),
            programmed: AtomicU32::new(0),
        }
    }

    pub(crate) fn frames(&self) -> u32 {
        // A GPU that is gone reads nothing any more.
        plane::frames(&self.io, self.pipe).unwrap_or(0)
    }

    /// The mode it runs, or did.
    pub(crate) fn mode(&self) -> Mode {
        let now = self.now.lock();
        now.running
            .or(now.wanted)
            .unwrap_or(self.console.running)
            .mode
    }

    /// The shares with this cursor. The first plane's is always that of a
    /// whole picture of the deepest pixels, so that it does not change while
    /// the cursor reads its own.
    pub(crate) fn shares(&self, mode: &Mode, cursor: Option<Load>) -> Option<Shares> {
        shares(mode, &self.latency, cursor)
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
        let cursor = self.with_share(&self.mode(), cursor);
        let mut now = self.now.lock();
        now.cursor = cursor;
        if now.turn == Turn::Client {
            self.program_cursor(&now);
        }
    }

    /// `cursor` and its part of the buffer in `mode`. Worked out with no
    /// spinlock held, for it allocates.
    fn with_share(&self, mode: &Mode, cursor: Option<Cursor>) -> Option<(Cursor, Share)> {
        let c = cursor?;
        let load = cursor_load(c.size, c.height);
        Some((c, self.shares(mode, Some(load))?.cursor))
    }

    fn program_picture(&self, now: &Now) {
        let Some(running) = &now.running else { return };
        match (&now.picture, now.shares.planes.first()) {
            (Some(p), Some(share)) => {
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
            Some((c, share)) => {
                let c = Cursor {
                    limited: running.limited(),
                    ..*c
                };
                plane::show_cursor(&self.io, self.pipe, &c, share);
            }
            None => plane::hide_cursor(&self.io, self.pipe, &now.shares.cursor),
        }
    }

    /// Runs `wanted` for a client, with its planes; `None` for what it wanted
    /// last. Nothing but the planes changes if that runs already.
    ///
    /// # Errors
    ///
    /// [`Refused`]: the pipe is off then.
    pub(crate) fn run_client(&self, s: &Sleepable, wanted: Option<Running>) -> Result<(), Refused> {
        let guard = self.modes.lock(s);
        let (wanted, runs) = {
            let mut now = self.now.lock();
            let wanted = wanted.or(now.wanted).unwrap_or(self.console.running);
            now.wanted = Some(wanted);
            (wanted, now.running.is_some_and(|r| r.is(&wanted)))
        };
        let done = if runs { Ok(()) } else { self.run(s, wanted) };
        let cursor = self.now.lock().cursor.as_ref().map(|(c, _)| *c);
        let cursor = self.with_share(&wanted.mode, cursor);
        {
            let mut now = self.now.lock();
            now.turn = Turn::Client;
            now.cursor = cursor;
            self.program_picture(&now);
            self.program_cursor(&now);
        }
        self.touched();
        drop(guard);
        done
    }

    /// Whether a client's commits go to the screen.
    pub(crate) fn is_clients(&self) -> bool {
        self.now.lock().turn == Turn::Client
    }

    /// Turns the pipe off, for a client: the monitor sleeps.
    pub(crate) fn stop_client(&self, s: &Sleepable) {
        let guard = self.modes.lock(s);
        self.now.lock().turn = Turn::Client;
        self.off(s);
        drop(guard);
    }

    /// Sets `wanted`, whatever runs. The caller holds [`Head::modes`].
    fn run(&self, s: &Sleepable, wanted: Running) -> Result<(), Refused> {
        let setup = wanted.setup.ok_or(Refused::Fixed)?;
        let shares = self.shares(&wanted.mode, None).ok_or(Refused::Watermarks)?;
        self.off(s);
        let pause = |us| self.pause(s, us);
        // Memory's clock stays where it is under planes that cannot do
        // without memory for so long as a change of it takes.
        let may = shares.memory_clock_may_change;
        if let Err(e) = mailbox::memory_clock_may_change(&self.io, may, &pause)
            && !may
        {
            self.io
                .0
                .log(format_args!("memory's clock may still change: {e:?}"));
        }
        modeset::enable(&self.io, self.pipe, &setup, &pause).map_err(Refused::Hardware)?;
        plane::checksums(&self.io, self.pipe, true);
        let old = {
            let mut now = self.now.lock();
            now.running = Some(wanted);
            core::mem::replace(&mut now.shares, shares)
        };
        drop(old);
        self.irq.errors(self.pipe, true);
        Ok(())
    }

    /// Runs `f` while no mode is set, and so nobody else uses the side
    /// channels.
    pub(crate) fn between_modes<R>(&self, s: &Sleepable, f: impl FnOnce() -> R) -> R {
        let guard = self.modes.lock(s);
        let r = f();
        drop(guard);
        r
    }

    /// Sets the mode anew if a DisplayPort sink has lost its link: it was
    /// unplugged for a moment, or switched off.
    pub(crate) fn mend_link(&self, s: &Sleepable) {
        let guard = self.modes.lock(s);
        let (running, turn) = {
            let now = self.now.lock();
            (now.running, now.turn)
        };
        let link = running.and_then(|r| Some((r, r.setup?, r.setup?.sink?)));
        if let Some((running, setup, sink)) = link
            && dp::holds(&self.io, setup.to.port, &sink, &|us| self.pause(s, us)) == Some(false)
        {
            let done = self.run(s, running);
            self.io
                .0
                .log(format_args!("the link was lost; anew: {done:?}"));
            match turn {
                Turn::Client => {
                    let now = self.now.lock();
                    self.program_picture(&now);
                    self.program_cursor(&now);
                }
                Turn::Console if done.is_ok() => self.show_console(),
                Turn::Console => {}
            }
            self.touched();
        }
        drop(guard);
    }

    fn off(&self, s: &Sleepable) {
        let was = {
            let mut now = self.now.lock();
            if now.running.is_none() {
                return;
            }
            // Firmware's own link could not be brought back.
            if now.running.is_some_and(|r| r.setup.is_none()) {
                plane::hide(&self.io, self.pipe, 0);
                plane::hide_cursor(&self.io, self.pipe, &now.shares.cursor);
                return;
            }
            now.running.take()
        };
        self.irq.errors(self.pipe, false);
        let pause = |us| self.pause(s, us);
        // While it still hears.
        if let Some(sink) = was.and_then(|r| r.setup?.sink) {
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

    fn pause(&self, s: &Sleepable, us: u32) {
        if us >= 1000 {
            self.io.0.sleep_ms(s, us.div_ceil(1000));
        } else {
            self.io.0.delay_us(us);
        }
    }

    /// The console's turn, when a client has left. Its picture is shown at
    /// once if its mode runs; the worker sees to the rest.
    pub(crate) fn return_console(&self) {
        let mut now = self.now.lock();
        now.turn = Turn::Console;
        now.picture = None;
        now.cursor = None;
        let runs = now
            .running
            .is_some_and(|r| r.same_picture(&self.console.running));
        if runs {
            self.show_console();
        }
        drop(now);
        self.given_up.store(false, Ordering::Release);
        if !runs {
            self.bell.ring();
        }
    }

    /// Sets the console's mode, if it is the console's turn and it does not
    /// run. Whether the console is on the screen, or need not be.
    pub(crate) fn restore_console(&self, s: &Sleepable) -> bool {
        let guard = self.modes.lock(s);
        let needed = {
            let now = self.now.lock();
            now.turn == Turn::Console
                && !self.given_up.load(Ordering::Acquire)
                && !now
                    .running
                    .is_some_and(|r| r.same_picture(&self.console.running))
        };
        let done = !needed
            || match self.run(s, self.console.running) {
                Ok(()) => {
                    self.show_console();
                    true
                }
                Err(e) => {
                    self.given_up.store(true, Ordering::Release);
                    self.io
                        .0
                        .log(format_args!("the console's mode does not run: {e:?}"));
                    false
                }
            };
        drop(guard);
        done
    }

    /// Shows the console on a pipe that runs its mode: register writes, and
    /// nothing that waits.
    pub(crate) fn show_console(&self) {
        let c = &self.console;
        plane::hide_cursor(&self.io, self.pipe, &c.shares.cursor);
        if let Some(share) = c.shares.planes.first() {
            let picture = Picture {
                limited: modeset::limited(&self.io, self.pipe),
                ..c.picture
            };
            plane::show(&self.io, self.pipe, 0, &picture, share);
        }
        self.touched();
    }

    /// The console, whatever goes on: in a panic, with every other processor
    /// stopped. No lock, no sleep; a mode set spins for some 30 ms.
    pub(crate) fn panic(&self) {
        let spin = |us| self.io.0.delay_us(us);
        if let Some(setup) = &self.console.running.setup
            && !modeset::runs(&self.io, self.pipe, setup)
        {
            modeset::disable(&self.io, self.pipe, &spin);
            let _ = modeset::enable(&self.io, self.pipe, setup, &spin);
        }
        self.show_console();
    }
}

impl Running {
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

/// The shares of a pipe that runs alone in `mode`.
pub(crate) fn shares(mode: &Mode, latency: &Latency, cursor: Option<Load>) -> Option<Shares> {
    let whole = Load {
        width: u32::from(mode.hdisplay),
        height: u32::from(mode.vdisplay),
        bytes_per_pixel: 4,
        tiling: Picture::TILING,
    };
    let all = 0..watermark::BLOCKS;
    watermark::share(all, true, &timing(mode), latency, &[Some(whole)], cursor)
}

/// The cursor's load on the buffer.
pub(crate) fn cursor_load(size: plane::CursorSize, height: u32) -> Load {
    Load {
        width: size.width(),
        height,
        bytes_per_pixel: 4,
        tiling: Picture::TILING,
    }
}
