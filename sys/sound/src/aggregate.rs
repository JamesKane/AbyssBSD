// SPDX-License-Identifier: BSD-2-Clause
//! Aggregate devices in the engine (docs/devices/audio.md §4.5): several devices as one `pcm`
//! whose channels are the members' channels side by side.
//!
//! The aggregate is a `pcm` with no driver of its own. Its first member is the clock: when that
//! member's driver runs a cycle, the aggregate runs one too, and [`pcm::aggregate`] splits the
//! mix (or joins the captured frames), passing the first member's channels through and bringing
//! every other member's to its own clock and back. The other members' drivers drain or fill
//! their converter's ring from their own cycles. A member that leaves becomes silence; if the
//! first one leaves, the aggregate goes with it.

use crate::mixer::{MixerSpec, VolumeModel};
use crate::pcm::{HwSpec, MAX_CYCLE_FRAMES, Pcm, PcmConfig};
use crate::registry;
use abi::errno::Errno;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use pcm::aggregate::{Aggregate, Direction};
use pcm::format::Format;
use sync::SpinLock;

/// Frames each follower's ring holds when settled (43 ms at 48 kHz): more than the bursts in
/// which a driver takes them.
const TARGET: usize = 2048;
/// The unit numbers aggregates take, above any a driver is given.
const FIRST_UNIT: u32 = 64;

/// What a `pcm` device is to an aggregate.
#[derive(Clone)]
pub(crate) enum Link {
    /// Member `n` (0 is the clock).
    Member(Arc<Group>, usize),
    /// The aggregate's own device.
    Virtual(Arc<Group>),
}

/// One aggregate.
pub(crate) struct Group {
    /// The aggregate's device (weak: the registry holds it).
    device: SpinLock<Weak<Pcm>>,
    members: SpinLock<Vec<Arc<Pcm>>>,
    /// For each member, silence on its way ahead of its playback: the members whose drivers
    /// queue less are held back until the one that queues most is level with them.
    lines: Vec<SpinLock<VecDeque<i32>>>,
    stages: SpinLock<Stages>,
    /// Working frames of the two directions, which the clock member's cycles use.
    play_buf: SpinLock<Buffers>,
    rec_buf: SpinLock<Buffers>,
}

struct Stages {
    play: Option<Aggregate>,
    rec: Option<Aggregate>,
    /// Frames the members go on playing after the last channel stops: what the delay line and
    /// the followers' rings still hold.
    tail: usize,
}

struct Buffers {
    /// Every member's channels.
    all: Vec<i32>,
    /// One member's.
    own: Vec<i32>,
}

impl Buffers {
    fn new() -> Self {
        let n = MAX_CYCLE_FRAMES * usize::from(::pcm::MAX_CHANNELS);
        Self {
            all: alloc::vec![0; n],
            own: alloc::vec![0; n],
        }
    }
}

impl core::fmt::Debug for Group {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Group")
    }
}

/// Adds `add` to `out`, sample for sample, holding at full scale.
fn mix_into(out: &mut [i32], add: &[i32]) {
    for (o, &a) in out.iter_mut().zip(add) {
        *o = o.saturating_add(a);
    }
}

/// Input frames consumed per output frame from a device at `from` to one at `to`, Q32, if the
/// converter can do it.
fn ratio(from: u32, to: u32) -> Option<u64> {
    let r = (u64::from(from) << 32) / u64::from(to.max(1));
    (1 << 31..=1 << 33).contains(&r).then_some(r)
}

/// Makes an aggregate of the devices with these units, the first one its clock, and returns its
/// `pcm` device, which the caller adds to the registry.
///
/// # Errors
///
/// `ENXIO` for a unit with no device; `EBUSY` for one already in an aggregate (or an aggregate);
/// `EINVAL` for fewer than two, a repeated one, more than eight channels in all, rates more than
/// a factor of two apart, or no direction that all the members have.
pub fn create(units: &[u32]) -> Result<Arc<Pcm>, Errno> {
    if units.len() < 2 {
        return Err(Errno::EINVAL);
    }
    let mut members = Vec::new();
    for (i, &u) in units.iter().enumerate() {
        if units[..i].contains(&u) {
            return Err(Errno::EINVAL);
        }
        members.push(registry::unit(u).ok_or(Errno::ENXIO)?);
    }
    let unit = (FIRST_UNIT..)
        .find(|&u| registry::unit(u).is_none())
        .ok_or(Errno::ENXIO)?;
    assemble(members, unit)
}

/// [`create`] from the devices themselves.
pub(crate) fn assemble(members: Vec<Arc<Pcm>>, unit: u32) -> Result<Arc<Pcm>, Errno> {
    if members.len() < 2 {
        return Err(Errno::EINVAL);
    }
    if members.iter().any(|m| m.link().is_some()) {
        return Err(Errno::EBUSY);
    }
    let master = Arc::clone(&members[0]);
    let mc = master.config();
    let channels: Vec<u8> = members
        .iter()
        .map(|m| m.config().mix_format.channels)
        .collect();
    let total: usize = channels.iter().map(|&c| usize::from(c)).sum();
    if total > usize::from(::pcm::MAX_CHANNELS) {
        return Err(Errno::EINVAL);
    }
    let play = members.iter().all(|m| m.config().play > 0);
    let rec = members.iter().all(|m| m.config().rec > 0);
    if !play && !rec {
        return Err(Errno::EINVAL);
    }
    let rate = mc.mix_rate;
    let cycle = usize::try_from(rate / 100).unwrap_or(480);
    let stage = |dir: Direction| -> Result<Aggregate, Errno> {
        let mut a = Aggregate::new(dir, channels[0], &channels[1..], cycle, rate, TARGET)
            .ok_or(Errno::EINVAL)?;
        for (i, m) in members[1..].iter().enumerate() {
            let other = m.config().mix_rate;
            let nominal = match dir {
                Direction::Play => ratio(rate, other),
                Direction::Capture => ratio(other, rate),
            };
            a.set_nominal(i, nominal.ok_or(Errno::EINVAL)?);
        }
        Ok(a)
    };
    let stages = Stages {
        play: play.then(|| stage(Direction::Play)).transpose()?,
        rec: rec.then(|| stage(Direction::Capture)).transpose()?,
        tail: 0,
    };
    let names: Vec<String> = members.iter().map(|m| m.nameunit()).collect();
    let total = u8::try_from(total).unwrap_or(0);
    // The `pcm` and `vol` controls, applied by the engine.
    let devmask = 0x011;
    let cfg = PcmConfig {
        unit,
        desc: alloc::format!("aggregate of {}", names.join(", ")),
        status: String::from("on nexus0"),
        play: u8::from(play),
        rec: u8::from(rec),
        hw: HwSpec {
            min_rate: rate,
            max_rate: rate,
            formats: mc.hw.formats,
            min_channels: total,
            max_channels: total,
        },
        mixer: MixerSpec {
            devmask,
            recmask: 0,
            stereodevs: devmask,
            caps: devmask,
            multiple_sources: false,
            recsrc: 0,
            initial: 100,
            levels: [None; crate::mixer::NRDEVICES],
            volume: VolumeModel::Software,
        },
        mix_format: Format::new(mc.mix_format.sample, total),
        mix_rate: rate,
        alias: None,
        hw_buffer: mc.hw_buffer,
        buffer_size: mc.buffer_size,
        attach_info: String::new(),
    };
    let device = Pcm::with_memory(cfg, master.memory_factory());
    let longest = members
        .iter()
        .map(|m| m.output_latency_us())
        .max()
        .unwrap_or(0);
    device.set_output_latency(
        u32::try_from((u64::from(longest) * u64::from(rate) / 1_000_000) + TARGET as u64)
            .unwrap_or(0),
    );
    let lines = members
        .iter()
        .map(|m| {
            let c = m.config();
            let short = u64::from(longest - m.output_latency_us());
            let frames = short * u64::from(c.mix_rate) / 1_000_000;
            let n = usize::try_from(frames).unwrap_or(0) * usize::from(c.mix_format.channels);
            let mut line = VecDeque::with_capacity(n + MAX_CYCLE_FRAMES);
            line.extend(core::iter::repeat_n(0, n));
            SpinLock::new(line)
        })
        .collect();
    let group = Arc::new(Group {
        device: SpinLock::new(Arc::downgrade(&device)),
        members: SpinLock::new(members),
        lines,
        stages: SpinLock::new(stages),
        play_buf: SpinLock::new(Buffers::new()),
        rec_buf: SpinLock::new(Buffers::new()),
    });
    device.set_link(Some(Link::Virtual(Arc::clone(&group))));
    for (i, m) in group.members().iter().enumerate() {
        m.set_link(Some(Link::Member(Arc::clone(&group), i)));
    }
    Ok(device)
}

/// The aggregate devices there are, with their members' units and whether each is still there (one
/// that left is silence; a device plugged in again under its unit is not it).
#[must_use]
pub fn all() -> Vec<(u32, Vec<(u32, bool)>)> {
    registry::all()
        .iter()
        .filter_map(|p| match p.link() {
            Some(Link::Virtual(g)) => Some((
                p.config().unit,
                g.members()
                    .iter()
                    .map(|m| (m.config().unit, m.link().is_some()))
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

impl Group {
    /// The aggregate's device, while it lasts.
    pub(crate) fn device(&self) -> Option<Arc<Pcm>> {
        self.device.lock().upgrade()
    }

    pub(crate) fn members(&self) -> Vec<Arc<Pcm>> {
        self.members.lock().clone()
    }

    /// Takes `new` back as the member that left, if it is that device plugged in again: the same
    /// unit, description, format and rate.
    pub(crate) fn rejoin(self: &Arc<Self>, new: &Arc<Pcm>) -> bool {
        let n = new.config();
        let mut members = self.members.lock();
        let Some(i) = members.iter().position(|m| {
            let c = m.config();
            m.link().is_none()
                && c.unit == n.unit
                && c.desc == n.desc
                && c.mix_format == n.mix_format
                && c.mix_rate == n.mix_rate
        }) else {
            return false;
        };
        if i == 0 {
            return false;
        }
        new.set_link(Some(Link::Member(Arc::clone(self), i)));
        members[i] = Arc::clone(new);
        drop(members);
        let mut s = self.stages.lock();
        if let Some(a) = &mut s.play {
            a.restore(i - 1);
        }
        if let Some(a) = &mut s.rec {
            a.restore(i - 1);
        }
        true
    }

    /// Whether the members are still to play what a stopped stream left on the way.
    pub(crate) fn draining(&self) -> bool {
        self.stages.lock().tail > 0
    }

    /// Back to silence at the target fill: the aggregate's device is opened again after it went
    /// idle.
    pub(crate) fn reset(&self) {
        let mut s = self.stages.lock();
        s.tail = 0;
        if let Some(a) = &mut s.play {
            a.reset();
        }
        if let Some(a) = &mut s.rec {
            a.reset();
        }
    }

    /// Member `i` (not the clock) has gone: silence in its channels.
    pub(crate) fn drop_follower(&self, i: usize) {
        let mut s = self.stages.lock();
        if let Some(a) = &mut s.play {
            a.remove(i - 1);
        }
        if let Some(a) = &mut s.rec {
            a.remove(i - 1);
        }
    }

    /// A member's cycle of `frames` frames, after its own channels: `out` is its hardware's mix
    /// (empty if it is not playing), `input` what its hardware captured (`None` if it is not
    /// capturing, `Some(None)` for silence).
    pub(crate) fn member_cycle(
        &self,
        i: usize,
        frames: usize,
        out: &mut [i32],
        input: Option<Option<&[i32]>>,
    ) {
        let Some(ch) = self
            .members
            .lock()
            .get(i)
            .map(|m| usize::from(m.config().mix_format.channels))
        else {
            return;
        };
        if !out.is_empty() {
            self.member_play(i, ch, frames, out);
        }
        if let Some(input) = input {
            self.member_capture(i, ch, frames, input);
        }
    }

    fn member_play(&self, i: usize, ch: usize, frames: usize, out: &mut [i32]) {
        let mut b = self.play_buf.lock();
        let Buffers { all, own } = &mut *b;
        let own = &mut own[..frames * ch];
        own.fill(0);
        if i == 0 {
            let Some(device) = self.device() else {
                return;
            };
            let total = usize::from(device.config().mix_format.channels);
            let playing = device.wants().1;
            let made = device.cycle_play(frames, &mut all[..frames * total]);
            let mut s = self.stages.lock();
            // The delay line, and a ring at its target, with as much again for the converter and
            // the cycles' granularity.
            s.tail = if playing {
                2 * TARGET
            } else {
                s.tail.saturating_sub(frames)
            };
            if let Some(a) = &mut s.play {
                a.play(&all[..made * total], own);
            }
        } else if let Some(a) = &mut self.stages.lock().play {
            a.take(i - 1, own);
        }
        if let Some(line) = self.lines.get(i) {
            let mut line = line.lock();
            if !line.is_empty() {
                line.extend(own.iter().copied());
                for (slot, v) in own.iter_mut().zip(line.drain(..frames * ch)) {
                    *slot = v;
                }
            }
        }
        mix_into(out, own);
    }

    fn member_capture(&self, i: usize, ch: usize, frames: usize, input: Option<&[i32]>) {
        let mut b = self.rec_buf.lock();
        let Buffers { all, own } = &mut *b;
        let own = &mut own[..frames * ch];
        match input {
            Some(x) => own.copy_from_slice(&x[..frames * ch]),
            None => own.fill(0),
        }
        if i == 0 {
            let Some(device) = self.device() else {
                return;
            };
            let total = usize::from(device.config().mix_format.channels);
            let all = &mut all[..frames * total];
            let has = match &mut self.stages.lock().rec {
                Some(a) => {
                    a.capture(own, all);
                    true
                }
                None => false,
            };
            if has {
                device.cycle_rec(frames, Some(all));
            }
        } else if let Some(a) = &mut self.stages.lock().rec {
            a.give(i - 1, own);
        }
    }
}
