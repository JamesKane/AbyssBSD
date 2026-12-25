// SPDX-License-Identifier: BSD-2-Clause
//! The asynchronous rate converter (docs/devices/audio.md §4.5): a converter whose ratio changes while it
//! runs, and the servo that sets it.
//!
//! Two devices that both say 48000 Hz do not run at the same rate: their crystals differ by tens
//! to hundreds of parts per million, and a USB device's clock is a third. Where one device's
//! samples feed another's (an aggregate's members, a stream rerouted between devices, a USB
//! headset on its own clock) the stage between them has to make up the difference, or the ring
//! between them slowly fills or empties and a sample is dropped or repeated, audibly, every few
//! seconds.
//!
//! [`AsyncResampler`] interpolates between input frames (four-point Catmull-Rom, so the error
//! at audio frequencies is far below what [`crate::rate::Quality::Linear`] leaves) at a position
//! that advances by a ratio the caller sets before each call. [`Servo`] turns the fill of the ring
//! after the converter into that ratio: a slow proportional and integral trim, limited to a few
//! thousand parts per million and in how fast it moves, so the pitch never steps.
//!
//! The arithmetic is all integer: no floating point in the kernel, and the same output on every
//! machine.

use crate::MAX_CHANNELS;
use alloc::vec;
use alloc::vec::Vec;

/// One input frame per output frame, in the converter's Q32 ratios.
pub const UNITY: u64 = 1 << 32;

/// The widest ratio accepted, as a factor each way: input frames consumed per output frame is
/// held in `UNITY / 2 ..= UNITY * 2`.
const RATIO_MIN: u64 = UNITY / 2;
const RATIO_MAX: u64 = UNITY * 2;

/// Frames of delay the converter adds: at ratio one, output frame `k` is input frame `k - 1`.
pub const DELAY_FRAMES: usize = 1;

/// A streaming converter with a ratio that can change between (and within) calls.
#[derive(Clone, Debug)]
pub struct AsyncResampler {
    channels: usize,
    /// Input frames consumed per output frame, Q32.
    step: u64,
    /// The next output frame's position past the window's second frame, Q32; at `UNITY` or more
    /// the window must take an input frame first.
    pos: u64,
    /// The last four input frames, oldest first.
    window: Vec<i32>,
}

/// The Catmull-Rom spline through `y1` and `y2`, at `x` (Q16, below 1.0) between them.
fn spline(y0: i32, y1: i32, y2: i32, y3: i32, x: i64) -> i32 {
    let (y0, y1, y2, y3) = (i64::from(y0), i64::from(y1), i64::from(y2), i64::from(y3));
    let a = 3 * (y1 - y2) + y3 - y0;
    let b = 2 * y0 - 5 * y1 + 4 * y2 - y3 + ((a * x) >> 16);
    let c = (y2 - y0) + ((b * x) >> 16);
    let y = y1 + ((c * x) >> 17);
    y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

impl AsyncResampler {
    /// A converter for `channels` (1..=8) channels, at ratio 1. `None` for another channel
    /// count. All allocation happens here.
    #[must_use]
    pub fn new(channels: u8) -> Option<Self> {
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return None;
        }
        let channels = usize::from(channels);
        Some(Self {
            channels,
            step: UNITY,
            pos: 2 * UNITY,
            window: vec![0; 4 * channels],
        })
    }

    /// Sets the ratio: input frames consumed per output frame, Q32 (`UNITY` for equal rates;
    /// above it the converter consumes faster than it produces). Held within a factor of two of
    /// `UNITY`.
    pub fn set_ratio(&mut self, step: u64) {
        self.step = step.clamp(RATIO_MIN, RATIO_MAX);
    }

    /// The ratio now.
    #[must_use]
    pub fn ratio(&self) -> u64 {
        self.step
    }

    /// An upper bound on the frames [`process`](Self::process) can make from `in_frames` more
    /// input at the present ratio.
    #[must_use]
    pub fn output_frames_for(&self, in_frames: usize) -> usize {
        let room = u128::from(in_frames as u64) * u128::from(UNITY) + u128::from(UNITY);
        usize::try_from(room / u128::from(self.step) + 1).unwrap_or(usize::MAX)
    }

    /// Converts whole frames from `input` into `output`, stopping when either runs out. Returns
    /// `(input frames consumed, output frames produced)`. Input is taken only as far as needed.
    pub fn process(&mut self, input: &[i32], output: &mut [i32]) -> (usize, usize) {
        let ch = self.channels;
        let in_frames = input.len() / ch;
        let out_frames = output.len() / ch;
        let (mut used, mut made) = (0usize, 0usize);
        while made < out_frames {
            if self.pos >= UNITY {
                if used == in_frames {
                    break;
                }
                self.window.copy_within(ch.., 0);
                let at = 3 * ch;
                self.window[at..at + ch].copy_from_slice(&input[used * ch..(used + 1) * ch]);
                used += 1;
                self.pos -= UNITY;
                continue;
            }
            let x = (self.pos >> 16) as i64;
            for c in 0..ch {
                output[made * ch + c] = spline(
                    self.window[c],
                    self.window[ch + c],
                    self.window[2 * ch + c],
                    self.window[3 * ch + c],
                    x,
                );
            }
            made += 1;
            self.pos += self.step;
        }
        (used, made)
    }
}

/// Parts per million, in Q8, so the servo's slow steps are not lost to rounding.
const PPM: i64 = 256;

/// The servo that holds the ring after a converter near a target fill by trimming the ratio.
///
/// Call [`update`](Self::update) once per cycle with the fill (frames) of the ring the converter
/// writes, and set the converter's ratio to what it returns. A fill above the target means the
/// converter produces more than the device drains: the ratio rises (more input per output frame,
/// so fewer output frames). The trim has a proportional part, which reacts to the error now, and
/// an integral part, which learns the standing clock difference; the integral is what makes the
/// fill settle at the target instead of beside it.
#[derive(Clone, Debug)]
pub struct Servo {
    /// The ratio with no trim, Q32.
    nominal: u64,
    /// The fill to hold, frames.
    target: i64,
    /// The fill smoothed over the last few dozen updates, Q8 frames. The two sides move in
    /// bursts of different sizes, so a single reading swings by hundreds of frames; a loop fed
    /// those keeps its trim on the slew limit, where the integral cannot learn.
    smooth: i64,
    /// The learned standing trim, Q8 parts per million.
    integral: i64,
    /// The trim given last, Q8 parts per million.
    last: i64,
    /// Proportional gain: Q8 parts per million of trim per frame of error.
    kp: i64,
    /// Integral gain: Q8 parts per million learned per frame of error per update.
    ki: i64,
}

/// The trim's limit, parts per million either way. Crystals are within 100 of nominal; a USB
/// device's own clock is within a few hundred.
const LIMIT_PPM: i64 = 3000;
/// The most the trim may move per update, Q8 parts per million: the pitch moves in steps no
/// audible, however far off the fill is.
const SLEW: i64 = 20 * PPM;
/// The fill's smoothing: each update takes one part in `1 << SMOOTH_SHIFT` of the new reading.
/// Far quicker than the loop (a few tenths of a second against its seconds).
const SMOOTH_SHIFT: u32 = 5;
/// The loop's natural frequency, in thousandths of a radian per second: a response of about ten
/// seconds, critically damped. Slow enough that the ratio never wobbles audibly, fast enough to
/// follow a clock that warms up.
const NATURAL_MILLI_RAD: i64 = 500;

impl Servo {
    /// A servo around `nominal` (Q32; `UNITY` for two nominally equal rates), holding `target`
    /// frames in the ring, updated once per `cycle` frames at `rate` frames per second.
    ///
    /// The ring's fill moves by `cycle` times the trim's error per update, so the loop is a
    /// double integrator with a proportional-integral controller: its gains follow from the
    /// natural frequency `w` (per update, `w = NATURAL * cycle / rate`) and the update's gain `g`
    /// (`cycle` per million): `kp = 2 w / g` and `ki = w * w / g`, which is critical damping.
    #[must_use]
    pub fn new(nominal: u64, target: usize, cycle: usize, rate: u32) -> Self {
        let cycle = i128::try_from(cycle.max(1)).unwrap_or(1);
        let rate = i128::from(rate.max(1));
        let ppm = i128::from(PPM);
        let natural = i128::from(NATURAL_MILLI_RAD);
        // `w = natural * cycle / (1000 * rate)` and `g = cycle / 1e6`, so `kp = 2 w / g` is
        // `2 * natural * 1e6 / (1000 * rate)` parts per million per frame, here in Q8.
        let kp = ppm * 2 * natural * 1_000_000 / (1000 * rate);
        // `ki = w * w / g` is `natural^2 * cycle / (1e6 * rate^2)` of the same, in Q8.
        let ki = ppm * natural * natural * cycle * 1_000_000 / (1_000_000 * rate * rate);
        Self {
            nominal: nominal.clamp(RATIO_MIN, RATIO_MAX),
            target: i64::try_from(target).unwrap_or(i64::MAX),
            smooth: i64::try_from(target)
                .unwrap_or(i64::MAX)
                .saturating_mul(PPM),
            integral: 0,
            last: 0,
            kp: i64::try_from(kp).unwrap_or(i64::MAX),
            ki: i64::try_from(ki).unwrap_or(i64::MAX),
        }
    }

    /// Takes the ring's fill after a cycle; returns the ratio for the next one.
    pub fn update(&mut self, fill: usize) -> u64 {
        let fill = i64::try_from(fill).unwrap_or(i64::MAX).saturating_mul(PPM);
        self.smooth += (fill - self.smooth) >> SMOOTH_SHIFT;
        let err = self.smooth / PPM - self.target;
        let limit = LIMIT_PPM * PPM;
        let want = (self.kp * err + self.integral).clamp(-limit, limit);
        let trim = want.clamp(self.last - SLEW, self.last + SLEW);
        // Anti-windup: the integral learns only while the trim is free to follow it. Held
        // against a limit or the slew rate, it would pile up and overshoot when released.
        if trim == want {
            self.integral = (self.integral + self.ki * err).clamp(-limit, limit);
        }
        self.last = trim;
        // `nominal * (1 + trim / 1e6)`, with the trim in Q8 parts per million.
        let delta = i128::from(self.nominal) * i128::from(trim) / (1_000_000 * i128::from(PPM));
        u64::try_from(i128::from(self.nominal) + delta)
            .unwrap_or(self.nominal)
            .clamp(RATIO_MIN, RATIO_MAX)
    }

    /// The trim now, in parts per million (for the clock page and for tests).
    #[must_use]
    pub fn trim_ppm(&self) -> i32 {
        i32::try_from(self.last / PPM).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::VecDeque;

    const AMP: f64 = 1_000_000_000.0;

    fn sine(freq: f64, rate: f64, from: usize, frames: usize) -> Vec<i32> {
        (from..from + frames)
            .map(|k| (AMP * (core::f64::consts::TAU * freq * k as f64 / rate).sin()) as i32)
            .collect()
    }

    #[test]
    fn ratio_one_is_the_input_one_frame_late() {
        let x = sine(1000.0, 48000.0, 0, 4000);
        let mut r = AsyncResampler::new(1).unwrap();
        let mut y = vec![0; 4000];
        let (used, made) = r.process(&x, &mut y);
        assert_eq!((used, made), (4000, 3999));
        // The first frame is the converter's empty window; after that, exact.
        assert_eq!(y[0], 0);
        assert_eq!(&y[DELAY_FRAMES..made], &x[..made - DELAY_FRAMES]);
    }

    #[test]
    fn splitting_the_input_changes_nothing() {
        let x = sine(440.0, 48000.0, 0, 6000);
        let mut whole = AsyncResampler::new(1).unwrap();
        whole.set_ratio(UNITY + UNITY / 1000);
        let mut a = vec![0; 7000];
        let (_, na) = whole.process(&x, &mut a);
        let mut parts = AsyncResampler::new(1).unwrap();
        parts.set_ratio(UNITY + UNITY / 1000);
        let mut b = Vec::new();
        for chunk in x.chunks(37) {
            let mut o = vec![0; 100];
            let (_, n) = parts.process(chunk, &mut o);
            b.extend_from_slice(&o[..n]);
        }
        assert_eq!(&a[..na], &b[..]);
    }

    /// Fits a sine of `freq` (in cycles per output frame) by least squares to the middle of `x`;
    /// returns the amplitude and the residual rms.
    fn fit(x: &[i32], cycles: f64) -> (f64, f64) {
        let x = &x[200..x.len() - 200];
        let (mut ss, mut cc, mut sc, mut sx, mut cx) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let w = core::f64::consts::TAU * cycles;
        for (k, &v) in x.iter().enumerate() {
            let (s, c) = (w * k as f64).sin_cos();
            let v = f64::from(v);
            ss += s * s;
            cc += c * c;
            sc += s * c;
            sx += s * v;
            cx += c * v;
        }
        let det = ss * cc - sc * sc;
        let a = (sx * cc - cx * sc) / det;
        let b = (cx * ss - sx * sc) / det;
        let mut e = 0.0;
        for (k, &v) in x.iter().enumerate() {
            let (s, c) = (w * k as f64).sin_cos();
            let d = f64::from(v) - (a * s + b * c);
            e += d * d;
        }
        (a.hypot(b), (e / x.len() as f64).sqrt())
    }

    #[test]
    fn a_tone_converted_at_a_nearby_ratio_stays_clean() {
        // 1 kHz in at 48000 Hz, read 0.5 % faster: the tone comes out at 1005 Hz. The residual
        // after the best-fit sine is the converter's distortion: under -90 dB.
        let step = UNITY + UNITY / 200;
        let x = sine(1000.0, 48000.0, 0, 20000);
        let mut r = AsyncResampler::new(1).unwrap();
        r.set_ratio(step);
        let mut y = vec![0; 20000];
        let (_, n) = r.process(&x, &mut y);
        let cycles = (1000.0 / 48000.0) * (step as f64 / UNITY as f64);
        let (amp, rms) = fit(&y[..n], cycles);
        assert!((amp / AMP - 1.0).abs() < 0.001, "amplitude {}", amp / AMP);
        assert!(rms / AMP < 3.0e-5, "residual {}", rms / AMP);
    }

    #[test]
    fn channels_are_independent() {
        let l = sine(300.0, 48000.0, 0, 3000);
        let rr = sine(700.0, 48000.0, 0, 3000);
        let both: Vec<i32> = l.iter().zip(&rr).flat_map(|(&a, &b)| [a, b]).collect();
        let mut two = AsyncResampler::new(2).unwrap();
        two.set_ratio(UNITY - UNITY / 500);
        let mut out = vec![0; 6400];
        let (_, n) = two.process(&both, &mut out);
        let mut one = AsyncResampler::new(1).unwrap();
        one.set_ratio(UNITY - UNITY / 500);
        let mut o = vec![0; 3200];
        let (_, m) = one.process(&l, &mut o);
        assert_eq!(n, m);
        let left: Vec<i32> = out[..n * 2].chunks(2).map(|f| f[0]).collect();
        assert_eq!(&left[..], &o[..m]);
    }

    /// A device that drains `frames` frames per cycle at a clock off by `ppm`, fed by a converter
    /// from a source whose cycle is `cycle` frames at the master's rate. Runs `cycles` cycles
    /// and reports the settled fill range, the largest step between successive output samples of
    /// a slow sine (a dropped or repeated frame shows as a jump), and the final trim.
    fn run(ppm: f64, cycles: usize, cycle: usize, target: usize) -> (usize, usize, f64, i32) {
        let mut conv = AsyncResampler::new(1).unwrap();
        let mut servo = Servo::new(UNITY, target, cycle, 48_000);
        let mut ring: VecDeque<i32> = VecDeque::new();
        // The ring starts at the target: what a device starts with once primed.
        ring.extend(core::iter::repeat_n(0, target));
        let mut owed = 0.0f64;
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        let mut max_step = 0.0f64;
        let mut last = 0i32;
        let mut played = 0usize;
        let mut sent = 0usize;
        for cyc in 0..cycles {
            let input = sine(100.0, 48000.0, sent, cycle);
            sent += cycle;
            let mut out = vec![0; conv.output_frames_for(cycle)];
            conv.set_ratio(servo.update(ring.len()));
            let (used, made) = conv.process(&input, &mut out);
            assert_eq!(used, cycle);
            ring.extend(&out[..made]);
            // The device takes its share: `cycle` frames of its clock, which runs `ppm` fast.
            owed += cycle as f64 * (1.0 + ppm * 1e-6);
            while owed >= 1.0 {
                owed -= 1.0;
                let v = ring.pop_front().unwrap_or(last);
                if played > 2000 {
                    max_step = max_step.max(f64::from(v.wrapping_sub(last)).abs());
                }
                last = v;
                played += 1;
            }
            if cyc > cycles / 2 {
                lo = lo.min(ring.len());
                hi = hi.max(ring.len());
            }
        }
        (lo, hi, max_step, servo.trim_ppm())
    }

    #[test]
    fn the_servo_holds_the_fill_against_a_drifting_clock() {
        // A 10 ms cycle, a 40 ms target, two minutes of simulated time.
        for ppm in [-1000.0, -100.0, -20.0, 0.0, 20.0, 100.0, 1000.0] {
            let (lo, hi, max_step, trim) = run(ppm, 12_000, 480, 1920);
            // Settled: the fill stays within a few frames of the target, never empties or grows.
            assert!(
                lo + 24 > 1920 && hi < 1920 + 24,
                "{ppm} ppm: fill {lo}..{hi}"
            );
            // No frame lost or repeated: a 100 Hz sine at this amplitude moves at most
            // 2*pi*100/48000 of full scale per frame (about 1.3 %), plus the interpolation's.
            let bound = AMP * core::f64::consts::TAU * 100.0 / 48000.0 * 1.2;
            assert!(max_step < bound, "{ppm} ppm: a step of {max_step}");
            // The servo learned the standing difference, with the opposite sign: a fast device
            // drains faster, so the converter must produce more (ratio below one).
            assert!(
                (f64::from(trim) + ppm).abs() < 30.0,
                "{ppm} ppm: the trim is {trim}"
            );
        }
    }
}
