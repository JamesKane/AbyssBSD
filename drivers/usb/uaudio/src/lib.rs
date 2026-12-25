// SPDX-License-Identifier: BSD-2-Clause
//! `uaudio`: USB Audio Class 1.0 devices (docs/devices/audio.md §7.2).
//!
//! Two drivers, as `hdaa` and `pcm` are for HD Audio. `uaudio` attaches to a device's audio
//! control interface, reads the configuration's audio descriptors ([`desc`]), and adds a child
//! `pcm` that runs the streams: when a program opens the sound device for playing, the
//! streaming interface is put in the setting that carries 48 kHz stereo 16-bit sound, the device
//! is told the rate, and isochronous transfers of eight frames each keep the endpoint busy;
//! likewise for recording. The sound engine's cycle runs on the frames that went.
//!
//! An asynchronous playback endpoint comes with a feedback endpoint that says how many samples
//! the device consumes per frame (10.14 fixed point at full speed); the packet sizes follow it,
//! so the device's own clock is the one that counts, as for any other sound device.
//!
//! Behaviour reference: sys/dev/sound/usb/uaudio.c.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod desc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use devtree::ids::UsbId;
use pcm::format::{Format, SampleFormat};
use sched::{Sleepable, WaitQueue};
use sound::mixer::MixerSpec;
use sound::pcm::{HwSpec, MAX_CYCLE_FRAMES, Pcm, PcmConfig};
use sync::SpinLock;
use usb::Setup;
use usbus::device::UsbInterface;
use usbus::{IsocActual, Transfer, UsbDevice, UsbError};
use vm::object::IoBuf;

/// Bytes of a frame of 16-bit stereo.
const FRAME_BYTES: usize = 4;
/// Frames of the bus (a millisecond at full speed) in one transfer.
const BUS_FRAMES: usize = 8;
/// Transfers kept queued on a data endpoint: with [`BUS_FRAMES`], the latency's order.
const DEPTH: usize = 4;
/// Feedback endpoint frames in one transfer, and transfers kept queued.
const FEEDBACK_FRAMES: usize = 4;
const FEEDBACK_DEPTH: usize = 2;
/// How long the thread sleeps with nothing happening, and while a stream runs.
const IDLE_NS: u64 = 100_000_000;
const BUSY_NS: u64 = 20_000_000;
/// The nominal samples per frame at `rate`, Q16.
fn nominal_q16(rate: u32) -> u32 {
    u32::try_from((u64::from(rate) << 16) / 1000).unwrap_or(0)
}

/// `bRequest` `SET_CUR`, and the sampling frequency control's selector (class 1.0, 5.2.3.2.3).
const SET_CUR: u8 = 1;
const GET_MIN: u8 = 0x82;
const GET_MAX: u8 = 0x83;
const SAMPLING_FREQ_CONTROL: u16 = 1;

/// What happened to a transfer: the thread picks these up.
enum Done {
    Play {
        generation: u32,
        ok: bool,
    },
    Feedback {
        actual: Arc<IsocActual>,
        buf: Vec<u8>,
    },
    Record {
        generation: u32,
        actual: Arc<IsocActual>,
        buf: Vec<u8>,
        ok: bool,
    },
}

/// What the thread and the driver share.
struct Shared {
    dev: Arc<UsbDevice>,
    pcm: Arc<Pcm>,
    /// The rate the device runs at, and the samples per frame it nominally takes, Q16.
    rate: u32,
    nominal: u32,
    play: Option<desc::Stream>,
    rec: Option<desc::Stream>,
    /// The control interface's number, and the feature units on the two paths.
    control: u8,
    play_chain: Vec<desc::Hop>,
    rec_chain: Vec<desc::Hop>,
    done: SpinLock<Vec<Done>>,
    wake: WaitQueue,
    quit: AtomicBool,
    /// Samples per frame the device consumes, Q16 (the feedback).
    feedback: AtomicU32,
    /// What went over the wire, for the verbose log when a direction stops.
    stats: Stats,
}

/// Counts per direction since the device attached.
#[derive(Default)]
struct Stats {
    play_ok: AtomicU32,
    play_failed: AtomicU32,
    play_peak: AtomicU32,
    play_short: AtomicU32,
    feedback_seen: AtomicU32,
    feedback_last: AtomicU32,
    rec_ok: AtomicU32,
    rec_failed: AtomicU32,
    rec_frames: AtomicU32,
    rec_peak: AtomicU32,
}

fn peak16(bytes: &[u8]) -> u32 {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u32::from(i16::from_le_bytes(*c).unsigned_abs()))
        .max()
        .unwrap_or(0)
}

impl Shared {
    fn push(&self, d: Done) {
        self.done.lock().push(d);
        self.wake.wake_all();
    }
}

/// What `uaudio` hands the `pcm` it adds.
struct Seed {
    dev: Arc<UsbDevice>,
    audio: desc::Audio,
    unit: u32,
}

impl core::fmt::Debug for Seed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Seed")
    }
}

/// The audio control interface's driver.
#[derive(Debug)]
pub struct Uaudio {
    seed: Arc<Seed>,
}

impl Driver for Uaudio {
    const NAME: &'static str = "uaudio";
    const IDS: Ids =
        Ids::Usb(&[UsbId::interface(desc::CLASS_AUDIO).subclass(desc::SUBCLASS_CONTROL)]);
    const ANNOUNCE: bus::Announce = bus::Announce::Bare;

    fn describe(ident: &Ident) -> String {
        match ident {
            Ident::Usb(_, p) => p.desc.clone(),
            _ => String::new(),
        }
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let iface = cx
            .bus_data_arc::<UsbInterface>()
            .ok_or(AttachError::Decline)?;
        let audio = desc::parse(&iface.device.raw_config);
        if bus::bootverbose() {
            bus::manager().log(format_args!("uaudio{}: {audio:?}", cx.unit()));
        }
        if desc::choose_rate(&audio).is_none() {
            // What the device does offer, for whoever wonders why it was declined.
            bus::manager().log(format_args!("uaudio{}: {audio:?}", cx.unit()));
            return Err(AttachError::Device(
                "no 48 kHz stereo 16-bit streaming setting",
            ));
        }
        Ok(Self {
            seed: Arc::new(Seed {
                dev: Arc::clone(&iface.device),
                audio,
                unit: cx.unit(),
            }),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        cx.add_child(
            Ident::Nexus("uaudiopcm"),
            Some(Arc::clone(&self.seed) as _),
            Vec::<bus::Resource>::new(),
        );
        Ok(())
    }

    fn stop(&self, _: &mut StopCx<'_>, _: StopReason) {
        // The `pcm` child detaches with its parent, and its thread ends on its own.
    }
}

/// `pcmN` of a USB audio device.
pub struct UaudioPcm {
    shared: Arc<Shared>,
}

impl core::fmt::Debug for UaudioPcm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("UaudioPcm")
    }
}

impl Driver for UaudioPcm {
    const NAME: &'static str = "pcm";
    const IDS: Ids = Ids::Nexus(&["uaudiopcm"]);
    const ANNOUNCE: bus::Announce = bus::Announce::Quiet;

    fn describe(_: &Ident) -> String {
        "USB Audio".into()
    }

    fn describe_with(_: &Ident, bus_data: Option<&(dyn Any + Send + Sync)>) -> String {
        match bus_data.and_then(|d| d.downcast_ref::<Seed>()) {
            Some(s) => alloc::format!("{} {}", s.dev.manufacturer, s.dev.product),
            None => "USB Audio".into(),
        }
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let seed = cx.bus_data_arc::<Seed>().ok_or(AttachError::Decline)?;
        let rate = desc::choose_rate(&seed.audio).ok_or(AttachError::Decline)?;
        let play = desc::pick_play(&seed.audio, rate).cloned();
        let rec = desc::pick_record(&seed.audio, rate).cloned();
        let play_chain = play
            .as_ref()
            .map(|s| seed.audio.chain(s))
            .unwrap_or_default();
        let rec_chain = rec
            .as_ref()
            .map(|s| seed.audio.chain(s))
            .unwrap_or_default();
        // Only what the device has: a device that cannot record has no input level or source.
        let (devmask, recmask) = if rec.is_some() {
            (0x811, 0x800)
        } else {
            (0x011, 0)
        };
        let cfg = PcmConfig {
            unit: cx.unit(),
            desc: alloc::format!("{} {}", seed.dev.manufacturer, seed.dev.product),
            status: alloc::format!("on uaudio{}", seed.unit),
            play: u8::from(play.is_some()),
            rec: u8::from(rec.is_some()),
            hw: HwSpec {
                min_rate: 1,
                max_rate: 2_016_000,
                formats: 0x10,
                min_channels: 2,
                max_channels: 2,
            },
            mixer: MixerSpec {
                devmask,
                recmask,
                stereodevs: devmask,
                caps: devmask,
                multiple_sources: false,
                recsrc: recmask,
                initial: 75,
                levels: [None; sound::mixer::NRDEVICES],
                volume: sound::mixer::VolumeModel::Software,
            },
            mix_format: Format::new(SampleFormat::S16Le, 2),
            mix_rate: rate,
            alias: None,
            hw_buffer: (
                u32::try_from(BUS_FRAMES * DEPTH * FRAME_BYTES * 48).unwrap_or(0),
                u32::try_from(BUS_FRAMES * FRAME_BYTES * 48).unwrap_or(0),
            ),
            attach_info: String::new(),
            buffer_size: 65536,
        };
        Ok(Self {
            shared: Arc::new(Shared {
                dev: Arc::clone(&seed.dev),
                pcm: {
                    let pcm = Pcm::new(cfg);
                    // Three transfers queued ahead of a new one, half a transfer for where a
                    // frame sits in it, half for its wait in an aggregate's ring until a
                    // transfer takes it, and the device: 33.5 ms, as measured at the jacks
                    // against a High Definition Audio codec (docs/devices/audio.md).
                    pcm.set_output_latency(rate * 67 / 2000);
                    pcm
                },
                rate,
                nominal: nominal_q16(rate),
                play,
                rec,
                control: seed.audio.control.unwrap_or(0),
                play_chain,
                rec_chain,
                done: SpinLock::new(Vec::new()),
                wake: WaitQueue::new(),
                quit: AtomicBool::new(false),
                feedback: AtomicU32::new(nominal_q16(rate)),
                stats: Stats::default(),
            }),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        let sh = Arc::clone(&self.shared);
        sched::spawn("uaudio", sched::Priority::KERNEL, move |s| run(s, &sh))
            .map_err(|_| AttachError::Device("no thread for the streams"))?;
        sound::registry::add(cx.sleepable(), Arc::clone(&self.shared.pcm));
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        sound::registry::remove(cx.sleepable(), &self.shared.pcm);
        self.shared.quit.store(true, Ordering::Release);
        self.shared.wake.wake_all();
    }
}

/// The declaration for the build's driver table: the control interface's driver.
pub const DRIVER: DriverDecl = DriverDecl::of::<Uaudio>();
/// The declaration for its `pcm` child.
pub const PCM: DriverDecl = DriverDecl::of::<UaudioPcm>();

/// A direction's state while it runs.
struct Running {
    generation: u32,
    /// Transfers queued (counted before they are submitted; the completion, or the rejection
    /// that drops one, brings the count down).
    queued: usize,
    /// Play: the fraction of a sample carried between frames, Q16.
    carry: u32,
}

fn run(s: &Sleepable, sh: &Arc<Shared>) {
    let mut play: Option<Running> = None;
    let mut rec: Option<Running> = None;
    let mut generation = 0u32;
    let mut mixed = alloc::vec![0i32; MAX_CYCLE_FRAMES * 2];
    let mut bytes = alloc::vec![0u8; MAX_CYCLE_FRAMES * FRAME_BYTES];
    while !sh.quit.load(Ordering::Acquire) && !sh.dev.is_gone() {
        let busy = play.is_some() || rec.is_some();
        let _ = bus::manager().wait_timeout(
            s,
            &sh.wake,
            &mut || sh.quit.load(Ordering::Acquire) || !sh.done.lock().is_empty(),
            if busy { BUSY_NS } else { IDLE_NS },
        );
        let (want_rec, want_play) = sh.pcm.wants();
        if want_play && play.is_none() {
            generation += 1;
            play = start_play(s, sh, generation, &mut mixed, &mut bytes);
        } else if !want_play && play.is_some() {
            stop(s, sh, sh.play.as_ref(), true);
            play = None;
        }
        if want_rec && rec.is_none() {
            generation += 1;
            rec = start_record(s, sh, generation);
        } else if !want_rec && rec.is_some() {
            stop(s, sh, sh.rec.as_ref(), false);
            rec = None;
        }
        let events: Vec<Done> = core::mem::take(&mut *sh.done.lock());
        for e in events {
            match e {
                Done::Play { generation: g, ok } => {
                    let c = if ok {
                        &sh.stats.play_ok
                    } else {
                        &sh.stats.play_failed
                    };
                    c.fetch_add(1, Ordering::Relaxed);
                    if let Some(p) = play.as_mut().filter(|p| p.generation == g) {
                        p.queued -= 1;
                        if ok {
                            refill_play(sh, p, &mut mixed, &mut bytes);
                        }
                    }
                }
                Done::Feedback { actual, buf } => {
                    take_feedback(sh, &actual, &buf);
                    if play.is_some() {
                        submit_feedback(sh);
                    }
                }
                Done::Record {
                    generation: g,
                    actual,
                    buf,
                    ok,
                } => {
                    let c = if ok {
                        &sh.stats.rec_ok
                    } else {
                        &sh.stats.rec_failed
                    };
                    c.fetch_add(1, Ordering::Relaxed);
                    if let Some(r) = rec.as_mut().filter(|r| r.generation == g) {
                        r.queued -= 1;
                        if ok {
                            deliver(sh, &actual, &buf, &mut mixed, &mut bytes);
                            submit_record(sh, r);
                        }
                    }
                }
            }
        }
    }
    if play.is_some() {
        stop(s, sh, sh.play.as_ref(), true);
    }
    if rec.is_some() {
        stop(s, sh, sh.rec.as_ref(), false);
    }
}

/// Puts the interface back in setting 0 (no endpoints, no bandwidth) after the transfers are
/// cancelled.
fn stop(s: &Sleepable, sh: &Shared, st: Option<&desc::Stream>, feedback: bool) {
    let Some(st) = st else { return };
    if bus::bootverbose() {
        let n = |a: &AtomicU32| a.load(Ordering::Relaxed);
        let x = &sh.stats;
        bus::manager().log(format_args!(
            "uaudio: stopping {}: play {} transfers ok, {} failed, {} short frames, peak {}; feedback {} seen, last {:#x}; record {} ok, {} failed, {} frames, peak {}",
            if feedback { "playback" } else { "recording" },
            n(&x.play_ok),
            n(&x.play_failed),
            n(&x.play_short),
            n(&x.play_peak),
            n(&x.feedback_seen),
            n(&x.feedback_last),
            n(&x.rec_ok),
            n(&x.rec_failed),
            n(&x.rec_frames),
            n(&x.rec_peak),
        ));
    }
    sh.dev.abort(s, st.endpoint);
    if let (true, Some(f)) = (feedback, st.feedback) {
        sh.dev.abort(s, f);
    }
    let _ = sh.dev.set_interface(s, st.interface, 0);
}

/// Selects the setting, sets the rate, and gets the endpoint busy.
/// A class request to a feature unit (class 1.0, 5.2.2.4): `request` is `SET_CUR` or `GET_MAX`,
/// `selector` the control, `channel` the logical channel (0 the master).
fn unit_request(
    s: &Sleepable,
    sh: &Shared,
    unit: u8,
    request: u8,
    selector: u8,
    channel: u8,
    data: &mut [u8],
) -> bool {
    let input = request & 0x80 != 0;
    let setup = Setup {
        request_type: usb::request::rt::CLASS
            | usb::request::rt::INTERFACE
            | if input { usb::request::rt::IN } else { 0 },
        request,
        value: u16::from(selector) << 8 | u16::from(channel),
        index: u16::from(unit) << 8 | u16::from(sh.control),
        length: u16::try_from(data.len()).unwrap_or(0),
    };
    if input {
        match sh.dev.control(s, setup, None) {
            Ok(v) if v.len() >= data.len() => {
                data.copy_from_slice(&v[..data.len()]);
                true
            }
            _ => false,
        }
    } else {
        sh.dev.control(s, setup, Some(data)).is_ok()
    }
}

/// Leaves a feature unit unmuted at a fixed level, since a device that starts at some level of its
/// own (QEMU's, or a headset's last one) would scale everything by it, and the system's own volume
/// (the mixer's `pcm` and `vol`) is applied in the sound engine. Playing, the top of the range (an
/// output's full scale: 0 decibels on most, and QEMU's is only there). Capturing, unity (0
/// decibels, or the nearest the range has): the top of an input's range can be gain that clips a
/// line signal.
fn set_level(s: &Sleepable, sh: &Shared, f: &desc::Feature, playing: bool) {
    for (channel, bits) in f.controls.iter().enumerate() {
        let channel = u8::try_from(channel).unwrap_or(0);
        if bits & 1 != 0 {
            unit_request(s, sh, f.id, SET_CUR, 1, channel, &mut [0]);
        }
        if bits & 2 != 0 {
            let (mut min, mut max) = ([0u8; 2], [0u8; 2]);
            if unit_request(s, sh, f.id, GET_MIN, 2, channel, &mut min)
                && unit_request(s, sh, f.id, GET_MAX, 2, channel, &mut max)
            {
                // Signed, in 256ths of a decibel.
                let (lo, hi) = (i16::from_le_bytes(min), i16::from_le_bytes(max));
                let level = if playing {
                    hi
                } else {
                    0i16.clamp(lo.min(hi), hi)
                };
                let mut v = level.to_le_bytes();
                unit_request(s, sh, f.id, SET_CUR, 2, channel, &mut v);
            }
        }
        if bus::bootverbose() {
            // What the unit says now (class 1.0 section 5.2.2.4: `GET_CUR`, `GET_MIN`, `GET_MAX`,
            // `GET_RES`; volumes are signed 8.8 decibels).
            let mut mute = [0u8; 1];
            let ok = unit_request(s, sh, f.id, 0x81, 1, channel, &mut mute);
            let mut v = [[0u8; 2]; 4];
            for (i, req) in [0x81, 0x82, 0x83, 0x84].into_iter().enumerate() {
                unit_request(s, sh, f.id, req, 2, channel, &mut v[i]);
            }
            let db = |b: [u8; 2]| i16::from_le_bytes(b);
            bus::manager().log(format_args!(
                "uaudio: unit {} channel {channel} controls {bits:#x}: mute {}{}, volume cur {} min {} max {} res {} (256ths of a decibel)",
                f.id,
                mute[0],
                if ok { "" } else { "?" },
                db(v[0]),
                db(v[1]),
                db(v[2]),
                db(v[3]),
            ));
        }
    }
}

fn open(s: &Sleepable, sh: &Shared, st: &desc::Stream) -> bool {
    if sh.dev.set_interface(s, st.interface, st.alternate).is_err() {
        bus::manager().log(format_args!(
            "uaudio: cannot select interface {} setting {}",
            st.interface, st.alternate
        ));
        return false;
    }
    if st.rate_control {
        let setup = Setup {
            request_type: usb::request::rt::CLASS | usb::request::rt::ENDPOINT,
            request: SET_CUR,
            value: SAMPLING_FREQ_CONTROL << 8,
            index: u16::from(st.endpoint),
            length: 3,
        };
        let r = sh.rate.to_le_bytes();
        let _ = sh.dev.control(s, setup, Some(&r[..3]));
    }
    let chain = if st.is_out() {
        &sh.play_chain
    } else {
        &sh.rec_chain
    };
    for hop in chain {
        match hop {
            desc::Hop::Feature(f) => set_level(s, sh, f, st.is_out()),
            desc::Hop::Selector { id, pin } => {
                unit_request(s, sh, *id, SET_CUR, 0, 0, &mut [*pin]);
            }
        }
    }
    true
}

fn start_play(
    s: &Sleepable,
    sh: &Arc<Shared>,
    generation: u32,
    mixed: &mut [i32],
    bytes: &mut [u8],
) -> Option<Running> {
    let st = sh.play.as_ref()?;
    if !open(s, sh, st) {
        return None;
    }
    sh.feedback.store(sh.nominal, Ordering::Release);
    let mut r = Running {
        generation,
        queued: 0,
        carry: 0,
    };
    if st.feedback.is_some() {
        for _ in 0..FEEDBACK_DEPTH {
            submit_feedback(sh);
        }
    }
    for _ in 0..DEPTH {
        refill_play(sh, &mut r, mixed, bytes);
    }
    Some(r)
}

/// One transfer's frames of playback: the packet sizes follow the device's clock, and the engine
/// fills them.
fn refill_play(sh: &Arc<Shared>, r: &mut Running, mixed: &mut [i32], bytes: &mut [u8]) {
    let Some(st) = sh.play.as_ref() else { return };
    let rate = sh.feedback.load(Ordering::Acquire);
    let max = usize::from(st.max_packet) / FRAME_BYTES;
    let mut sizes = Vec::with_capacity(BUS_FRAMES);
    let mut total = 0usize;
    for _ in 0..BUS_FRAMES {
        let acc = r.carry + (rate & 0xffff);
        let n = ((rate >> 16) + (acc >> 16)) as usize;
        r.carry = acc & 0xffff;
        let n = n.min(max);
        sizes.push(n);
        total += n;
    }
    let made = sh.pcm.cycle_play(total, mixed);
    let samples = sh.pcm.encode_mix(&mixed[..made * 2], bytes);
    sh.stats
        .play_peak
        .fetch_max(peak16(&bytes[..samples * 2]), Ordering::Relaxed);
    if made < total {
        sh.stats.play_short.fetch_add(1, Ordering::Relaxed);
    }
    let mut data = bytes[..samples * 2].to_vec();
    data.resize(total * FRAME_BYTES, 0);
    let frames: Vec<u32> = sizes
        .iter()
        .map(|&n| u32::try_from(n * FRAME_BYTES).unwrap_or(0))
        .collect();
    let generation = r.generation;
    let me = Arc::clone(sh);
    let (t, _) = Transfer::isochronous(IoBuf::from(data), frames, move |_, res| {
        me.push(Done::Play {
            generation,
            ok: res.is_ok(),
        });
    });
    r.queued += 1;
    let _ = sh.dev.submit(st.endpoint, t);
}

fn submit_feedback(sh: &Arc<Shared>) {
    let Some(ep) = sh.play.as_ref().and_then(|p| p.feedback) else {
        return;
    };
    let me = Arc::clone(sh);
    let frames = alloc::vec![3u32; FEEDBACK_FRAMES];
    let slot = Arc::new(SpinLock::new(None::<Arc<IsocActual>>));
    let (t, actual) = Transfer::isochronous(
        IoBuf::from(alloc::vec![0u8; 3 * FEEDBACK_FRAMES]),
        frames,
        {
            let slot = Arc::clone(&slot);
            move |buf, res| {
                if let (Some(a), Ok(_), IoBuf::Owned(v)) = (slot.lock().take(), res, buf) {
                    me.push(Done::Feedback { actual: a, buf: v });
                }
            }
        },
    );
    *slot.lock() = Some(actual);
    let _ = sh.dev.submit(ep, t);
}

/// The last feedback value of the transfer, if it makes sense: 10.14 samples per frame.
fn take_feedback(sh: &Shared, actual: &IsocActual, buf: &[u8]) {
    let lens = actual.lock().clone();
    for (i, &n) in lens.iter().enumerate().rev() {
        if n == 3 {
            let b = &buf[i * 3..i * 3 + 3];
            let q14 = u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16;
            let q16 = q14 << 2;
            sh.stats.feedback_seen.fetch_add(1, Ordering::Relaxed);
            sh.stats.feedback_last.store(q16, Ordering::Relaxed);
            // Within a few percent of nominal, else the device is not yet settled.
            let nominal = sh.nominal;
            if q16 > nominal - nominal / 20 && q16 < nominal + nominal / 20 {
                sh.feedback.store(q16, Ordering::Release);
            }
            return;
        }
    }
}

fn start_record(s: &Sleepable, sh: &Arc<Shared>, generation: u32) -> Option<Running> {
    let st = sh.rec.as_ref()?;
    if !open(s, sh, st) {
        return None;
    }
    let mut r = Running {
        generation,
        queued: 0,
        carry: 0,
    };
    for _ in 0..DEPTH {
        submit_record(sh, &mut r);
    }
    Some(r)
}

fn submit_record(sh: &Arc<Shared>, r: &mut Running) {
    let Some(st) = sh.rec.as_ref() else { return };
    let size = usize::from(st.max_packet);
    let frames = alloc::vec![u32::from(st.max_packet); BUS_FRAMES];
    let me = Arc::clone(sh);
    let generation = r.generation;
    let slot = Arc::new(SpinLock::new(None::<Arc<IsocActual>>));
    let (t, actual) =
        Transfer::isochronous(IoBuf::from(alloc::vec![0u8; size * BUS_FRAMES]), frames, {
            let slot = Arc::clone(&slot);
            move |buf, res| {
                let a = slot.lock().take();
                let v = match buf {
                    IoBuf::Owned(v) => v,
                    _ => Vec::new(),
                };
                if let Some(actual) = a {
                    me.push(Done::Record {
                        generation,
                        actual,
                        buf: v,
                        ok: res.is_ok(),
                    });
                }
            }
        });
    *slot.lock() = Some(actual);
    r.queued += 1;
    let _ = sh.dev.submit(st.endpoint, t);
}

/// Hands the engine the frames a record transfer collected.
fn deliver(sh: &Shared, actual: &IsocActual, buf: &[u8], mixed: &mut [i32], bytes: &mut [u8]) {
    let Some(st) = sh.rec.as_ref() else { return };
    let size = usize::from(st.max_packet);
    let lens = actual.lock().clone();
    let mut n = 0usize;
    for (i, &got) in lens.iter().enumerate() {
        let got = (got as usize / FRAME_BYTES * FRAME_BYTES).min(size);
        if got == 0 || (i + 1) * size > buf.len() || n + got > bytes.len() {
            continue;
        }
        bytes[n..n + got].copy_from_slice(&buf[i * size..i * size + got]);
        n += got;
    }
    let frames = n / FRAME_BYTES;
    if frames == 0 {
        return;
    }
    sh.stats
        .rec_frames
        .fetch_add(u32::try_from(frames).unwrap_or(0), Ordering::Relaxed);
    sh.stats
        .rec_peak
        .fetch_max(peak16(&bytes[..n]), Ordering::Relaxed);
    let samples = sh.pcm.decode_mix(&bytes[..n], mixed);
    let _ = samples;
    let mut at = 0;
    while at < frames {
        let take = (frames - at).min(MAX_CYCLE_FRAMES);
        let done = sh
            .pcm
            .cycle_rec(take, Some(&mixed[at * 2..(at + take) * 2]));
        if done == 0 {
            break;
        }
        at += done;
    }
}

/// Whether an error says the device is gone.
#[allow(dead_code)]
fn is_gone(e: UsbError) -> bool {
    e == UsbError::Gone
}
