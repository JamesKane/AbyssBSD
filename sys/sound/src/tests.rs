// SPDX-License-Identifier: BSD-2-Clause
//! The engine under a device that is a loop in a test: results the recorded FreeBSD 15.1 gave
//! (tests/corpus/freebsd/sound/soundreq-*.txt) and the cycle's arithmetic.

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU32, Ordering};

use abi::errno::Errno;
use abi::soundcard as sc;
use pcm::format::{Format, SampleFormat};

use crate::dsp::{Dir, Dsp};
use crate::ioctl::{self, Outcome};
use crate::mixer::MixerSpec;
use crate::pcm::{HwSpec, Pcm, PcmConfig, REFUSED_PASSES, Waker};

struct Count(AtomicU32);

impl Waker for Count {
    fn wake(&self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn device() -> Arc<Pcm> {
    device_at(0, 48_000)
}

fn device_at(unit: u32, mix_rate: u32) -> Arc<Pcm> {
    Pcm::new(PcmConfig {
        unit,
        desc: String::from("Dummy Audio Device"),
        status: String::from("on nexus0"),
        play: 1,
        rec: 1,
        hw: HwSpec {
            min_rate: 1,
            max_rate: 2_016_000,
            formats: 0x11010,
            min_channels: 2,
            max_channels: 2,
        },
        mixer: MixerSpec {
            devmask: 0x811,
            recmask: 0x800,
            stereodevs: 0x811,
            caps: 0x811,
            multiple_sources: false,
            recsrc: 0x800,
            initial: 75,
            levels: [None; crate::mixer::NRDEVICES],
            volume: crate::mixer::VolumeModel::Software,
        },
        mix_format: Format::new(SampleFormat::S16Le, 2),
        mix_rate,
        alias: None,
        attach_info: String::new(),
        hw_buffer: (2048, 1024),
        buffer_size: 2048,
    })
}

fn open(p: &Arc<Pcm>, read: bool, write: bool) -> (Arc<Dsp>, Arc<Count>) {
    let w = Arc::new(Count(AtomicU32::new(0)));
    (p.open(read, write, w.clone()), w)
}

fn ioc(d: &Arc<Dsp>, req: u32, v: i32) -> Result<i32, Errno> {
    let mut a = v.to_ne_bytes();
    ioctl::dsp_node(d, req, &mut a)?;
    Ok(i32::from_ne_bytes(a))
}

#[test]
fn recorded_defaults() {
    let p = device();
    let (d, _) = open(&p, true, true);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETFMTS, 0), Ok(0x300f_f1fb));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETCAPS, 0), Ok(0x43300));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 0), Ok(0x10));
    assert_eq!(ioc(&d, sc::SOUND_PCM_READ_RATE, 0), Ok(48000));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETBLKSIZE, 0), Ok(0x400));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 0), Err(Errno::EINVAL));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, -1), Err(Errno::E2BIG));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 1), Ok(1));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_CHANNELS, 100), Ok(8));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_CHANNELS, -1), Err(Errno::EINVAL));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_STEREO, 2), Ok(1));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 0x18), Err(Errno::EINVAL));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 0x400), Err(Errno::ENODEV));
}

#[test]
fn recorded_geometry() {
    let p = device();
    let (d, _) = open(&p, false, true);
    assert_eq!(
        ioc(&d, sc::SNDCTL_DSP_SETFRAGMENT, 0x7fff_0001),
        Ok(0x2000_0004)
    );
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETBLKSIZE, 0), Ok(16));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SUBDIVIDE, 4), Err(Errno::EINVAL));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_POLICY, 10), Ok(10));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_POLICY, -1), Err(Errno::EIO));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETBLKSIZE, 0), Ok(0x10000));
    let mut a = [0u8; 16];
    ioctl::dsp_node(&d, sc::SNDCTL_DSP_GETOSPACE, &mut a).unwrap();
    let v = |a: &[u8; 16], i: usize| i32::from_ne_bytes(a[i * 4..i * 4 + 4].try_into().unwrap());
    assert_eq!(
        (v(&a, 0), v(&a, 1), v(&a, 2), v(&a, 3)),
        (2, 2, 65536, 131_072)
    );
    let (d2, _) = open(&p, false, true);
    assert_eq!(
        ioc(&d2, sc::SNDCTL_DSP_SETFRAGMENT, (2 << 16) | 14),
        Ok((2 << 16) | 14)
    );
    ioctl::dsp_node(&d2, sc::SNDCTL_DSP_GETOSPACE, &mut a).unwrap();
    assert_eq!(v(&a, 3), 32768);
}

#[test]
fn a_write_plays_into_the_mix() {
    let p = device();
    let (d, w) = open(&p, false, true);
    // Samples of a ramp, left and right equal.
    let frames = 1024;
    let mut data = alloc::vec::Vec::new();
    for i in 0..frames {
        let s = (i as i16) * 16;
        data.extend_from_slice(&s.to_le_bytes());
        data.extend_from_slice(&s.to_le_bytes());
    }
    assert_eq!(d.write(&data), Ok(data.len()));
    // The first write started it.
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETTRIGGER, 0), Ok(2));
    let mut out = alloc::vec![0i32; frames * 2];
    assert_eq!(p.cycle(frames, &mut out, None), frames);
    // Louder than nothing, in step with the ramp, and quieter than the source (volume 75).
    assert_eq!(out[0], 0);
    assert!(out[2 * 500] > 0 && out[2 * 500] == out[2 * 500 + 1]);
    assert!(i64::from(out[2 * 1000]) < i64::from(1000i16 * 16) << 16);
    assert!(d.drained());
    assert!(w.0.load(Ordering::Relaxed) > 0);
}

#[test]
fn an_empty_channel_underruns_into_silence() {
    let p = device();
    let (d, _) = open(&p, false, true);
    d.write(&[0u8; 4096]).unwrap();
    let mut out = alloc::vec![7i32; 2048 * 2];
    p.cycle(2048, &mut out, None);
    let mut a = [0u8; 64];
    ioctl::dsp_node(&d, sc::SNDCTL_DSP_GETERROR, &mut a).unwrap();
    assert_eq!(i32::from_ne_bytes(a[0..4].try_into().unwrap()), 1);
    assert!(out.iter().all(|&s| s == 0));
    // Reading the count clears it.
    ioctl::dsp_node(&d, sc::SNDCTL_DSP_GETERROR, &mut a).unwrap();
    assert_eq!(i32::from_ne_bytes(a[0..4].try_into().unwrap()), 0);
}

#[test]
fn a_sync_ends_when_the_hardware_has_played_the_last_sound() {
    let p = device();
    p.set_output_latency(1728);
    let (d, _) = open(&p, false, true);
    assert_eq!(d.sync_begin(), None, "nothing queued, nothing to wait for");
    d.write(&[1u8; 4096]).unwrap();
    // 1024 frames, the driver's 1728 ahead of the hardware, and the margin: 82.3 ms.
    assert_eq!(d.sync_begin().map(|ns| ns / 100_000), Some(823));
    let mut out = alloc::vec![0i32; 2048 * 2];
    p.cycle(1024, &mut out, None);
    assert!(!d.drained(), "taken from the ring, not yet played");
    p.cycle(1000, &mut out, None);
    assert!(!d.drained());
    p.cycle(728, &mut out, None);
    assert!(!d.drained(), "the driver may be further ahead than it said");
    p.cycle(1200, &mut out, None);
    assert!(d.drained());
    let mut a = [0u8; 64];
    ioctl::dsp_node(&d, sc::SNDCTL_DSP_GETERROR, &mut a).unwrap();
    assert_eq!(i32::from_ne_bytes(a[0..4].try_into().unwrap()), 0);
}

#[test]
fn a_disabled_trigger_keeps_it_quiet() {
    let p = device();
    let (d, _) = open(&p, false, true);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 0), Ok(0));
    assert_eq!(d.write(&[1u8; 8192]), Ok(8192));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_GETTRIGGER, 0), Ok(0));
    assert_eq!(d.write(&[1u8; 8]), Ok(0));
    assert!(!d.writable());
}

#[test]
fn no_format_change_once_started() {
    let p = device();
    let (d, _) = open(&p, false, true);
    d.write(&[0u8; 16]).unwrap();
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 8), Err(Errno::EINVAL));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 22050), Err(Errno::EINVAL));
    assert_eq!(
        ioctl::dsp_node(&d, sc::SNDCTL_DSP_SYNC, &mut []),
        Ok(Outcome::Sync)
    );
    d.sync_done();
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 8), Ok(8));
}

/// `SNDCTL_DSP_SYNCGROUP`: `(id, mode)` in, the group's id out.
fn sync_group(d: &Arc<Dsp>, id: i32, mode: u32) -> Result<i32, Errno> {
    let mut a = [0u8; size_of::<sc::OssSyncgroup>()];
    let at = core::mem::offset_of!(sc::OssSyncgroup, id);
    a[at..at + 4].copy_from_slice(&id.to_ne_bytes());
    let m = core::mem::offset_of!(sc::OssSyncgroup, mode);
    a[m..m + 4].copy_from_slice(&mode.to_ne_bytes());
    ioctl::dsp_node(d, sc::SNDCTL_DSP_SYNCGROUP, &mut a)?;
    Ok(i32::from_ne_bytes(a[at..at + 4].try_into().unwrap()))
}

/// A channel is in one group at a time, and a group left empty is gone
/// (`chn_syncdestroy`), so asking for new ones does not pile them up.
#[test]
fn a_channel_is_in_one_sync_group() {
    let p = device_at(77, 48000);
    let (d, _w) = open(&p, false, true);
    let (e, _w) = open(&p, false, true);
    let first = sync_group(&d, 0, sc::PCM_ENABLE_OUTPUT).unwrap();
    assert_eq!(sync_group(&e, first, sc::PCM_ENABLE_OUTPUT), Ok(first));
    let second = sync_group(&d, 0, sc::PCM_ENABLE_OUTPUT).unwrap();
    assert_ne!(first, second);
    // `e` is still in the first; once it leaves, that is gone.
    assert_eq!(sync_group(&e, second, sc::PCM_ENABLE_OUTPUT), Ok(second));
    assert_eq!(
        sync_group(&e, first, sc::PCM_ENABLE_OUTPUT),
        Err(Errno::EINVAL)
    );
    // No such channel: it is out of its group all the same.
    assert_eq!(
        sync_group(&d, second, sc::PCM_ENABLE_INPUT),
        Err(Errno::EINVAL)
    );
    assert_eq!(
        ioc(&d, sc::SNDCTL_DSP_SYNCSTART, second),
        Err(Errno::EINVAL)
    );
}

#[test]
fn rate_conversion_keeps_the_length() {
    let p = device();
    let (d, _) = open(&p, false, true);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 24000), Ok(24000));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_CHANNELS, 1), Ok(1));
    assert_eq!(
        ioc(&d, sc::SNDCTL_DSP_SETFRAGMENT, (8 << 16) | 12),
        Ok((8 << 16) | 12)
    );
    // 0.1 s of 24 kHz mono is 2400 frames, 4800 bytes.
    assert_eq!(d.write(&[0x40u8; 4800]), Ok(4800));
    let mut out = alloc::vec![0i32; 4800 * 2];
    let mut total = 0;
    for _ in 0..5 {
        total += p.cycle(960, &mut out, None);
    }
    assert_eq!(total, 4800);
    assert!(d.drained());
}

#[test]
fn capture_is_silence_with_the_right_length() {
    let p = device();
    let (d, _) = open(&p, true, false);
    let mut buf = [0xffu8; 64];
    assert_eq!(d.read(&mut buf), Ok(0));
    let mut out = alloc::vec![0i32; 960 * 2];
    p.cycle(960, &mut out, None);
    let mut big = alloc::vec![0xffu8; 8192];
    let n = d.read(&mut big).unwrap();
    assert_eq!(n, 960 * 4);
    assert!(big[..n].iter().all(|&b| b == 0));
    assert_eq!(d.write(&[0; 4]), Err(Errno::EBADF));
}

#[test]
fn a_mapped_playback_buffer_plays_whatever_is_in_it() {
    let p = device();
    let (d, _) = open(&p, false, true);
    let (mem, size) = d.map(1, true).unwrap();
    assert!(size >= 8192);
    mem.write_at(0, &[0x00, 0x10, 0x00, 0x10]);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 2), Ok(2));
    let mut out = alloc::vec![0i32; 8];
    p.cycle(4, &mut out, None);
    assert!(out[0] > 0);
    assert_eq!(d.write(&[0; 4]), Err(Errno::EINVAL));
}

/// `GETOPTR` or `GETIPTR`: bytes, blocks, pointer.
fn position(d: &Arc<Dsp>, req: u32) -> [i32; 3] {
    let mut a = [0u8; 12];
    ioctl::dsp_node(d, req, &mut a).unwrap();
    [0, 4, 8].map(|i| i32::from_ne_bytes(a[i..i + 4].try_into().unwrap()))
}

#[test]
fn a_mapped_playback_buffer_is_ready_once_a_block() {
    let p = device();
    let (d, _) = open(&p, false, true);
    ioc(&d, sc::SNDCTL_DSP_SETFRAGMENT, 4 << 16 | 10).unwrap(); // 4 blocks of 1024 bytes
    d.map(4096, true).unwrap();
    let mut out = alloc::vec![0i32; 512 * 2];
    assert!(d.poll_writable(), "nothing has played: do not wait for it");
    ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 2).unwrap();
    p.cycle(64, &mut out, None);
    // The whole buffer counts as filled from the start, and 256 bytes have played.
    assert_eq!(position(&d, sc::SNDCTL_DSP_GETOPTR), [4096, 4, 256]);
    assert!(d.poll_writable());
    assert!(!d.poll_writable(), "the same block does not count twice");
    assert!(!d.writable(), "GETOPTR has told of it");
    p.cycle(256, &mut out, None);
    assert!(!d.poll_writable(), "256 bytes more");
    p.cycle(256, &mut out, None);
    assert!(d.poll_writable());
    assert!(d.writable());
    // Blocks since the last call, not since the start.
    assert_eq!(position(&d, sc::SNDCTL_DSP_GETOPTR), [5376, 1, 2304]);
    assert_eq!(position(&d, sc::SNDCTL_DSP_GETOPTR), [5376, 0, 2304]);
    // Stopping starts the counts again.
    ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 0).unwrap();
    assert_eq!(position(&d, sc::SNDCTL_DSP_GETOPTR), [0, 0, 0]);
}

#[test]
fn a_mapped_buffer_plays_out_when_waited_for() {
    let p = device();
    let (d, _) = open(&p, false, true);
    ioc(&d, sc::SNDCTL_DSP_SETFRAGMENT, 4 << 16 | 10).unwrap();
    d.map(4096, true).unwrap();
    assert_eq!(d.sync_begin(), None, "not started: nothing to wait for");
    ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 2).unwrap();
    let mut out = alloc::vec![0i32; 4096 * 2];
    p.cycle(64, &mut out, None);
    assert!(d.sync_begin().is_some());
    p.cycle(512, &mut out, None);
    assert!(!d.drained());
    p.cycle(4096, &mut out, None);
    assert!(d.drained(), "the buffer is not filled again");
    d.sync_done();
    // It goes on afterwards.
    let before = position(&d, sc::SNDCTL_DSP_GETOPTR)[0];
    p.cycle(64, &mut out, None);
    p.cycle(64, &mut out, None);
    assert!(position(&d, sc::SNDCTL_DSP_GETOPTR)[0] > before);
}

#[test]
fn the_protection_chooses_the_mapped_channel() {
    let p = device();
    let (d, _) = open(&p, true, true);
    let (rec, _) = d.map(4096, false).unwrap();
    let (play, _) = d.map(4096, true).unwrap();
    assert!(!Arc::ptr_eq(&rec, &play));
    ioc(&d, sc::SNDCTL_DSP_SETTRIGGER, 1).unwrap();
    let input = alloc::vec![256i32; 64 * 2];
    p.cycle_rec(64, Some(&input));
    assert_eq!(position(&d, sc::SNDCTL_DSP_GETIPTR)[..], [256, 0, 256]);
    let (w, _) = open(&p, false, true);
    assert!(w.map(4096, false).is_err(), "no capture channel to read");
}

#[test]
fn mixer_matches_the_recording() {
    let p = device();
    let m = |req: u32, v: i32| {
        let mut a = v.to_ne_bytes();
        ioctl::mixer_node(&p, req, &mut a).map(|()| u32::from_ne_bytes(a))
    };
    // Bass and treble on every mixer (15.2).
    assert_eq!(m(sc::SOUND_MIXER_READ_DEVMASK, 0), Ok(0x817));
    assert_eq!(m(sc::mixer_read(sc::SOUND_MIXER_PCM), 0), Ok(0x4b4b));
    assert_eq!(m(sc::mixer_read(sc::SOUND_MIXER_BASS), 0), Ok(0x3232));
    assert_eq!(
        m(sc::mixer_read(sc::SOUND_MIXER_SYNTH), 0),
        Err(Errno::ENXIO)
    );
    assert_eq!(
        m(sc::mixer_write(sc::SOUND_MIXER_VOLUME), 0xffff),
        Ok(0xffff)
    );
    assert_eq!(m(sc::mixer_read(sc::SOUND_MIXER_VOLUME), 0), Ok(0x6464));
    assert_eq!(m(sc::SOUND_MIXER_WRITE_RECSRC, 0x80), Ok(0x80));
    assert_eq!(m(sc::SOUND_MIXER_READ_RECSRC, 0), Ok(0x800));
    assert_eq!(m(sc::SOUND_MIXER_WRITE_MUTE, 0x10), Ok(0x10));
    assert_eq!(m(sc::SOUND_MIXER_READ_ENHANCE, 0), Err(Errno::ENXIO));
}

#[test]
fn the_directions_cycle_on_their_own_clocks() {
    let p = device();
    let (d, _) = open(&p, true, true);
    let data = alloc::vec![0x10u8; 4096];
    assert_eq!(d.write(&data), Ok(data.len()));
    // The first read starts capture.
    let mut first = [0u8; 16];
    assert_eq!(d.read(&mut first), Ok(0));
    // Capture advances without taking playback's frames, and playback without capture's.
    let input = alloc::vec![256i32; 480 * 2];
    assert_eq!(p.cycle_rec(480, Some(&input)), 480);
    assert!(!d.drained(), "playback did not run on a capture cycle");
    let mut out = alloc::vec![0i32; 480 * 2];
    assert_eq!(p.cycle_play(480, &mut out), 480);
    assert!(out.iter().any(|&s| s != 0));
    let mut big = alloc::vec![0u8; 8192];
    assert_eq!(d.read(&mut big), Ok(480 * 4));
}

#[test]
fn levels_start_where_the_driver_says_and_changes_reach_it() {
    use core::sync::atomic::AtomicI32;
    struct Seen(AtomicI32, AtomicU32);
    impl crate::pcm::MixerHook for Seen {
        fn level(&self, dev: usize, left: u8, right: u8) {
            self.0.store(
                dev as i32 * 10_000 + i32::from(left) * 100 + i32::from(right),
                Ordering::Relaxed,
            );
        }
        fn mute(&self, mask: u32) {
            self.1.store(mask, Ordering::Relaxed);
        }
        fn recsrc(&self, _: u32) {}
    }
    let p = device();
    p.set_levels(&[(0, 40, 40)]);
    let m = |req: u32, v: i32| {
        let mut a = v.to_ne_bytes();
        ioctl::mixer_node(&p, req, &mut a).map(|()| u32::from_ne_bytes(a))
    };
    assert_eq!(m(sc::mixer_read(sc::SOUND_MIXER_VOLUME), 0), Ok(0x2828));
    let seen = Arc::new(Seen(AtomicI32::new(-1), AtomicU32::new(0)));
    p.set_mixer_hook(seen.clone());
    assert_eq!(
        m(sc::mixer_write(sc::SOUND_MIXER_VOLUME), 0x3020),
        Ok(0x3020)
    );
    assert_eq!(seen.0.load(Ordering::Relaxed), 3248);
    assert_eq!(m(sc::SOUND_MIXER_WRITE_MUTE, 0x10), Ok(0x10));
    assert_eq!(seen.1.load(Ordering::Relaxed), 0x10);
}

// ---------------------------------------------------------------------------------------------
// The native face's streams

mod native {
    use super::*;
    use crate::native::{self, Kind, Spec, Target, page};
    use crate::registry;
    use crate::ring::VecMemory;

    /// The registry is the process's: one test at a time uses it.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn one() -> std::sync::MutexGuard<'static, ()> {
        ONE.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn dev(unit: u32) -> Arc<Pcm> {
        let mut c = device();
        // `device()` is unit 0: remake it with the unit asked.
        drop(core::mem::replace(&mut c, device()));
        let p = Pcm::new(PcmConfig {
            unit,
            ..config_of(&c)
        });
        // The device's `pcm` level at 100 percent is unity gain: the tests' arithmetic is exact.
        p.set_levels(&[(4, 100, 100)]);
        p
    }

    fn config_of(p: &Arc<Pcm>) -> PcmConfig {
        let c = p.config();
        PcmConfig {
            unit: c.unit,
            desc: c.desc.clone(),
            status: c.status.clone(),
            play: c.play,
            rec: c.rec,
            hw: c.hw,
            mixer: c.mixer,
            mix_format: c.mix_format,
            mix_rate: c.mix_rate,
            alias: None,
            attach_info: String::new(),
            hw_buffer: c.hw_buffer,
            buffer_size: c.buffer_size,
        }
    }

    fn spec(kind: Kind, target: Target) -> Spec {
        Spec {
            kind,
            target,
            format: Format::new(SampleFormat::S16Le, 2),
            rate: 48000,
            ring_frames: 1024,
            period_frames: 256,
        }
    }

    fn make(kind: Kind, target: Target) -> (Arc<native::Stream>, Arc<Count>) {
        let sp = spec(kind, target);
        let w = Arc::new(Count(AtomicU32::new(0)));
        let s = native::create(sp, VecMemory::new(sp.block_bytes()), w.clone(), 0).unwrap();
        (s, w)
    }

    fn word(s: &native::Stream, at: usize) -> u64 {
        let mut b = [0u8; 8];
        s.memory().read_at(at, &mut b);
        u64::from_le_bytes(b)
    }

    /// Writes `n` frames whose left sample is `first + i` and right is its negative, as a program
    /// does: into the ring, then its position.
    fn write_frames(s: &native::Stream, at: u64, first: i16, n: usize) {
        for i in 0..n {
            let l = first.wrapping_add(i as i16);
            let mut f = [0u8; 4];
            f[..2].copy_from_slice(&l.to_le_bytes());
            f[2..].copy_from_slice(&(-l).to_le_bytes());
            let slot = ((at + i as u64) % 1024) as usize;
            s.memory().write_at(native::RING_OFFSET + slot * 4, &f);
        }
        s.memory()
            .write_at(native::CLIENT_PAGE, &(at + n as u64).to_le_bytes());
    }

    fn cycle(p: &Arc<Pcm>, frames: usize) -> alloc::vec::Vec<i32> {
        let mut out = alloc::vec![0i32; frames * 2];
        assert_eq!(p.cycle(frames, &mut out, None), frames);
        out
    }

    #[test]
    fn a_stream_plays_what_the_program_wrote_and_publishes_its_position() {
        let _g = one();
        let p = dev(70);
        registry::insert(&p);
        let (s, woke) = make(Kind::Play, Target::Unit(70));
        write_frames(&s, 0, 100, 300);
        s.start();
        let out = cycle(&p, 256);
        assert_eq!((out[0], out[1]), (100 << 16, -100 << 16));
        assert_eq!((out[2 * 255], out[2 * 255 + 1]), (355 << 16, -355 << 16));
        assert_eq!(word(&s, page::POSITION), 256);
        assert_eq!(word(&s, page::DEVICE_FRAMES), 256);
        assert_eq!(word(&s, page::UNIT), 70);
        assert_eq!(
            word(&s, page::SEQ) & 1,
            0,
            "the sequence count is even between writes"
        );
        assert!(woke.0.load(Ordering::Relaxed) >= 1, "one wake a cycle");
        // 44 frames are left: the next cycle plays them, then silence, and counts the underrun.
        let out = cycle(&p, 256);
        assert_eq!(out[2 * 43], 399 << 16);
        assert_eq!(out[2 * 44], 0);
        assert_eq!(s.counts().0, 1);
        assert_eq!(word(&s, page::UNDERRUNS), 1);
        s.close();
        registry::take(&p);
    }

    #[test]
    fn a_lying_position_is_clamped() {
        let _g = one();
        let p = dev(71);
        registry::insert(&p);
        let (s, _) = make(Kind::Play, Target::Unit(71));
        write_frames(&s, 0, 1, 16);
        // The program says it has written a million frames more than the ring holds.
        s.memory()
            .write_at(native::CLIENT_PAGE, &5_000_000u64.to_le_bytes());
        s.start();
        let _ = cycle(&p, 64);
        assert_eq!(s.counts().1, 1, "an overrun, not a read past the ring");
        assert_eq!(word(&s, page::POSITION), 5_000_000 - 1024 + 64);
        s.close();
        registry::take(&p);
    }

    #[test]
    fn the_gain_is_the_streams_and_another_party_can_set_it() {
        let _g = one();
        let p = dev(72);
        registry::insert(&p);
        let (s, _) = make(Kind::Play, Target::Unit(72));
        write_frames(&s, 0, 1000, 512);
        s.start();
        let full = cycle(&p, 8)[0];
        // The mixer's `pcm` level is part of the product: remember what 100 percent gives.
        native::find(s.id()).unwrap().set_gain(50, 25, false);
        let out = cycle(&p, 8);
        assert!(
            out[0] < full && out[1].abs() < out[0],
            "left half, right a quarter"
        );
        native::find(s.id()).unwrap().set_gain(100, 100, true);
        assert_eq!(cycle(&p, 8)[0], 0);
        assert_eq!(word(&s, page::GAIN), 0);
        s.close();
        registry::take(&p);
    }

    #[test]
    fn a_move_continues_from_the_next_sample() {
        let _g = one();
        let (a, b) = (dev(73), dev(74));
        registry::insert(&a);
        registry::insert(&b);
        let (s, _) = make(Kind::Play, Target::Unit(73));
        write_frames(&s, 0, 10, 512);
        s.start();
        let first = cycle(&a, 100);
        assert_eq!(first[2 * 99], 109 << 16);
        s.move_target(Target::Unit(74)).unwrap();
        assert!(
            cycle(&a, 100).iter().all(|v| *v == 0),
            "nothing on the old device"
        );
        let second = cycle(&b, 100);
        assert_eq!(second[0], 110 << 16, "the next sample, on the new device");
        assert_eq!(word(&s, page::UNIT), 74);
        assert_eq!(s.move_target(Target::Unit(99)), Err(Errno::ENODEV));
        s.close();
        registry::take(&a);
        registry::take(&b);
    }

    #[test]
    fn a_detaching_device_moves_its_streams_and_with_none_left_they_wait() {
        let _g = one();
        let (a, b) = (dev(75), dev(76));
        registry::insert(&a);
        registry::insert(&b);
        let (s, _) = make(Kind::Play, Target::Unit(75));
        write_frames(&s, 0, 10, 512);
        s.start();
        assert_eq!(cycle(&a, 10)[0], 10 << 16);
        registry::take(&a);
        native::device_removed(&a);
        assert_eq!(s.device().map(|p| p.config().unit), Some(76));
        assert_eq!(cycle(&b, 10)[0], 20 << 16);
        registry::take(&b);
        native::device_removed(&b);
        assert!(s.device().is_none());
        assert_eq!(word(&s, page::STATE), 2, "orphaned");
        assert_eq!(word(&s, page::UNIT), u64::MAX);
        // A device comes back: the stream goes on from where it was.
        let c = dev(75);
        registry::insert(&c);
        native::device_added(&c);
        assert_eq!(cycle(&c, 10)[0], 30 << 16);
        s.close();
        registry::take(&c);
    }

    #[test]
    fn a_tap_equals_the_mix() {
        let _g = one();
        let p = dev(77);
        registry::insert(&p);
        let (play, _) = make(Kind::Play, Target::Unit(77));
        let (other, _) = make(Kind::Play, Target::Unit(77));
        let (tap, _) = make(Kind::Tap, Target::Unit(77));
        write_frames(&play, 0, 500, 256);
        write_frames(&other, 0, -300, 256);
        play.set_gain(80, 80, false);
        play.start();
        other.start();
        tap.start();
        let out = cycle(&p, 128);
        // The tap holds the frames the device was handed, as s16, byte for byte.
        let mut want = alloc::vec![0u8; 128 * 4];
        assert_eq!(p.encode_mix(&out, &mut want), 256);
        let mut got = alloc::vec![0u8; 128 * 4];
        tap.memory().read_at(native::RING_OFFSET, &mut got);
        assert_eq!(got, want);
        assert_eq!(tap.position(), 128);
        play.close();
        other.close();
        tap.close();
        registry::take(&p);
    }

    #[test]
    fn capture_fills_the_ring_from_the_input() {
        let _g = one();
        let p = dev(78);
        registry::insert(&p);
        let (cap, _) = make(Kind::Capture, Target::Unit(78));
        cap.start();
        let input: alloc::vec::Vec<i32> = (0..64).map(|i| (i + 1) << 16).collect();
        let mut out = alloc::vec![0i32; 64];
        p.cycle(32, &mut out, Some(&input));
        let mut b = [0u8; 2];
        cap.memory().read_at(native::RING_OFFSET + 2 * 2, &mut b);
        assert_eq!(i16::from_le_bytes(b), 3);
        assert_eq!(cap.position(), 32);
        assert_eq!(p.wants(), (true, false));
        cap.close();
        registry::take(&p);
    }

    #[test]
    fn a_default_stream_follows_the_default_unit() {
        let _g = one();
        let (a, b) = (dev(80), dev(81));
        registry::insert(&a);
        registry::insert(&b);
        registry::set_default_unit(80).unwrap();
        let (s, _) = make(Kind::Play, Target::Default);
        assert_eq!(s.device().map(|p| p.config().unit), Some(80));
        registry::set_default_unit(81).unwrap();
        assert_eq!(s.device().map(|p| p.config().unit), Some(81));
        s.close();
        registry::take(&a);
        registry::take(&b);
        registry::set_default_unit(0).ok();
    }

    #[test]
    fn the_device_that_plays_and_records_becomes_the_default() {
        let _g = one();
        let base = dev(0);
        let play_only = Pcm::new(PcmConfig {
            unit: 90,
            rec: 0,
            ..config_of(&base)
        });
        let both = Pcm::new(PcmConfig {
            unit: 91,
            ..config_of(&base)
        });
        registry::set_default_auto(1);
        registry::insert(&play_only);
        registry::attach_default(&play_only);
        registry::insert(&both);
        registry::attach_default(&both);
        assert_eq!(registry::default_unit(), 91);
        // Choosing one by hand stops the policy.
        registry::set_default_unit(90).unwrap();
        assert_eq!(registry::default_auto(), 0);
        registry::take(&both);
        registry::detach_default(&both);
        assert_eq!(registry::default_unit(), 90);
        // The default going away puts the policy back on.
        registry::take(&play_only);
        registry::detach_default(&play_only);
        registry::set_default_auto(1);
    }
}

/// An aggregate of a 48 kHz device (the clock) and a 44.1 kHz one whose clock runs 300 parts per
/// million fast: a four-channel stream reaches both, each on its own channels, for a minute with
/// nothing lost; a member that leaves is silence.
#[test]
fn an_aggregate_plays_each_members_channels_on_it() {
    let master = device();
    let follower = device_at(1, 44_100);
    let agg =
        crate::aggregate::assemble(alloc::vec![master.clone(), follower.clone()], 64).unwrap();
    assert_eq!(agg.config().mix_format.channels, 4);
    let (d, _) = open(&agg, false, true);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 0x10), Ok(0x10));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_CHANNELS, 4), Ok(4));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 48_000), Ok(48_000));
    // Channels 1 and 2 hold 1000, channels 3 and 4 hold 2000.
    let mut frame = alloc::vec::Vec::new();
    for v in [1000i16, 1000, 2000, 2000] {
        frame.extend_from_slice(&v.to_le_bytes());
    }
    let data = frame.repeat(512);
    // Both members run because the aggregate is in use.
    assert_eq!(master.wants(), (false, true));
    assert_eq!(follower.wants(), (false, true));
    let mut owed = 0.0f64;
    let mut left = 0usize;
    let (mut m, mut f) = (alloc::vec![0i32; 960], alloc::vec![0i32; 1000]);
    let mut short = 0usize;
    for c in 0..6000 {
        // Keep the channel's buffer fed.
        loop {
            let n = d.write(&data[left..]).unwrap();
            left = (left + n) % data.len();
            if n == 0 {
                break;
            }
        }
        assert_eq!(master.cycle_play(480, &mut m), 480);
        owed += 441.0 * (1.0 + 300e-6);
        let want = owed as usize;
        owed -= want as f64;
        assert_eq!(follower.cycle_play(want, &mut f), want);
        if c > 200 {
            assert_eq!(m[958] >> 16, 1000, "cycle {c}: the clock's channels");
            short += f[..want * 2]
                .iter()
                .filter(|&&v| !(1990..=2010).contains(&(v >> 16)))
                .count();
        }
    }
    assert_eq!(short, 0, "samples lost on the follower");
}

/// Two members whose drivers queue 36 ms and 24 ms (a High Definition Audio controller's and a
/// USB device's): a click written to both leaves the two hardware queues at the same moment. A
/// member taken away and plugged in again takes its place back.
#[test]
fn an_aggregate_lines_up_members_that_queue_differently() {
    let master = device();
    let follower = device_at(1, 48_000);
    master.set_output_latency(1728);
    follower.set_output_latency(1152);
    let agg =
        crate::aggregate::assemble(alloc::vec![master.clone(), follower.clone()], 65).unwrap();
    let (d, _) = open(&agg, false, true);
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SETFMT, 0x10), Ok(0x10));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_CHANNELS, 4), Ok(4));
    assert_eq!(ioc(&d, sc::SNDCTL_DSP_SPEED, 48_000), Ok(48_000));
    // Silence, one loud frame on all four channels at frame 10,000, silence.
    let mut data = alloc::vec![0u8; 48_000 * 8];
    for c in 0..4 {
        data[10_000 * 8 + c * 2..10_000 * 8 + c * 2 + 2].copy_from_slice(&20_000i16.to_le_bytes());
    }
    let mut left = &data[..];
    let (mut m, mut f) = (alloc::vec![0i32; 960], alloc::vec![0i32; 960]);
    let (mut heard_m, mut heard_f) = (None, None);
    for c in 0..80 {
        let n = d.write(left).unwrap();
        left = &left[n..];
        master.cycle_play(480, &mut m);
        follower.cycle_play(480, &mut f);
        let loudest = |x: &[i32]| {
            (0..480)
                .max_by_key(|&i| x[i * 2])
                .filter(|&i| x[i * 2] >> 16 > 10_000)
        };
        // When the frame leaves the driver's queue.
        if let Some(i) = loudest(&m) {
            heard_m = Some(c * 480 + i + 1728);
        }
        if let Some(i) = loudest(&f) {
            heard_f = Some(c * 480 + i + 1152);
        }
    }
    let (m_at, f_at) = (heard_m.unwrap(), heard_f.unwrap());
    assert!(m_at.abs_diff(f_at) <= 2, "clock {m_at}, follower {f_at}");

    // The follower goes, and comes back.
    let Some(crate::aggregate::Link::Member(group, 1)) = follower.link() else {
        panic!("the follower is a member");
    };
    follower.set_link(None);
    group.drop_follower(1);
    assert_eq!(follower.wants(), (false, false));
    assert!(group.rejoin(&follower));
    assert_eq!(follower.wants(), (false, true));
}

#[test]
fn a_device_with_no_stream_says_busy() {
    let p = device();
    let count = Arc::new(Count(AtomicU32::new(0)));
    let d = p.open(true, true, Arc::clone(&count) as Arc<dyn Waker>);
    assert_eq!(d.write(&[1; 64]), Ok(64));
    assert!(!d.drained());
    let refuse = |dir, passes| (0..passes).filter(|_| p.refuse(dir, true)).count();
    // Not at once: what is missing may be free in a moment.
    assert_eq!(refuse(Dir::Play, REFUSED_PASSES - 1), 0);
    assert_eq!(d.write(&[1; 64]), Ok(64));
    // Then whoever waits is woken, once.
    assert_eq!(refuse(Dir::Play, 3), 1);
    assert_eq!(count.0.load(Ordering::Relaxed), 1);
    assert_eq!(d.write(&[1; 64]), Err(Errno::EBUSY));
    assert_eq!(d.read(&mut [0; 64]), Ok(0));
    assert!(d.drained());
    assert!(!p.refuse(Dir::Play, false));
    assert_eq!(refuse(Dir::Rec, REFUSED_PASSES), 1);
    assert_eq!(d.read(&mut [0; 64]), Err(Errno::EBUSY));
    assert_eq!(d.write(&[1; 64]), Ok(64));
    // Another open has as long again.
    let e = p.open(true, true, count);
    assert_eq!(refuse(Dir::Rec, REFUSED_PASSES - 1), 0);
    assert_eq!(e.read(&mut [0; 64]), Ok(0));
}
