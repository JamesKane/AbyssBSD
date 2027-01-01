// SPDX-License-Identifier: BSD-2-Clause
//! The codec tried from inside the kernel: an H.264 stream from a file goes through a
//! decoder session, and the pictures that come out are counted and summed. A stage of
//! `dev.msm.N.video`, like the others; no program reaches it.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use qcom_iris::session::Settings;
use qcom_iris::sizes::{self, Codec, Picture};
use sched::Sleepable;
use vm::dma::DmaCoherent;

use super::session::{Done, Session, Trouble};
use super::{Shared, Video};

/// How many stream buffers the test keeps in flight.
const INPUTS: u32 = 4;
/// How long the firmware may be silent while there is work for it, in nanoseconds.
const SILENT_NS: u64 = 3_000_000_000;
/// The size the stream is said to have before the firmware has read it.
const GUESS: (u32, u32) = (320, 240);

/// The sum of the pictures' visible samples: FNV-1a of 64 bits, each picture's first plane
/// by rows and then its second, which is the sum of the pictures written one after the
/// other as raw NV12.
struct Sum(u64);

impl Sum {
    const fn new() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }

    fn picture(
        &mut self,
        memory: &DmaCoherent<u8>,
        done: &Done,
        set: &Settings,
        stride: usize,
        lines: usize,
    ) {
        let [left, top, right, bottom] = set.crop.map(|c| c as usize);
        let width = (set.width as usize).saturating_sub(left + right);
        let height = (set.height as usize).saturating_sub(top + bottom);
        let start = done.data_at as usize;
        let mut row = |from: usize| {
            for at in from..from + width {
                let b = if at < memory.len() {
                    memory.read(at)
                } else {
                    0
                };
                self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
            }
        };
        for y in 0..height {
            row(start + (top + y) * stride + left);
        }
        for y in 0..height / 2 {
            row(start + stride * lines + (top / 2 + y) * stride + left);
        }
    }
}

/// Where each access unit of an H.264 byte stream begins: at its delimiter (unit type 9).
/// A stream with none is one unit.
fn units(stream: &[u8]) -> Vec<core::ops::Range<usize>> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 < stream.len() {
        if stream[at..at + 3] == [0, 0, 1] {
            if stream[at + 3] & 0x1F == 9 {
                // The zero before a start code belongs to it.
                starts.push(if at > 0 && stream[at - 1] == 0 {
                    at - 1
                } else {
                    at
                });
            }
            at += 3;
        } else {
            at += 1;
        }
    }
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    let ends = starts.iter().skip(1).copied().chain([stream.len()]);
    starts
        .iter()
        .copied()
        .zip(ends)
        .map(|(a, b)| a..b)
        .collect()
}

/// What a run of the test has got to.
struct Run {
    set: Settings,
    stride: usize,
    lines: usize,
    outputs: Vec<DmaCoherent<u8>>,
    pictures: u32,
    bad: u32,
    changes: u32,
    sum: Sum,
}

impl Video {
    /// Decodes `stream`, H.264 pictures each after a delimiter, and says what came of it.
    pub(crate) fn decode(&self, s: &Sleepable, stream: Result<Vec<u8>, String>) -> String {
        let now = *self.state.lock();
        let text = match stream.and_then(|stream| self.decode_all(s, &stream)) {
            Ok(text) => format!("decoded: {text}"),
            Err(why) => format!("not decoded: {why}"),
        };
        self.settle(now, text)
    }

    fn decode_all(&self, s: &Sleepable, stream: &[u8]) -> Result<String, String> {
        let session = self.open(s, Codec::H264).map_err(|e| e.text())?;
        let m = self.shared.lock().clone().ok_or("no shared memory")?;
        let mut run = Run {
            set: session.settings(),
            stride: 0,
            lines: 0,
            outputs: Vec::new(),
            pictures: 0,
            bad: 0,
            changes: 0,
            sum: Sum::new(),
        };
        let mut inputs = Vec::new();
        let result = self.decode_with(s, &session, &m, stream, &mut run, &mut inputs);
        let closed = session.close(self, s);
        if closed.is_err() {
            // The firmware may still hold them.
            core::mem::forget(inputs);
            core::mem::forget(core::mem::take(&mut run.outputs));
        }
        let said = |r: &Run| {
            format!(
                "{} pictures ({} not shown) of {}x{}, {} reference pictures, settings {} \
                 times, sum {:#018x}",
                r.pictures, r.bad, r.set.width, r.set.height, r.set.pictures, r.changes, r.sum.0
            )
        };
        match (result, closed) {
            (Ok(()), Ok(())) => Ok(said(&run)),
            (Ok(()), Err(e)) => Err(format!("{}; then the close: {}", said(&run), e.text())),
            (Err(e), _) => Err(format!("{}; after {}", e, said(&run))),
        }
    }

    fn decode_with(
        &self,
        s: &Sleepable,
        session: &Arc<Session>,
        m: &Shared,
        stream: &[u8],
        run: &mut Run,
        inputs: &mut Vec<DmaCoherent<u8>>,
    ) -> Result<(), String> {
        let text = |e: Trouble| e.text();
        let units = units(stream);
        let bytes = sizes::stream(Codec::H264, GUESS.0, GUESS.1);
        let len = usize::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        let size = u32::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        if units.iter().any(|u| u.len() > len) {
            return Err("a picture of the stream is larger than a stream buffer".into());
        }
        for _ in 0..INPUTS {
            let one = m
                .tag
                .coherent::<u8>(len)
                .map_err(|_| String::from("no memory for the stream"))?;
            inputs.push(one);
        }
        let mut free: Vec<u32> = (0..INPUTS).collect();
        session
            .start_stream(self, s, GUESS.0, GUESS.1)
            .map_err(text)?;
        let (mut next, mut draining, mut started) = (0usize, false, false);
        loop {
            while next < units.len()
                && let Some(index) = free.pop()
            {
                let memory = &inputs[index as usize];
                let unit = &stream[units[next].clone()];
                for (at, &b) in unit.iter().enumerate() {
                    memory.write(at, b);
                }
                next += 1;
                let used = u32::try_from(unit.len()).unwrap_or(u32::MAX);
                session
                    .queue_stream(self, index, memory.bus_addr(), size, used, next as u64)
                    .map_err(text)?;
            }
            if next == units.len() && started && !draining {
                session.drain(self, s).map_err(text)?;
                draining = true;
            }
            if !session.wait_any(self, s, SILENT_NS).map_err(text)? {
                return Err(format!(
                    "nothing in 3 s with {next} of {} pictures given, draining {draining}, {} \
                     dropped",
                    units.len(),
                    session.dropped()
                ));
            }
            if session.take_change().is_some() {
                if started {
                    session
                        .stop(self, s, qcom_iris::session::Port::Pictures)
                        .map_err(text)?;
                    run.outputs.clear();
                }
                self.pictures(s, session, m, run)?;
                started = true;
            }
            while let Some(index) = session.take_stream_back() {
                free.push(index);
            }
            while let Some(done) = session.take_picture() {
                let Some(memory) = run.outputs.get(done.index as usize) else {
                    return Err(format!(
                        "a picture in buffer {}, which was not given",
                        done.index
                    ));
                };
                if done.bad {
                    run.bad += 1;
                } else if done.bytes != 0 {
                    run.pictures += 1;
                    run.sum
                        .picture(memory, &done, &run.set, run.stride, run.lines);
                }
                if done.last && draining {
                    return Ok(());
                }
                let size = u32::try_from(memory.len()).unwrap_or(u32::MAX);
                session
                    .queue_picture(self, done.index, memory.bus_addr(), size)
                    .map_err(text)?;
            }
        }
    }

    /// Starts the pictures' port in the stream's settings and gives it buffers.
    fn pictures(
        &self,
        s: &Sleepable,
        session: &Session,
        m: &Shared,
        run: &mut Run,
    ) -> Result<(), String> {
        let format = Picture::Nv12;
        let set = session
            .start_pictures(self, s, format)
            .map_err(|e| e.text())?;
        if set.depth != 8 {
            return Err(format!(
                "a stream of {} bits, which this test does not sum",
                set.depth
            ));
        }
        let (stride, lines) = format
            .stride_lines(set.width, set.height)
            .ok_or("no stride for the format")?;
        run.set = set;
        run.stride = stride as usize;
        run.lines = lines as usize;
        run.changes += 1;
        let bytes = format.bytes(set.width, set.height);
        let len = usize::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        let size = u32::try_from(bytes).map_err(|_| String::from("a buffer too large"))?;
        for index in 0..set.pictures + 2 {
            let one = m
                .tag
                .coherent::<u8>(len)
                .map_err(|_| String::from("no memory for a picture"))?;
            session
                .queue_picture(self, index, one.bus_addr(), size)
                .map_err(|e| e.text())?;
            run.outputs.push(one);
        }
        Ok(())
    }
}
