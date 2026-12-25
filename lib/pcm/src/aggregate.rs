// SPDX-License-Identifier: BSD-2-Clause
//! Aggregate devices (docs/devices/audio.md §4.5): several devices as one, whose channels are the
//! members' channels side by side.
//!
//! One member is the **master**: the engine's cycle runs on its clock, and its channels pass
//! straight through. Every other member (a **follower**) runs on a clock of its own, so between
//! the engine and a follower sits an [`AsyncResampler`], with a [`Servo`] holding the follower's
//! FIFO near a target fill. The follower's driver drains (playback) or feeds (capture) the FIFO
//! at its own pace. The stage is pure: the host tests run it with scripted clocks.
//!
//! The master's channels are delayed by the followers' target fill, so that a frame written to
//! all members is played (or was captured) at the same time on each.
//!
//! A follower that leaves is replaced by silence (playback) or silence in its channels (capture)
//! without any change to the master's cycle; one that joins later starts primed with silence at
//! the target fill.

use crate::MAX_CHANNELS;
use crate::async_rate::{AsyncResampler, Servo, UNITY};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// Which way the sound flows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// From the engine to the members.
    Play,
    /// From the members to the engine.
    Capture,
}

/// The FIFOs' room, in targets.
const RESYNC: usize = 8;

/// One follower: its converter, its servo and its FIFO.
#[derive(Debug)]
struct Follower {
    channels: usize,
    conv: AsyncResampler,
    servo: Servo,
    /// Interleaved frames between the converter and the device (playback), or between the device
    /// and the converter (capture).
    fifo: VecDeque<i32>,
    /// Input frames per output frame when the clocks agree (the two rates' ratio).
    nominal: u64,
    /// Playback: frames of the priming silence still at the front of the FIFO. While there are
    /// some, a FIFO above its target sheds them: the drivers start by taking several cycles at
    /// once, and dropping silence lines the members up at once, where the servo would need
    /// many seconds.
    prime: usize,
    present: bool,
    /// Frames the device wanted (playback) or the engine wanted (capture) that were not there,
    /// and frames thrown away because the FIFO was full.
    underrun_frames: u64,
    overrun_frames: u64,
}

impl Follower {
    fn frames(&self) -> usize {
        self.fifo.len() / self.channels
    }
}

/// An aggregate: a master and followers, in one direction.
#[derive(Debug)]
pub struct Aggregate {
    dir: Direction,
    master_channels: usize,
    followers: Vec<Follower>,
    target: usize,
    /// The master's frames per cycle and rate, for the servos.
    cycle: usize,
    rate: u32,
    /// The master's channels on their way through, `target` frames long.
    delay: VecDeque<i32>,
    /// The master has run since the last reset: until then the followers' devices, which may
    /// start first, get silence and give nothing, so that their rings stay at the target.
    started: bool,
    scratch_in: Vec<i32>,
    scratch_out: Vec<i32>,
}

impl Aggregate {
    /// An aggregate with a master of `master_channels` channels and followers of the given
    /// channel counts, in the order their channels follow the master's. `cycle` is the master's
    /// frames per cycle, `rate` its rate, and `target` the frames each follower's FIFO holds when
    /// settled. `None` if a channel count is out of range or the total passes eight times the
    /// maximum per device.
    #[must_use]
    pub fn new(
        dir: Direction,
        master_channels: u8,
        followers: &[u8],
        cycle: usize,
        rate: u32,
        target: usize,
    ) -> Option<Self> {
        if !(1..=MAX_CHANNELS).contains(&master_channels) {
            return None;
        }
        let mut list = Vec::new();
        for &c in followers {
            let ch = usize::from(c);
            let mut fifo = VecDeque::with_capacity((RESYNC + 1) * target.max(cycle) * ch);
            fifo.extend(core::iter::repeat_n(0, target * ch));
            list.push(Follower {
                channels: ch,
                conv: AsyncResampler::new(c)?,
                servo: Servo::new(UNITY, target, cycle, rate),
                fifo,
                nominal: UNITY,
                prime: target,
                present: true,
                underrun_frames: 0,
                overrun_frames: 0,
            });
        }
        let mc = usize::from(master_channels);
        let mut delay = VecDeque::with_capacity((target + 2 * cycle) * mc);
        delay.extend(core::iter::repeat_n(0, target * mc));
        Some(Self {
            dir,
            master_channels: mc,
            followers: list,
            target,
            cycle,
            rate,
            delay,
            started: false,
            scratch_in: Vec::new(),
            scratch_out: Vec::new(),
        })
    }

    /// Channels per frame across all the members.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.master_channels + self.followers.iter().map(|f| f.channels).sum::<usize>()
    }

    /// Follower `i` runs at another nominal rate than the master: `nominal` input frames per
    /// output frame, Q32 (playing, the master's rate over the follower's; capturing, the other
    /// way round).
    pub fn set_nominal(&mut self, i: usize, nominal: u64) {
        let (target, cycle, rate) = (self.target, self.cycle, self.rate);
        if let Some(f) = self.followers.get_mut(i) {
            f.nominal = nominal;
            f.servo = Servo::new(nominal, target, cycle, rate);
            f.conv.set_ratio(nominal);
        }
    }

    /// Empties everything, back to silence at the target fill (the aggregate went idle).
    pub fn reset(&mut self) {
        for i in 0..self.followers.len() {
            if self.followers[i].present {
                self.restore(i);
            }
        }
        self.started = false;
        self.delay.clear();
        self.delay
            .extend(core::iter::repeat_n(0, self.target * self.master_channels));
    }

    /// Takes follower `i` out: its channels become silence at once. (Its slot stays, so the other
    /// members' channels keep their places.)
    pub fn remove(&mut self, i: usize) {
        if let Some(f) = self.followers.get_mut(i) {
            f.present = false;
            f.fifo.clear();
        }
    }

    /// Puts follower `i` back, primed with silence at the target fill.
    pub fn restore(&mut self, i: usize) {
        let (target, cycle, rate) = (self.target, self.cycle, self.rate);
        if let Some(f) = self.followers.get_mut(i) {
            f.present = true;
            f.fifo.clear();
            f.fifo.extend(core::iter::repeat_n(0, target * f.channels));
            f.prime = target;
            f.conv = AsyncResampler::new(u8::try_from(f.channels).unwrap_or(1))
                .unwrap_or_else(|| f.conv.clone());
            f.conv.set_ratio(f.nominal);
            f.servo = Servo::new(f.nominal, target, cycle, rate);
        }
    }

    /// Frames follower `i`'s FIFO holds.
    #[must_use]
    pub fn fill(&self, i: usize) -> usize {
        self.followers.get(i).map_or(0, Follower::frames)
    }

    /// Frames follower `i` was short of, and frames it had to drop.
    #[must_use]
    pub fn losses(&self, i: usize) -> (u64, u64) {
        self.followers
            .get(i)
            .map_or((0, 0), |f| (f.underrun_frames, f.overrun_frames))
    }

    /// The ratio follower `i`'s converter runs at now, Q32 (`UNITY` is equal rates).
    #[must_use]
    pub fn ratio(&self, i: usize) -> u64 {
        self.followers.get(i).map_or(UNITY, |f| f.conv.ratio())
    }

    /// Playback: one cycle's frames of every member's channels in `mixed` (master first, then
    /// each follower, interleaved) go out: the master's into `master_out`, each follower's
    /// through its converter into its FIFO. Whole frames only.
    pub fn play(&mut self, mixed: &[i32], master_out: &mut [i32]) {
        debug_assert_eq!(self.dir, Direction::Play);
        self.started = true;
        let total = self.channels();
        let frames = (mixed.len() / total).min(master_out.len() / self.master_channels);
        let mc = self.master_channels;
        for f in 0..frames {
            self.delay.extend(&mixed[f * total..f * total + mc]);
        }
        for slot in master_out.iter_mut().take(frames * mc) {
            *slot = self.delay.pop_front().unwrap_or(0);
        }
        let mut first = self.master_channels;
        for fol in &mut self.followers {
            let own = first;
            first += fol.channels;
            if !fol.present {
                continue;
            }
            let shed = fol.frames().saturating_sub(self.target).min(fol.prime);
            fol.fifo.drain(..shed * fol.channels);
            fol.prime -= shed;
            self.scratch_in.clear();
            for f in 0..frames {
                self.scratch_in
                    .extend_from_slice(&mixed[f * total + own..f * total + own + fol.channels]);
            }
            fol.conv.set_ratio(fol.servo.update(fol.frames()));
            self.scratch_out.clear();
            self.scratch_out
                .resize(fol.conv.output_frames_for(frames) * fol.channels, 0);
            let (_, made) = fol.conv.process(&self.scratch_in, &mut self.scratch_out);
            fol.fifo.extend(&self.scratch_out[..made * fol.channels]);
            // A follower that stopped draining must not grow without bound.
            let cap = RESYNC * self.target.max(frames) * fol.channels;
            if fol.fifo.len() > cap {
                let drop = fol.fifo.len() - cap;
                fol.fifo.drain(..drop);
                fol.overrun_frames += (drop / fol.channels) as u64;
            }
        }
    }

    /// Playback: follower `i`'s device takes `out.len() / channels` frames at its own clock. What
    /// the FIFO lacks is silence, counted. Returns the frames given from the FIFO.
    pub fn take(&mut self, i: usize, out: &mut [i32]) -> usize {
        let Some(f) = self.followers.get_mut(i) else {
            out.fill(0);
            return 0;
        };
        if !self.started {
            out.fill(0);
            return 0;
        }
        let want = out.len() / f.channels;
        // A device that started late would play that far behind for a long while: drop to the
        // target instead.
        let ahead = f.frames();
        if ahead > RESYNC / 2 * self.target + want {
            let extra = ahead - self.target - want;
            f.fifo.drain(..extra * f.channels);
            f.overrun_frames += extra as u64;
        }
        let have = f.frames().min(want);
        for slot in out.iter_mut().take(have * f.channels) {
            *slot = f.fifo.pop_front().unwrap_or(0);
        }
        out[have * f.channels..].fill(0);
        f.prime = f.prime.saturating_sub(have);
        if f.present {
            f.underrun_frames += (want - have) as u64;
        }
        have
    }

    /// Capture: follower `i`'s device delivers frames at its own clock.
    pub fn give(&mut self, i: usize, frames: &[i32]) {
        let target = self.target;
        let Some(f) = self.followers.get_mut(i) else {
            return;
        };
        if !f.present || !self.started {
            return;
        }
        f.fifo.extend(frames);
        let cap = RESYNC * target.max(1) * f.channels;
        if f.fifo.len() > cap {
            let drop = f.fifo.len() - cap;
            f.fifo.drain(..drop);
            f.overrun_frames += (drop / f.channels) as u64;
        }
    }

    /// Capture: one cycle. `master_in` is the master's frames; `out` receives every member's
    /// channels side by side, the followers' brought to the master's clock. Whole frames only.
    pub fn capture(&mut self, master_in: &[i32], out: &mut [i32]) {
        debug_assert_eq!(self.dir, Direction::Capture);
        self.started = true;
        let total = self.channels();
        let frames = (master_in.len() / self.master_channels).min(out.len() / total);
        let mc = self.master_channels;
        self.delay.extend(&master_in[..frames * mc]);
        for f in 0..frames {
            for c in 0..mc {
                out[f * total + c] = self.delay.pop_front().unwrap_or(0);
            }
        }
        let mut first = self.master_channels;
        for fol in &mut self.followers {
            let own = first;
            first += fol.channels;
            self.scratch_out.clear();
            self.scratch_out.resize(frames * fol.channels, 0);
            let mut made = 0;
            if fol.present {
                // What stays after this cycle has taken its frames is what is held at the
                // target, so a follower's frame is as old as the master's delayed one.
                let fill = fol.frames().saturating_sub(frames);
                let extra = fill.saturating_sub(RESYNC / 2 * self.target);
                if extra > 0 {
                    let extra = fill - self.target;
                    fol.fifo.drain(..extra * fol.channels);
                    fol.overrun_frames += extra as u64;
                }
                let fill = fol.frames().saturating_sub(frames);
                fol.conv.set_ratio(fol.servo.update(fill));
                let (used, n) = {
                    let (a, b) = fol.fifo.as_slices();
                    // Whole frames of the FIFO, contiguous for the converter.
                    let input: &[i32] = if b.is_empty() {
                        a
                    } else {
                        self.scratch_in.clear();
                        self.scratch_in.extend_from_slice(a);
                        self.scratch_in.extend_from_slice(b);
                        &self.scratch_in
                    };
                    fol.conv.process(input, &mut self.scratch_out)
                };
                fol.fifo.drain(..used * fol.channels);
                made = n;
                fol.underrun_frames += (frames - made) as u64;
            }
            for f in 0..frames {
                let dst = &mut out[f * total + own..f * total + own + fol.channels];
                if f < made {
                    dst.copy_from_slice(
                        &self.scratch_out[f * fol.channels..(f + 1) * fol.channels],
                    );
                } else {
                    dst.fill(0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// The ramp's slope: sample value per frame index. A ramp is what the interpolator reproduces
    /// exactly, so a difference between channels is a difference in time.
    const SLOPE: i32 = 300;

    /// Plays the same ramp on a master channel and a follower channel for `cycles` cycles of
    /// `cycle` frames, the follower's device `ppm` fast. Returns, per cycle after the first
    /// second, the time (in frames) by which the follower's output lags the master's, taken
    /// where the device reads, and the losses.
    fn play_ramps(ppm: f64, cycles: usize, cycle: usize) -> (Vec<f64>, (u64, u64)) {
        let rate = 48_000;
        let target = 1920;
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], cycle, rate, target).unwrap();
        let mut owed = 0.0f64;
        let mut lag = Vec::new();
        let mut master_at = 0usize;
        for c in 0..cycles {
            let mut mixed = Vec::new();
            for k in 0..cycle {
                let v = ((master_at + k) as i32) * SLOPE;
                mixed.extend_from_slice(&[v, v]);
            }
            let mut master_out = vec![0; cycle];
            agg.play(&mixed, &mut master_out);
            let heard = f64::from(master_out[cycle - 1]) / f64::from(SLOPE);
            master_at += cycle;
            // The master's device read the last frame of this cycle: its position is
            // `master_at - 1` frames into the ramp. The follower's device reads at its own clock.
            owed += cycle as f64 * (1.0 + ppm * 1e-6);
            let want = owed as usize;
            owed -= want as f64;
            let mut out = vec![0; want];
            agg.take(0, &mut out);
            if c > 100 && want > 0 {
                let seen = f64::from(out[want - 1]) / f64::from(SLOPE);
                // What the two devices play at the end of the cycle.
                lag.push(heard - seen);
            }
        }
        (lag, agg.losses(0))
    }

    #[test]
    fn a_follower_on_a_fast_clock_stays_aligned_with_the_master() {
        // 30 s of cycles of 10 ms. The lag is the follower's FIFO: the target fill plus the
        // converter's frame; it must neither grow nor shrink beyond the servo's band.
        for ppm in [-1000.0, -50.0, 0.0, 50.0, 1000.0] {
            let (lag, (under, over)) = play_ramps(ppm, 3000, 480);
            assert_eq!(
                (under, over),
                (0, 0),
                "{ppm} ppm: lost frames {under} {over}"
            );
            let n = lag.len();
            let late = &lag[n * 2 / 3..];
            let (lo, hi) = late
                .iter()
                .fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)));
            // Bounded: within a cycle's frames of the target, the settled band of the servo.
            assert!(hi - lo < 600.0, "{ppm} ppm: lag wanders {lo}..{hi}");
            // Aligned: the members play the same frame at the same time.
            assert!(
                lo.abs() < 100.0 && hi.abs() < 100.0,
                "{ppm} ppm: the members are {lo}..{hi} frames apart"
            );
            // Held: not a ramp.
            let mean = |s: &[f64]| s.iter().sum::<f64>() / s.len() as f64;
            let drift = (mean(&late[late.len() / 2..]) - mean(&late[..late.len() / 2])).abs();
            assert!(drift < 8.0, "{ppm} ppm: the lag drifts by {drift} frames");
        }
    }

    #[test]
    fn master_channels_pass_through_delayed_by_the_followers_fill() {
        let mut agg = Aggregate::new(Direction::Play, 2, &[2], 4, 48_000, 8).unwrap();
        let mixed = [1, 2, 10, 20, 3, 4, 30, 40, 5, 6, 50, 60, 7, 8, 70, 80];
        let mut out = [9; 8];
        agg.play(&mixed, &mut out);
        assert_eq!(out, [0; 8]);
        agg.play(&mixed, &mut out);
        assert_eq!(out, [0; 8]);
        agg.play(&mixed, &mut out);
        assert_eq!(out, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn a_follower_that_leaves_is_silence_and_does_not_disturb_the_master() {
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], 4, 48_000, 8).unwrap();
        let mixed = [1, 10, 2, 20, 3, 30, 4, 40];
        let mut m = [0; 4];
        agg.play(&mixed, &mut m);
        agg.remove(0);
        agg.play(&mixed, &mut m);
        agg.play(&mixed, &mut m);
        assert_eq!(m, [1, 2, 3, 4]);
        let mut f = [9; 6];
        assert_eq!(agg.take(0, &mut f), 0);
        assert_eq!(f, [0; 6]);
        assert_eq!(agg.losses(0).0, 0, "an absent follower is not an underrun");
        agg.restore(0);
        assert_eq!(agg.fill(0), 8);
    }

    #[test]
    fn a_follower_that_starts_first_takes_nothing_until_the_master_runs() {
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], 4, 48_000, 8).unwrap();
        for _ in 0..10 {
            let mut f = [9; 4];
            assert_eq!(agg.take(0, &mut f), 0);
            assert_eq!(f, [0; 4]);
        }
        assert_eq!(agg.fill(0), 8);
        assert_eq!(agg.losses(0), (0, 0));
    }

    #[test]
    fn a_master_that_starts_with_a_burst_leaves_the_follower_at_its_target() {
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], 4, 48_000, 16).unwrap();
        let mixed = [1, 10, 2, 20, 3, 30, 4, 40];
        let mut m = [0; 4];
        for _ in 0..4 {
            agg.play(&mixed, &mut m);
        }
        assert_eq!(agg.fill(0), 16 + 4, "the target and one cycle");
    }

    #[test]
    fn a_follower_at_another_rate_holds_its_fill() {
        // A 44.1 kHz follower under a 48 kHz master.
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], 480, 48_000, 1920).unwrap();
        agg.set_nominal(0, (48_000u64 << 32) / 44_100);
        let mixed = vec![1 << 20; 960];
        let mut owed = 0.0f64;
        for _ in 0..3000 {
            let mut m = vec![0; 480];
            agg.play(&mixed, &mut m);
            owed += 441.0 * (1.0 + 200e-6);
            let want = owed as usize;
            owed -= want as f64;
            agg.take(0, &mut vec![0; want]);
        }
        assert_eq!(agg.losses(0), (0, 0));
        assert!((1800..2100).contains(&agg.fill(0)), "fill {}", agg.fill(0));
    }

    /// The drivers move in bursts of their own sizes (192 frames at a time against 353), and the
    /// follower's clock is off: the members' offset settles within a few seconds and then stays.
    #[test]
    fn bursts_of_different_sizes_settle_quickly_and_stay() {
        let mut agg = Aggregate::new(Direction::Play, 1, &[1], 480, 48_000, 1920).unwrap();
        let (mut owed, mut took) = (0.0f64, 0usize);
        let mut fills = Vec::new();
        for _ in 0..15_000 {
            let mut m = vec![0; 192];
            agg.play(&vec![1 << 20; 384], &mut m);
            owed += 192.0 * (1.0 + 300e-6);
            while owed as usize >= took + 353 {
                agg.take(0, &mut vec![0; 353]);
                took += 353;
            }
            fills.push(agg.fill(0) as f64);
        }
        // A minute of 4 ms cycles: compare five-second means after the first ten seconds.
        let means: Vec<f64> = fills[2500..]
            .chunks(1250)
            .map(|s| s.iter().sum::<f64>() / s.len() as f64)
            .collect();
        let (lo, hi) = means
            .iter()
            .fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        assert!(
            (hi - 1920.0).abs() < 5.0 && (lo - 1920.0).abs() < 5.0,
            "the offset is not held at the target: {lo}..{hi}: {means:?}"
        );
        assert_eq!(agg.losses(0), (0, 0));
    }

    #[test]
    fn capture_brings_a_follower_to_the_masters_clock() {
        let rate = 48_000;
        let cycle = 480;
        let mut agg = Aggregate::new(Direction::Capture, 1, &[1], cycle, rate, 1920).unwrap();
        // The follower's device runs 500 ppm fast and delivers a ramp of its own frame index.
        let ppm = 500.0;
        let mut owed = 0.0f64;
        let mut dev_at = 0usize;
        let (mut last, mut worst_step) = (0i32, 0i32);
        for c in 0..3000 {
            owed += cycle as f64 * (1.0 + ppm * 1e-6);
            let n = owed as usize;
            owed -= n as f64;
            let frames: Vec<i32> = (dev_at..dev_at + n).map(|k| (k as i32) * SLOPE).collect();
            dev_at += n;
            agg.give(0, &frames);
            let master = vec![0; cycle];
            let mut out = vec![0; cycle * 2];
            agg.capture(&master, &mut out);
            if c > 1500 {
                for f in 0..cycle {
                    let v = out[f * 2 + 1];
                    if c > 1500 + 1 || f > 0 {
                        worst_step = worst_step.max((v - last).abs());
                    }
                    last = v;
                }
            }
        }
        // A ramp read at the master's clock steps by `SLOPE * ratio` per frame: always within a
        // thousandth of `SLOPE`, never a jump from a lost or repeated frame.
        assert!(
            worst_step < SLOPE + SLOPE / 100 + 1,
            "a step of {worst_step} against {SLOPE}"
        );
        assert_eq!(agg.losses(0), (0, 0));
    }
}
