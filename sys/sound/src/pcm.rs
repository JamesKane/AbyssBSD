// SPDX-License-Identifier: BSD-2-Clause
//! A sound device (FreeBSD's `pcmN`): its mixer, its open channels, and the cycle that moves
//! samples between them and the hardware.
//!
//! The engine never sleeps and never allocates in [`Pcm::cycle`]; everything it needs is made when
//! a channel is opened or configured. A driver calls [`Pcm::cycle`] once per hardware period,
//! from a thread. Behavior reference: sys/dev/sound/pcm/{sound.c,channel.c,dsp.c}.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use pcm::format::{Format, SampleFormat, decode, encode};
use pcm::volume::Gain;
use sync::SpinLock;

use crate::aggregate::Link;
use crate::dsp::{Dir, Dsp};
use crate::mixer::{Mixer, MixerSpec};
use crate::native::{Kind, Stream};
use crate::ring::{Memory, VecMemory};

/// What a driver offers.
#[derive(Clone, Copy, Debug)]
pub struct HwSpec {
    pub min_rate: u32,
    pub max_rate: u32,
    /// The formats the hardware takes, as `AFMT_*` bits.
    pub formats: u32,
    pub min_channels: u8,
    pub max_channels: u8,
}

/// A device's description.
pub struct PcmConfig {
    pub unit: u32,
    /// `device_get_desc`.
    pub desc: String,
    /// What `sndstat` says after the description (`on nexus0`).
    pub status: String,
    /// Its hardware channels for playing and for recording (`playcount`, `reccount`); 0 for a
    /// direction it does not have.
    pub play: u8,
    pub rec: u8,
    pub hw: HwSpec,
    pub mixer: MixerSpec,
    /// The format and rate the device mixes in (`vchanformat`, `vchanrate`).
    pub mix_format: Format,
    pub mix_rate: u32,
    /// The name `/dev/dsp.<alias>` links to the device by.
    pub alias: Option<String>,
    /// The hardware buffer's size and block size in bytes, as `sndstat` reports them.
    pub hw_buffer: (u32, u32),
    /// `dev.pcm.N.buffersize`.
    pub buffer_size: u32,
    /// What the attach line says after the description (`at nid 3 and 5 on hdaa0`), if more than
    /// the bus says.
    pub attach_info: String,
}

/// Tells whoever waits on a channel that it changed (a thread asleep in `read`, `poll`, `kqueue`).
pub trait Waker: Send + Sync {
    fn wake(&self);
}

/// Tells the driver that a mixer control changed, so it can set the hardware's amplifiers and
/// selectors (`mixer_set`, `mixer_setrecsrc` of FreeBSD's `MIXER_DECLARE`).
pub trait MixerHook: Send + Sync {
    /// Control `dev` is now at `left`, `right` percent.
    fn level(&self, dev: usize, left: u8, right: u8);
    /// The muted controls are now `mask`.
    fn mute(&self, mask: u32);
    /// The recording sources are now `mask`.
    fn recsrc(&self, mask: u32);
}

/// The most frames one [`Pcm::cycle`] call takes.
pub const MAX_CYCLE_FRAMES: usize = 8192;
/// The largest a channel's buffer grows (`SND_MAXBUFSIZE`'s mapped half).
pub const MAX_BUFFER: usize = 131_072;

/// How many passes the hardware may have nothing for a channel before a program hears of it: about
/// 100 ms, as what is missing may be another device's that was just closed.
pub const REFUSED_PASSES: u32 = 25;

/// Makes the memory a channel buffer lives in.
pub type MemoryFactory = dyn Fn(usize) -> Arc<dyn Memory> + Send + Sync;

opaque_debug!(Pcm, PcmConfig);

/// One sound device.
pub struct Pcm {
    pub(crate) cfg: PcmConfig,
    pub(crate) mixer: SpinLock<Mixer>,
    /// The `pcm` mixer control's gain, in `Gain` units, which the cycle reads.
    pcm_gain: AtomicU32,
    dsps: SpinLock<Vec<Arc<Dsp>>>,
    /// The native face's streams running on this device.
    natives: SpinLock<Vec<Arc<Stream>>>,
    scratch: SpinLock<Scratch>,
    factory: Arc<MemoryFactory>,
    /// Settings in the `dev.pcm.N` tree.
    pub settings: SpinLock<Settings>,
    /// The driver's say in mixer changes.
    hook: SpinLock<Option<Arc<dyn MixerHook>>>,
    /// How long after the cycle makes a frame the device plays it, in microseconds: what the
    /// driver keeps queued ahead of the hardware. An aggregate lines its members up by it.
    latency_us: AtomicU32,
    /// The aggregate this device is in, or is.
    link: SpinLock<Option<Link>>,
    /// How many passes in a row the hardware had nothing for each [`Dir`] ([`Self::refuse`]).
    refused: [AtomicU32; 2],
}

/// `dev.pcm.N.*` and the `hw.snd` values the engine uses.
#[derive(Clone, Debug)]
pub struct Settings {
    pub bitperfect: bool,
    pub play_vchans: u32,
    pub rec_vchans: u32,
    /// `hw.snd.latency`.
    pub latency: u8,
    /// `hw.snd.latency_profile`.
    pub latency_profile: u8,
    /// `dev.pcm.N.eq_preamp`, in decibels ([`crate::mixer::parse_preamp`]).
    pub eq_preamp: i8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bitperfect: false,
            play_vchans: 1,
            rec_vchans: 1,
            latency: 2,
            latency_profile: 1,
            eq_preamp: 0,
        }
    }
}

/// Buffers the cycle works in, sized once.
struct Scratch {
    mixed: Vec<i32>,
    bytes: Vec<u8>,
    /// The channels the cycle works on, copied from the list so the list's lock is let go.
    active: Vec<Arc<Dsp>>,
    active_native: Vec<Arc<Stream>>,
}

impl Pcm {
    /// A device with no channels open.
    #[must_use]
    pub fn new(cfg: PcmConfig) -> Arc<Self> {
        Self::with_memory(cfg, Arc::new(|n| VecMemory::new(n) as Arc<dyn Memory>))
    }

    /// A device whose channel buffers `factory` makes.
    #[must_use]
    pub fn with_memory(cfg: PcmConfig, factory: Arc<MemoryFactory>) -> Arc<Self> {
        let ch = usize::from(cfg.mix_format.channels);
        let fb = cfg.mix_format.frame_bytes();
        let mixer = Mixer::new(cfg.mixer);
        let start = mixer.pcm_level();
        Arc::new(Self {
            mixer: SpinLock::new(mixer),
            pcm_gain: AtomicU32::new(Gain::from_percent(start.left.max(start.right)).q16()),
            dsps: SpinLock::new(Vec::new()),
            natives: SpinLock::new(Vec::new()),
            scratch: SpinLock::new(Scratch {
                mixed: alloc::vec![0; MAX_CYCLE_FRAMES * ch],
                bytes: alloc::vec![0; MAX_CYCLE_FRAMES * fb],
                active: Vec::new(),
                active_native: Vec::new(),
            }),
            factory,
            settings: SpinLock::new(Settings::default()),
            hook: SpinLock::new(None),
            latency_us: AtomicU32::new(0),
            link: SpinLock::new(None),
            refused: [const { AtomicU32::new(0) }; 2],
            cfg,
        })
    }

    /// Sets the controls' starting levels, `(control, left, right)` each, as a driver's mixer
    /// initialisation does; controls the device lacks are skipped.
    pub fn set_levels(&self, levels: &[(usize, u8, u8)]) {
        use crate::mixer::Level;
        let mut m = self.mixer.lock();
        for &(dev, left, right) in levels {
            let _ = m.set(dev, Level { left, right });
        }
        m.modify_counter = 0;
        drop(m);
        self.refresh_gain();
    }

    /// The driver chose the recording source (jack sensing), as `mixer_setrecsrc` does for a
    /// program: what `/dev/mixer` shows follows. The hook is not told, the driver knows.
    pub fn set_recsrc_by_driver(&self, mask: u32) {
        self.mixer.lock().set_recsrc(mask);
    }

    /// The level of control `dev`, `(left, right)`, if the device has it.
    #[must_use]
    pub fn level(&self, dev: usize) -> Option<(u8, u8)> {
        self.mixer.lock().get(dev).ok().map(|l| (l.left, l.right))
    }

    /// Lets `hook` see mixer changes.
    pub fn set_mixer_hook(&self, hook: Arc<dyn MixerHook>) {
        *self.hook.lock() = Some(hook);
    }

    pub(crate) fn mixer_hook(&self) -> Option<Arc<dyn MixerHook>> {
        self.hook.lock().clone()
    }

    /// The device's description.
    #[must_use]
    pub fn config(&self) -> &PcmConfig {
        &self.cfg
    }

    /// `pcmN`.
    #[must_use]
    pub fn nameunit(&self) -> String {
        alloc::format!("pcm{}", self.cfg.unit)
    }

    /// The driver says how far ahead of its hardware it keeps playback: `frames` frames at the
    /// device's rate. Before the device is added.
    pub fn set_output_latency(&self, frames: u32) {
        let us = u64::from(frames) * 1_000_000 / u64::from(self.cfg.mix_rate.max(1));
        self.latency_us
            .store(u32::try_from(us).unwrap_or(0), Ordering::Relaxed);
    }

    /// What [`Self::set_output_latency`] said, in microseconds.
    #[must_use]
    pub fn output_latency_us(&self) -> u32 {
        self.latency_us.load(Ordering::Relaxed)
    }

    pub(crate) fn link(&self) -> Option<Link> {
        self.link.lock().clone()
    }

    pub(crate) fn set_link(&self, link: Option<Link>) {
        *self.link.lock() = link;
    }

    pub(crate) fn memory_factory(&self) -> Arc<MemoryFactory> {
        Arc::clone(&self.factory)
    }

    pub(crate) fn alloc_memory(&self, len: usize) -> Arc<dyn Memory> {
        (self.factory)(len)
    }

    /// Recomputes the gain the cycle applies for the `pcm` control (after a level or a mute
    /// changed).
    pub(crate) fn refresh_gain(&self) {
        let l = self.mixer.lock().pcm_level();
        let g = Gain::from_percent(l.left.max(l.right));
        self.pcm_gain.store(g.q16(), Ordering::Relaxed);
    }

    /// Opens a channel set for the directions asked.
    #[must_use]
    pub fn open(self: &Arc<Self>, read: bool, write: bool, waker: Arc<dyn Waker>) -> Arc<Dsp> {
        if let Some(Link::Virtual(g)) = self.link()
            && !self.busy()
        {
            g.reset();
        }
        // It may have the luck the ones before had not; the driver says so if not.
        for passes in &self.refused {
            passes.store(0, Ordering::Release);
        }
        let d = Dsp::new(Arc::clone(self), read, write, waker);
        // The cycle copies the list into `active` without allocating: room first.
        let mut sc = self.scratch.lock();
        let mut list = self.dsps.lock();
        list.push(Arc::clone(&d));
        let need = list.len();
        drop(list);
        sc.active.reserve(need);
        d
    }

    /// The driver says at each of its passes whether a direction that is wanted has no hardware
    /// to run on. After [`REFUSED_PASSES`] in a row, counted anew from each open, `read` or
    /// `write` fails with `EBUSY`, as it does when FreeBSD's `chn_start` fails, and nobody waits
    /// for what was written to play. True for the pass that made it so.
    pub fn refuse(&self, dir: Dir, refused: bool) -> bool {
        let passes = &self.refused[dir as usize];
        if !refused {
            passes.store(0, Ordering::Release);
            return false;
        }
        let was = passes.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < REFUSED_PASSES).then_some(n + 1)
        });
        let now = was == Ok(REFUSED_PASSES - 1);
        if now {
            for d in self.channels() {
                d.wake();
            }
        }
        now
    }

    /// Whether the hardware has nothing for a direction ([`Self::refuse`]).
    pub(crate) fn refused(&self, dir: Dir) -> bool {
        self.refused[dir as usize].load(Ordering::Acquire) >= REFUSED_PASSES
    }

    pub(crate) fn forget(&self, d: &Arc<Dsp>) {
        // Not while a cycle works on the list's copy: `scratch` first, as `open` does.
        let _sc = self.scratch.lock();
        self.dsps.lock().retain(|x| !Arc::ptr_eq(x, d));
    }

    /// Channels open now: `(playing or recording ones)`, for `sndstat`.
    #[must_use]
    pub fn channels(&self) -> Vec<Arc<Dsp>> {
        self.dsps.lock().clone()
    }

    /// Whether any channel is open or any native stream is on the device.
    #[must_use]
    pub fn busy(&self) -> bool {
        !self.dsps.lock().is_empty() || !self.natives.lock().is_empty()
    }

    /// Which directions the hardware has to run: `(capture, playback)`, counting the open
    /// channels and the running native streams.
    #[must_use]
    pub fn wants(&self) -> (bool, bool) {
        let (mut rec, mut play) = (false, false);
        // A member runs whenever its aggregate is in use.
        if let Some(Link::Member(g, _)) = self.link()
            && let Some(d) = g.device()
        {
            (rec, play) = d.wants();
            play |= g.draining();
        }
        for d in self.dsps.lock().iter() {
            let (r, p) = d.open_for();
            rec |= r;
            play |= p;
        }
        for n in self.natives.lock().iter() {
            let (r, p) = n.wants_hardware();
            rec |= r;
            play |= p;
        }
        (rec, play)
    }

    /// Puts native streams on the device's cycle, all before the next one.
    pub(crate) fn attach_natives(&self, add: &[Arc<Stream>]) {
        // The cycle copies the list without allocating: room first, as `open` does.
        let mut sc = self.scratch.lock();
        let mut list = self.natives.lock();
        list.extend(add.iter().cloned());
        let need = list.len();
        drop(list);
        sc.active_native.reserve(need);
    }

    /// Wakes whoever waits on any open channel: the device is going away, and they are to find
    /// that out.
    pub(crate) fn wake_all_channels(&self) {
        let list: Vec<Arc<Dsp>> = self.dsps.lock().clone();
        for d in list {
            d.wake();
        }
    }

    /// Takes native streams off the device's cycle, all between two cycles.
    pub(crate) fn detach_natives(&self, rm: &[Arc<Stream>]) {
        let _sc = self.scratch.lock();
        self.natives
            .lock()
            .retain(|x| !rm.iter().any(|r| Arc::ptr_eq(x, r)));
    }

    /// One hardware period of `frames` frames: every running playback channel contributes into the
    /// mix, which goes to `out` (the device's mix format, as 32-bit samples) for the driver to
    /// write to the hardware; every running capture channel takes `input` (the hardware's frames
    /// in the mix format, or silence). Returns how many frames were made, which is `frames` limited
    /// to [`MAX_CYCLE_FRAMES`].
    pub fn cycle(&self, frames: usize, out: &mut [i32], input: Option<&[i32]>) -> usize {
        self.run(frames, Some(out), Some(input))
    }

    /// The playing half of [`Self::cycle`]: for hardware whose two directions run on their own
    /// clocks. Capture channels are left alone.
    pub fn cycle_play(&self, frames: usize, out: &mut [i32]) -> usize {
        self.run(frames, Some(out), None)
    }

    /// The recording half of [`Self::cycle`]: `input` is the hardware's frames in the mix format
    /// (`None` is silence). Playback channels are left alone.
    pub fn cycle_rec(&self, frames: usize, input: Option<&[i32]>) -> usize {
        self.run(frames, None, Some(input))
    }

    fn run(&self, frames: usize, out: Option<&mut [i32]>, input: Option<Option<&[i32]>>) -> usize {
        let ch = usize::from(self.cfg.mix_format.channels);
        let has_out = out.is_some();
        let mut none: [i32; 0] = [];
        let out_len = out.as_ref().map_or(usize::MAX, |o| o.len());
        let in_len = input.flatten().map_or(usize::MAX, |i| i.len());
        let frames = frames
            .min(MAX_CYCLE_FRAMES)
            .min(out_len / ch.max(1))
            .min(in_len / ch.max(1));
        let out: &mut [i32] = match out {
            Some(o) => {
                o[..frames * ch].fill(0);
                o
            }
            None => &mut none,
        };
        let gain = Gain::from_q16(self.pcm_gain.load(Ordering::Relaxed));
        let mut sc = self.scratch.lock();
        let Scratch {
            mixed,
            bytes,
            active,
            active_native,
        } = &mut *sc;
        active.clear();
        {
            let list = self.dsps.lock();
            // `open` reserved room for every channel in the list.
            active.extend(list.iter().cloned());
        }
        active_native.clear();
        {
            let list = self.natives.lock();
            active_native.extend(list.iter().cloned());
        }
        for d in active.iter() {
            if has_out {
                d.pull(frames, gain, &self.cfg, mixed, bytes, out);
            }
            if let Some(i) = input {
                d.push(frames, &self.cfg, i, mixed, bytes);
            }
        }
        for n in active_native.iter() {
            match n.spec().kind {
                Kind::Play if has_out => n.pull(frames, gain, &self.cfg, mixed, bytes, out),
                Kind::Capture => {
                    if let Some(i) = input {
                        n.deliver(frames, &self.cfg, i, mixed, bytes);
                    }
                }
                _ => {}
            }
        }
        // Taps see the mix as it leaves, after every stream and the device's level.
        if has_out {
            for n in active_native.iter() {
                if n.spec().kind == Kind::Tap {
                    n.deliver(frames, &self.cfg, Some(&out[..frames * ch]), mixed, bytes);
                }
            }
        }
        for d in active.iter() {
            d.wake_if_pending();
        }
        for n in active_native.iter() {
            n.wake_if_pending();
        }
        active.clear();
        active_native.clear();
        drop(sc);
        if let Some(Link::Member(g, i)) = self.link() {
            let out = &mut out[..if has_out { frames * ch } else { 0 }];
            g.member_cycle(i, frames, out, input);
        }
        frames
    }

    /// `frames` of the device's mix format as bytes (a driver's helper for writing the hardware).
    #[must_use]
    pub fn encode_mix(&self, mixed: &[i32], dst: &mut [u8]) -> usize {
        encode(self.cfg.mix_format.sample, mixed, dst)
    }

    /// The mix format's samples decoded, for tests and capture.
    #[must_use]
    pub fn decode_mix(&self, src: &[u8], dst: &mut [i32]) -> usize {
        decode(self.cfg.mix_format.sample, src, dst)
    }
}

/// A convenience: `s16le` stereo, what every vchan mixes in by default.
#[must_use]
pub fn default_mix_format() -> Format {
    Format::new(SampleFormat::S16Le, 2)
}
