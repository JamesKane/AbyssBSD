// SPDX-License-Identifier: BSD-2-Clause
//! `pcm` on `hdaa`: the sound devices a codec's audio function group becomes. The configuration
//! ([`hda::afg::Config`], which follows `hdaa_configure`) decides how many there are, what each
//! is called, which converters and pins serve it and which amplifiers its mixer controls; this
//! file runs one such device. A thread per device keeps the output stream's buffer a little
//! ahead of the hardware and takes what the input stream has captured, and applies the mixer
//! changes programs make by letting the configuration compute the amplifier settings and
//! writing what changed.
//!
//! The streams are fixed at 48 kHz, 16 bits, stereo, as FreeBSD's `hdaa` offers a codec that
//! supports it; the engine's feeders convert for the programs. The stream's interrupt wakes the
//! thread at the end of each block, and the link position (`LPIB`) says how far the hardware is.
//! On a controller that is polled the thread wakes by the clock.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdaa.c (15.1): `hdaa_pcm_attach`,
//! `hdaa_channel_*`, `hdaa_audio_ctl_ossmixer_*`.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::any::Any;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use abi::errno::Errno;
use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use hda::stream;
use pcm::format::{Format, SampleFormat};
use sched::Sleepable;
use sound::mixer::{Level, MixerSpec, NRDEVICES, VolumeModel};
use sound::pcm::{HwSpec, MAX_CYCLE_FRAMES, MemoryFactory, MixerHook, Pcm, PcmConfig};
use sound::ring::{Memory, VecMemory};
use vm::dma::{DmaCoherent, DmaConstraints, DmaTag};

use crate::codec::Group;
use crate::controller::{Dir, Stream};
use crate::events::Signal;

/// The rate, sample size and channels of the streams.
const RATE: u32 = 48_000;
const FRAME_BYTES: usize = 4;
const CHANNELS: u8 = 2;
/// Each stream's buffer: 4096 frames (85 ms) in blocks of 256 (5.3 ms).
const BUFFER_BYTES: usize = 4096 * FRAME_BYTES;
const FRAGMENTS: usize = 16;
#[allow(clippy::cast_possible_truncation, reason = "a small constant")]
const BLOCK_FRAMES: u32 = (BUFFER_BYTES / FRAGMENTS / FRAME_BYTES) as u32;
/// How far ahead of the hardware the output buffer is kept (40 ms).
const LEAD_FRAMES: u64 = 1920;
/// How long the thread waits: polling a stream that runs, for the interrupt of one (which comes
/// each block; a lost one costs no sound), and with none running.
const POLL_NS: u64 = 4_000_000;
const LOST_NS: u64 = 20_000_000;
/// How far ahead of the hardware the first frame a pass writes is, in frames: the lead, less what
/// the hardware played since the last pass.
#[allow(clippy::cast_possible_truncation, reason = "a small constant")]
const OUTPUT_LATENCY: u32 = LEAD_FRAMES as u32 - BLOCK_FRAMES;
const IDLE_NS: u64 = 10_000_000;

/// The converter one direction of a device streams through, and whether it is digital.
#[derive(Clone, Copy, Debug)]
struct Side {
    converter: u8,
    digital: bool,
    /// It takes more than two channels, and is told how many come.
    many: bool,
    /// The HDMI or DisplayPort pin it feeds.
    monitor: Option<u8>,
}

/// What the hook leaves for the thread: a level per control, and which changed.
struct Pending {
    levels: [AtomicU32; NRDEVICES],
    dirty: AtomicU32,
    mute: AtomicU32,
    mute_dirty: AtomicBool,
    recsrc: AtomicU32,
    recsrc_dirty: AtomicBool,
}

impl MixerHook for Pending {
    fn level(&self, dev: usize, left: u8, right: u8) {
        if let Some(l) = self.levels.get(dev) {
            l.store(u32::from(left) << 8 | u32::from(right), Ordering::Release);
            self.dirty.fetch_or(1 << dev, Ordering::AcqRel);
        }
    }

    fn mute(&self, mask: u32) {
        self.mute.store(mask, Ordering::Release);
        self.mute_dirty.store(true, Ordering::Release);
    }

    fn recsrc(&self, mask: u32) {
        self.recsrc.store(mask, Ordering::Release);
        self.recsrc_dirty.store(true, Ordering::Release);
    }
}

/// The streams the thread has open.
struct OutState {
    stream: Stream,
    /// Frames written into the buffer, and bytes the hardware has moved, since the start.
    written: u64,
    moved: u64,
    last: u32,
}

struct InState {
    stream: Stream,
    delivered: u64,
    moved: u64,
    last: u32,
}

/// The device: what the thread and the mixer hook both need.
struct Device {
    group: Arc<Group>,
    /// Which of the configuration's sound devices this is.
    index: usize,
    pcm: Arc<Pcm>,
    play: Option<Side>,
    rec: Option<Side>,
    pending: Arc<Pending>,
    /// The mute mask the amplifiers have.
    muted: AtomicU32,
    quit: AtomicBool,
    signal: Arc<Signal>,
}

impl Device {
    fn link(&self) -> &crate::controller::Link {
        &self.group.link
    }

    /// Points the converter at the stream and turns it on (`hdaa_audio_setup`).
    fn converter_up(&self, s: &Sleepable, side: Side, tag: u8, format: u16) {
        let link = self.link();
        let cad = link.cad;
        let conv = side.converter;
        let _ = link.command(s, stream::set_converter_format(cad, conv, format));
        if side.digital {
            let _ = link.command(s, stream::set_digital_converter(cad, conv, stream::DIGEN));
        }
        let _ = link.command(s, stream::set_stream_channel(cad, conv, tag, 0));
        if side.many {
            let _ = link.command(s, stream::set_channel_count(cad, conv, CHANNELS - 1));
        }
        if let Some(pin) = side.monitor {
            self.monitor_up(s, pin);
            if bus::bootverbose() {
                self.report(s, conv, pin);
            }
        }
    }

    /// Logs what the codec has of a converter and its monitor's pin.
    fn report(&self, s: &Sleepable, conv: u8, pin: u8) {
        let link = self.link();
        let cad = link.cad;
        let ask = |verb| link.command(s, verb).unwrap_or(u32::MAX);
        let name = self.pcm.nameunit();
        bus::manager().log(format_args!(
            "{name}: converter {conv}: format {:#x}, stream and channel {:#x}, digital {:#x}, power {:#x}",
            ask(stream::get_converter_format(cad, conv)),
            ask(stream::get_stream_channel(cad, conv)),
            ask(stream::get_digital_converter(cad, conv)),
            ask(stream::get_power_state(cad, conv)),
        ));
        bus::manager().log(format_args!(
            "{name}: pin {pin}: control {:#x}, power {:#x}, amplifier {:#x} {:#x}, packets {:#x}, sense {:#x}",
            ask(stream::get_pin_control(cad, pin)),
            ask(stream::get_power_state(cad, pin)),
            ask(stream::get_output_amp(cad, pin, true)),
            ask(stream::get_output_amp(cad, pin, false)),
            ask(stream::get_hdmi_dip_xmit(cad, pin)),
            ask(stream::get_pin_sense(cad, pin)),
        ));
        let mut data = String::new();
        for at in 0..84 {
            let Some(b) = stream::eld_byte(ask(stream::get_eld(cad, pin, at))) else {
                break;
            };
            let _ = write!(data, "{b:02x}");
        }
        bus::manager().log(format_args!("{name}: pin {pin}: monitor {data}"));
    }

    /// Tells the monitor behind `pin` what comes: the front left and right.
    fn monitor_up(&self, s: &Sleepable, pin: u8) {
        const SLOTS: u8 = 8;
        const NONE: u8 = 15;
        const PACKET_BYTES: usize = 32;
        const EVERY_FRAME: u8 = 0xc0;
        const CONNECTION: u8 = 5;
        let link = self.link();
        let cad = link.cad;
        let send = |verb| link.command(s, verb);
        for slot in 0..SLOTS {
            let channel = if slot < CHANNELS { slot } else { NONE };
            send(stream::set_hdmi_channel_slot(cad, pin, channel, slot));
        }
        let display_port = send(stream::get_pin_sense(cad, pin))
            .filter(|sense| sense & stream::SENSE_ELD_VALID != 0)
            .and_then(|_| send(stream::get_eld(cad, pin, CONNECTION)))
            .and_then(stream::eld_byte)
            .is_some_and(stream::eld_is_display_port);
        let packet = if display_port {
            stream::audio_infoframe_dp(CHANNELS)
        } else {
            stream::audio_infoframe(CHANNELS)
        };
        send(stream::set_hdmi_dip_index(cad, pin, 0));
        send(stream::set_hdmi_dip_xmit(cad, pin, 0));
        send(stream::set_hdmi_dip_index(cad, pin, 0));
        for _ in 0..PACKET_BYTES {
            send(stream::set_hdmi_dip_data(cad, pin, 0));
        }
        send(stream::set_hdmi_dip_index(cad, pin, 0));
        for byte in packet {
            send(stream::set_hdmi_dip_data(cad, pin, byte));
        }
        send(stream::set_hdmi_dip_index(cad, pin, 0));
        send(stream::set_hdmi_dip_xmit(cad, pin, EVERY_FRAME));
    }

    /// Lets the converter go (`hdaa_channel_stop`).
    fn converter_down(&self, s: &Sleepable, side: Side) {
        let link = self.link();
        let cad = link.cad;
        if side.digital {
            let _ = link.command(s, stream::set_digital_converter(cad, side.converter, 0));
        }
        let _ = link.command(s, stream::set_stream_channel(cad, side.converter, 0, 0));
    }

    /// Applies the mixer changes the hook left: the configuration works out the amplifier
    /// settings (`hdaa_audio_ctl_ossmixer_set`), and what changed goes to the codec.
    fn mixer(&self, s: &Sleepable) {
        let mut any = false;
        let dirty = self.pending.dirty.swap(0, Ordering::AcqRel);
        for dev in 0..NRDEVICES {
            if dirty & (1 << dev) != 0 {
                let v = self.pending.levels[dev].load(Ordering::Acquire);
                let [right, left, ..] = v.to_le_bytes();
                self.set(dev, left, right);
                any = true;
            }
        }
        if self.pending.mute_dirty.swap(false, Ordering::AcqRel) {
            // The mixer core mutes a control by setting it to zero and restores the level the
            // engine kept when it is unmuted.
            let now = self.pending.mute.load(Ordering::Acquire);
            let before = self.muted.swap(now, Ordering::AcqRel);
            for dev in 0..NRDEVICES {
                if (now ^ before) & (1 << dev) == 0 {
                    continue;
                }
                let (l, r) = if now & (1 << dev) != 0 {
                    (0, 0)
                } else {
                    self.pcm.level(dev).unwrap_or((0, 0))
                };
                self.set(dev, l, r);
                any = true;
            }
        }
        if self.pending.recsrc_dirty.swap(false, Ordering::AcqRel) {
            let m = self.pending.recsrc.load(Ordering::Acquire);
            self.group.config.lock().set_recsrc(self.index, m);
            any = true;
        }
        if any {
            self.group.flush(s);
        }
    }

    fn set(&self, dev: usize, left: u8, right: u8) {
        self.group
            .config
            .lock()
            .set_level(self.index, u8::try_from(dev).unwrap_or(0), left, right);
    }
}

fn frame_format() -> Option<u16> {
    stream::format(RATE, 16, 2)
}

/// One pass of the thread's work: streams up or down as channels open and close, the output
/// buffer topped up, the captured frames handed to the engine.
fn service(
    s: &Sleepable,
    d: &Device,
    ctlr: &Arc<crate::controller::Controller>,
    out: &mut Option<OutState>,
    inn: &mut Option<InState>,
    scratch: &mut Scratch,
) {
    let (want_in, want_out) = d.pcm.wants();
    let Some(format) = frame_format() else { return };
    let (mut why_in, mut why_out) = (None, None);

    if want_out
        && out.is_none()
        && let Some(side) = d.play
    {
        match ctlr.open_stream(Dir::Out, BUFFER_BYTES, FRAGMENTS, format, Some(&d.signal)) {
            Ok(st) => {
                d.converter_up(s, side, st.tag, format);
                st.fill(0);
                *out = Some(OutState {
                    stream: st,
                    written: 0,
                    moved: 0,
                    last: 0,
                });
                // The lead goes in before the DMA starts.
                if let Some(o) = out.as_mut() {
                    top_up(d, o, scratch);
                    o.stream.start();
                }
            }
            Err(e) => why_out = Some(e),
        }
    }
    if want_in
        && inn.is_none()
        && let Some(side) = d.rec
    {
        match ctlr.open_stream(Dir::In, BUFFER_BYTES, FRAGMENTS, format, Some(&d.signal)) {
            Ok(st) => {
                d.converter_up(s, side, st.tag, format);
                st.fill(0);
                st.start();
                *inn = Some(InState {
                    stream: st,
                    delivered: 0,
                    moved: 0,
                    last: 0,
                });
            }
            Err(e) => why_in = Some(e),
        }
    }
    // Each pass tries again; it is said once.
    for (dir, engine, why) in [
        (Dir::In, sound::dsp::Dir::Rec, why_in),
        (Dir::Out, sound::dsp::Dir::Play, why_out),
    ] {
        if d.pcm.refuse(engine, why.is_some())
            && let Some(why) = why
        {
            bus::manager().log(format_args!("pcm: no {dir:?} stream: {why}"));
        }
    }

    if let Some(o) = out.as_mut() {
        let pos = o.stream.position();
        let bytes = o.stream.bytes as u64;
        o.moved += (u64::from(pos) + bytes - u64::from(o.last)) % bytes;
        o.last = pos;
        if want_out {
            top_up(d, o, scratch);
        } else if o.moved / FRAME_BYTES as u64 >= o.written {
            // Everything queued has played: let go of the stream.
            if let Some(side) = d.play {
                d.converter_down(s, side);
            }
            *out = None;
        }
    }
    if let Some(i) = inn.as_mut() {
        let pos = i.stream.position();
        let bytes = i.stream.bytes as u64;
        i.moved += (u64::from(pos) + bytes - u64::from(i.last)) % bytes;
        i.last = pos;
        if want_in {
            take_in(d, i, scratch);
        } else {
            if let Some(side) = d.rec {
                d.converter_down(s, side);
            }
            *inn = None;
        }
    }
}

/// The thread's buffers, made once.
struct Scratch {
    mixed: Vec<i32>,
    bytes: Vec<u8>,
}

/// Keeps the output buffer [`LEAD_FRAMES`] ahead of the hardware.
fn top_up(d: &Device, o: &mut OutState, sc: &mut Scratch) {
    let played = o.moved / FRAME_BYTES as u64;
    // The thread was late and the hardware went past what was written: it played old frames.
    if played > o.written {
        o.written = played;
    }
    let mut need = (played + LEAD_FRAMES).saturating_sub(o.written);
    let size = o.stream.bytes;
    while need > 0 {
        let n = usize::try_from(need)
            .unwrap_or(usize::MAX)
            .min(MAX_CYCLE_FRAMES);
        let n = d.pcm.cycle_play(n, &mut sc.mixed);
        if n == 0 {
            break;
        }
        // `encode_mix` counts samples; the buffer takes bytes.
        let samples = d.pcm.encode_mix(&sc.mixed[..n * 2], &mut sc.bytes);
        let len = samples * (FRAME_BYTES / 2);
        let mut at = usize::try_from(o.written * FRAME_BYTES as u64 % size as u64).unwrap_or(0);
        let mut rest = &sc.bytes[..len];
        while !rest.is_empty() {
            let take = rest.len().min(size - at);
            o.stream.write(at, &rest[..take]);
            at = (at + take) % size;
            rest = &rest[take..];
        }
        o.written += n as u64;
        need -= n as u64;
    }
}

/// Hands the engine the frames the input stream has captured since the last pass.
fn take_in(d: &Device, i: &mut InState, sc: &mut Scratch) {
    let captured = i.moved / FRAME_BYTES as u64;
    let size = i.stream.bytes;
    // More than a buffer's worth went by: the oldest is gone.
    let cap_frames = (size / FRAME_BYTES) as u64;
    if captured - i.delivered > cap_frames {
        i.delivered = captured - cap_frames;
    }
    while captured > i.delivered {
        let n = usize::try_from(captured - i.delivered)
            .unwrap_or(usize::MAX)
            .min(MAX_CYCLE_FRAMES);
        let mut at = usize::try_from(i.delivered * FRAME_BYTES as u64 % size as u64).unwrap_or(0);
        let mut got = 0usize;
        while got < n * FRAME_BYTES {
            let take = (n * FRAME_BYTES - got).min(size - at);
            i.stream.read(at, &mut sc.bytes[got..got + take]);
            at = (at + take) % size;
            got += take;
        }
        let _ = d
            .pcm
            .decode_mix(&sc.bytes[..n * FRAME_BYTES], &mut sc.mixed[..n * 2]);
        let done = d.pcm.cycle_rec(n, Some(&sc.mixed[..n * 2]));
        if done == 0 {
            break;
        }
        i.delivered += done as u64;
    }
}

fn run(s: &Sleepable, d: &Arc<Device>) {
    let Some(ctlr) = d.link().controller() else {
        return;
    };
    let mut out: Option<OutState> = None;
    let mut inn: Option<InState> = None;
    let mut sc = Scratch {
        mixed: alloc::vec![0i32; MAX_CYCLE_FRAMES * 2],
        bytes: alloc::vec![0u8; MAX_CYCLE_FRAMES * FRAME_BYTES],
    };
    while !d.quit.load(Ordering::Acquire) {
        let busy = out.is_some() || inn.is_some();
        let _ = bus::manager().wait_timeout(
            s,
            &d.signal.wake,
            &mut || d.quit.load(Ordering::Acquire) || d.signal.fired.load(Ordering::Acquire),
            match (busy, ctlr.polling()) {
                (false, _) => IDLE_NS,
                (true, true) => POLL_NS,
                (true, false) => LOST_NS,
            },
        );
        // Before the position is read: a block that ends after this wakes it again.
        d.signal.fired.store(false, Ordering::Release);
        d.mixer(s);
        service(s, d, &ctlr, &mut out, &mut inn, &mut sc);
    }
    // Streams stop as they drop; the converters stop listening.
    if let (Some(side), true) = (d.play, out.is_some()) {
        d.converter_down(s, side);
    }
    if let (Some(side), true) = (d.rec, inn.is_some()) {
        d.converter_down(s, side);
    }
    drop(out);
    drop(inn);
}

/// What `hdaa` hands the `pcm` it makes.
#[derive(Debug)]
pub(crate) struct PcmSeed {
    pub(crate) group: Arc<Group>,
    /// The audio function group's unit (`hdaa0`).
    pub(crate) hdaa_unit: u32,
    /// Which of the group's sound devices.
    pub(crate) index: usize,
}

/// Channel buffer memory in contiguous pages a program can map.
struct PageMemory(DmaCoherent<u8>);

impl Memory for PageMemory {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn read_at(&self, offset: usize, out: &mut [u8]) {
        self.0.copy_to_slice(offset, out);
    }
    fn write_at(&self, offset: usize, data: &[u8]) {
        self.0.copy_from_slice(offset, data);
    }
    fn physical(&self) -> Option<u64> {
        Some(self.0.phys_addr())
    }
}

fn factory(tag: DmaTag) -> Arc<MemoryFactory> {
    Arc::new(move |len| match tag.coherent::<u8>(len) {
        Ok(m) => {
            let mem = PageMemory(m);
            mem.zero(0, len);
            Arc::new(mem) as Arc<dyn Memory>
        }
        Err(_) => VecMemory::new(len) as Arc<dyn Memory>,
    })
}

/// `pcmN` of a codec.
pub(crate) struct HdaPcm {
    dev: Arc<Device>,
    /// The cycle's thread, from start.
    thread: sync::SpinLock<Option<Arc<sched::Thread>>>,
}

impl core::fmt::Debug for HdaPcm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("HdaPcm")
    }
}

/// The pins of an association, comma separated.
fn pin_list(pins: impl Iterator<Item = u8>) -> String {
    let v: Vec<String> = pins.map(|p| alloc::format!("{p}")).collect();
    v.join(",")
}

impl HdaPcm {
    /// Starts the cycle's thread, which opens the streams programs want.
    fn run_cycle(&self) -> Result<(), Errno> {
        self.dev.quit.store(false, Ordering::Release);
        let d = Arc::clone(&self.dev);
        let t = sched::spawn("hda-pcm", sched::Priority::KERNEL, move |s| run(s, &d))
            .map_err(|_| Errno::EAGAIN)?;
        *self.thread.lock() = Some(t);
        Ok(())
    }

    /// Ends it. It does so within a period, and its streams with it.
    fn end_cycle(&self, s: &Sleepable) {
        self.dev.quit.store(true, Ordering::Release);
        self.dev.signal.wake.wake_all();
        let t = self.thread.lock().take();
        if let Some(t) = t {
            t.join(s);
        }
    }
}

impl Driver for HdaPcm {
    const NAME: &'static str = "pcm";
    const IDS: Ids = Ids::Nexus(&["hdapcm"]);
    // The face prints FreeBSD's one line (with `at nid ...`).
    const ANNOUNCE: bus::Announce = bus::Announce::Quiet;

    fn describe(_: &Ident) -> String {
        "HDA Audio".into()
    }

    fn describe_with(_: &Ident, bus_data: Option<&(dyn Any + Send + Sync)>) -> String {
        match bus_data.and_then(|d| d.downcast_ref::<PcmSeed>()) {
            Some(p) => p
                .group
                .config
                .lock()
                .pcms
                .get(p.index)
                .map_or_else(|| "HDA Audio".into(), |c| c.name.clone()),
            None => "HDA Audio".into(),
        }
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let seed = cx.bus_data_arc::<PcmSeed>().ok_or(AttachError::Decline)?;
        let group = Arc::clone(&seed.group);
        let tag = cx
            .dma_tag(DmaConstraints::UNLIMITED)
            .map_err(|_| AttachError::Device("no memory for buffers"))?;
        let (desc, at, spec, play, rec) = {
            let c = group.config.lock();
            let p = c.pcms.get(seed.index).ok_or(AttachError::Decline)?;
            // The side's converter: the first of the association's first channel.
            let side = |assoc: Option<usize>| -> Option<Side> {
                let a = &c.assocs[assoc?];
                let ch = c.chans.get(*a.chans.first()?)?;
                let converter = *ch.converters.first()?;
                let w = c.widget(converter);
                Some(Side {
                    converter,
                    digital: w.is_some_and(hda::afg::Widget::digital),
                    many: w.is_some_and(|w| w.channel_count_field() > 1),
                    monitor: c.monitor_pin(assoc?, converter),
                })
            };
            let pins = |assoc: Option<usize>| assoc.map(|a| pin_list(c.assocs[a].pin_nids()));
            let at = match (pins(p.play), pins(p.rec)) {
                (Some(a), Some(b)) => alloc::format!("at nid {a} and {b}"),
                (Some(a), None) | (None, Some(a)) => alloc::format!("at nid {a}"),
                (None, None) => String::new(),
            };
            let m = &p.mixer;
            let mut levels = [None; NRDEVICES];
            for (dev, l) in levels.iter_mut().enumerate() {
                if m.devs & (1 << dev) != 0 {
                    let (left, right) = m.level[dev];
                    *l = Some(Level { left, right });
                }
            }
            let spec = MixerSpec {
                devmask: m.devs,
                recmask: m.rec_devs,
                stereodevs: m.devs,
                caps: m.devs,
                multiple_sources: false,
                recsrc: m.rec_src,
                initial: 0,
                levels,
                volume: if m.soft_pcm {
                    VolumeModel::Software
                } else {
                    VolumeModel::Hardware
                },
            };
            (p.name.clone(), at, spec, side(p.play), side(p.rec))
        };
        if play.is_none() && rec.is_none() {
            return Err(AttachError::Decline);
        }
        let cfg = PcmConfig {
            unit: cx.unit(),
            desc,
            status: alloc::format!("on hdaa{}", seed.hdaa_unit),
            play: u8::from(play.is_some()),
            rec: u8::from(rec.is_some()),
            hw: HwSpec {
                min_rate: 1,
                max_rate: 2_016_000,
                formats: 0x10,
                min_channels: 2,
                max_channels: 2,
            },
            mixer: spec,
            mix_format: Format::new(SampleFormat::S16Le, 2),
            mix_rate: RATE,
            alias: None,
            hw_buffer: (
                u32::try_from(BUFFER_BYTES).unwrap_or(0),
                u32::try_from(BUFFER_BYTES / FRAGMENTS).unwrap_or(0),
            ),
            attach_info: alloc::format!(" {at} on hdaa{}", seed.hdaa_unit),
            buffer_size: 65536,
        };
        let pcm = Pcm::with_memory(cfg, factory(tag));
        pcm.set_output_latency(OUTPUT_LATENCY);
        let pending = Arc::new(Pending {
            levels: core::array::from_fn(|_| AtomicU32::new(0)),
            dirty: AtomicU32::new(0),
            mute: AtomicU32::new(0),
            mute_dirty: AtomicBool::new(false),
            recsrc: AtomicU32::new(0),
            recsrc_dirty: AtomicBool::new(false),
        });
        pcm.set_mixer_hook(pending.clone());
        group.pcms.lock().push((seed.index, Arc::downgrade(&pcm)));
        Ok(Self {
            dev: Arc::new(Device {
                group,
                index: seed.index,
                pcm,
                play,
                rec,
                pending,
                muted: AtomicU32::new(0),
                quit: AtomicBool::new(false),
                signal: Signal::new(),
            }),
            thread: sync::SpinLock::new(None),
        })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        self.run_cycle()
            .map_err(|_| AttachError::Device("no thread for the cycle"))?;
        sound::registry::add(cx.sleepable(), Arc::clone(&self.dev.pcm));
        Ok(())
    }

    /// The streams stop; programs wait for the sound to go on
    /// (`hdaa_suspend`'s `hdaa_channel_stop`).
    fn suspend(&self, s: &Sleepable) -> Result<(), Errno> {
        self.end_cycle(s);
        Ok(())
    }

    fn resume(&self, _: &Sleepable) -> Result<(), Errno> {
        self.run_cycle()
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        sound::registry::remove(cx.sleepable(), &self.dev.pcm);
        self.end_cycle(cx.sleepable());
    }
}

/// The declaration for the build's driver table.
pub const HDAPCM: DriverDecl = DriverDecl::of::<HdaPcm>();
