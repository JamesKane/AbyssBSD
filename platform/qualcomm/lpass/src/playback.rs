// SPDX-License-Identifier: BSD-2-Clause
//! Playing: the order in which the DSP's graphs, the playback block and the sound chip go on and
//! off (specification 05 §8), and the blocks of sound that wait at the DSP.

use alloc::vec::Vec;

use qcom_spf::gpr::{self, Error, Packet};
use qcom_spf::graph::{self, Graph, Setting};
use qcom_spf::memory;
use sync::SpinLock;

use crate::blocks::{Io, Trouble};
use crate::chip::Chip;
use crate::route::{self, DEVICE, DEVICE_AFTER, FIRST, STREAM};

/// A block is 5 ms: the DSP wants whole milliseconds. Eight of them are with it, 40 ms.
pub const BLOCK_FRAMES: usize = 240;
pub const BLOCK_BYTES: u32 = 960;
pub const BLOCKS: u32 = 8;

/// This side's number for the stream: blocks are sent from it.
pub const STREAM_PORT: u32 = 0x1000_0001;

/// The DSP's sound service, as far as playing needs it.
pub trait Service {
    /// Sends a command from number `from` of this side to module `to`, and waits for its result.
    fn command(&self, from: u32, to: u32, opcode: u32, payload: &[u8]) -> Result<(), Error>;
    /// Puts sound in block `slot` of the shared memory, and sends it on with `token`.
    fn play(&self, slot: u32, sound: &[u8], token: u32) -> Result<(), Error>;
}

/// Why nothing plays: what was being done, and what came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Dsp(&'static str, Error),
    Hardware(&'static str, Trouble),
    /// The DSP took the sound and gave nothing back.
    Stalled,
}

/// What the DSP said of the blocks it was sent, counted where its messages arrive.
#[derive(Debug)]
pub struct Returned(SpinLock<Count>);

impl Default for Returned {
    fn default() -> Self {
        Self(SpinLock::new(Count::default()))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Count {
    /// Which stream is counted. Blocks of the one before may still come back.
    stream: u32,
    played: u32,
    refused: Option<Error>,
}

/// A block's token: its highest bit tells it from a command's.
fn token(stream: u32, slot: u32) -> u32 {
    1 << 31 | (stream & 0xff_ffff) << 8 | slot
}

impl Returned {
    /// Counts for `stream` from now on.
    fn begin(&self, stream: u32) {
        *self.0.lock() = Count {
            stream,
            ..Count::default()
        };
    }

    /// Takes a packet from the DSP. Whether it was about the stream.
    pub fn packet(&self, p: &Packet<'_>) -> bool {
        let mut c = self.0.lock();
        if p.from != FIRST || p.token & !0xff != token(c.stream, 0) {
            return false;
        }
        match memory::played(p.opcode, p.payload) {
            Some(Ok(())) => c.played += 1,
            Some(Err(e)) => c.refused = Some(e),
            None => return false,
        }
        true
    }

    /// Whether there is something to do.
    #[must_use]
    pub fn any(&self) -> bool {
        let c = self.0.lock();
        c.played > 0 || c.refused.is_some()
    }

    /// The blocks that came back since the last call.
    fn take(&self) -> Result<u32, Error> {
        let mut c = self.0.lock();
        let played = core::mem::take(&mut c.played);
        c.refused.map_or(Ok(played), Err)
    }
}

/// A stream that plays, or as much of it as was started.
pub struct Playback<'a, S, I> {
    service: &'a S,
    chip: &'a Chip<'a, I>,
    returned: &'a Returned,
    stream: u32,
    /// What there is to undo.
    opened: Vec<&'static Graph>,
    started: Vec<&'static Graph>,
    amplifiers: bool,
    /// The slot the next block goes to, and how many blocks the DSP has.
    next: u32,
    queued: u32,
    /// How often it had none left.
    pub dry: u32,
    pub blocks: u64,
}

impl<S, I> core::fmt::Debug for Playback<'_, S, I> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Playback")
            .field("queued", &self.queued)
            .field("blocks", &self.blocks)
            .finish_non_exhaustive()
    }
}

impl<'a, S: Service, I: Io> Playback<'a, S, I> {
    /// Starts stream number `stream` at a volume of `percent`, its blocks filled by `fill`.
    pub fn start(
        service: &'a S,
        chip: &'a Chip<'a, I>,
        returned: &'a Returned,
        stream: u32,
        percent: u8,
        fill: impl FnMut(&mut [u8]),
    ) -> Result<Self, Failure> {
        returned.begin(stream);
        let mut p = Self {
            service,
            chip,
            returned,
            stream,
            opened: Vec::new(),
            started: Vec::new(),
            amplifiers: false,
            next: 0,
            queued: 0,
            dry: 0,
            blocks: 0,
        };
        match p.bring_up(percent, fill) {
            Ok(()) => Ok(p),
            Err(e) => {
                // The first failure is the one that counts.
                let _ = p.stop();
                Err(e)
            }
        }
    }

    fn bring_up(&mut self, percent: u8, fill: impl FnMut(&mut [u8])) -> Result<(), Failure> {
        self.open(&STREAM, None)?;
        self.open(&DEVICE, DEVICE_AFTER)?;
        self.prepare(&DEVICE)?;
        self.prepare(&STREAM)?;
        self.start_graph(&STREAM)?;
        self.volume(percent)?;
        self.amplifiers = true;
        self.chip
            .headphones_on()
            .map_err(|e| Failure::Hardware("headphones on", e))?;
        self.start_graph(&DEVICE)?;
        self.feed(BLOCKS, fill)
    }

    fn manager(&self, what: &'static str, opcode: u32, payload: &[u8]) -> Result<(), Failure> {
        self.service
            .command(gpr::MANAGER, gpr::MANAGER, opcode, payload)
            .map_err(|e| Failure::Dsp(what, e))
    }

    fn open(&mut self, g: &'static Graph, after: Option<u32>) -> Result<(), Failure> {
        let r = self.manager("open", graph::OPEN, &g.open(after));
        // Without a clear no it may be open.
        if !matches!(r, Err(Failure::Dsp(_, Error::Refused(_)))) {
            self.opened.push(g);
        }
        r
    }

    fn prepare(&self, g: &Graph) -> Result<(), Failure> {
        for m in g.modules {
            let settings = route::settings(m);
            if settings.is_empty() {
                continue;
            }
            let payload = graph::settings(&settings);
            // The module that takes the sound is told by who sends it.
            let (from, to) = if m.number == FIRST {
                (STREAM_PORT, FIRST)
            } else {
                (gpr::MANAGER, gpr::MANAGER)
            };
            self.service
                .command(from, to, graph::SET, &payload)
                .map_err(|e| Failure::Dsp("settings", e))?;
        }
        self.manager("prepare", graph::PREPARE, &g.itself())
    }

    fn start_graph(&mut self, g: &'static Graph) -> Result<(), Failure> {
        let r = self.manager("start", graph::START, &g.itself());
        if !matches!(r, Err(Failure::Dsp(_, Error::Refused(_)))) {
            self.started.push(g);
        }
        r
    }

    /// Sets the volume, from 0 to 100.
    pub fn volume(&self, percent: u8) -> Result<(), Failure> {
        let set: [Setting; 1] = [route::volume(percent)];
        self.manager("volume", graph::SET, &graph::settings(&set))
    }

    /// Sends `n` blocks.
    fn feed(&mut self, n: u32, mut fill: impl FnMut(&mut [u8])) -> Result<(), Failure> {
        let mut sound = alloc::vec![0; BLOCK_BYTES as usize];
        for _ in 0..n {
            fill(&mut sound);
            self.service
                .play(self.next, &sound, token(self.stream, self.next))
                .map_err(|e| Failure::Dsp("a block", e))?;
            self.next = (self.next + 1) % BLOCKS;
            self.queued += 1;
            self.blocks += 1;
        }
        Ok(())
    }

    /// Replaces the blocks that came back since the last time: how many.
    pub fn refill(&mut self, fill: impl FnMut(&mut [u8])) -> Result<u32, Failure> {
        let back = self
            .returned
            .take()
            .map_err(|e| Failure::Dsp("a block", e))?
            .min(self.queued);
        self.queued -= back;
        if self.queued == 0 {
            self.dry += 1;
        }
        self.feed(back, fill)?;
        Ok(back)
    }

    /// Ends it. A step that fails does not keep the others from being done: the first failure is
    /// told.
    pub fn stop(mut self) -> Result<(), Failure> {
        let mut first = Ok(());
        let mut note = |r: Result<(), Failure>| {
            if first.is_ok() {
                first = r;
            }
        };
        while let Some(g) = self.started.pop() {
            note(self.manager("stop", graph::STOP, &g.itself()));
        }
        if self.amplifiers {
            let off = self.chip.headphones_off();
            note(off.map_err(|e| Failure::Hardware("headphones off", e)));
        }
        while let Some(g) = self.opened.pop() {
            note(self.manager("close", graph::CLOSE, &g.itself()));
        }
        first
    }
}
