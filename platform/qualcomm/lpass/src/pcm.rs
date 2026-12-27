// SPDX-License-Identifier: BSD-2-Clause
//! `pcmN`: the headphones as a sound device. [`crate::driver`]'s thread plays what it has.

use alloc::string::String;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU32, Ordering};

use bus::{AttachCx, AttachError, Driver, DriverDecl, Ident, Ids, StartCx, StopCx, StopReason};
use pcm::format::{Format, SampleFormat};
use sched::WaitQueue;
use sound::mixer::{MixerSpec, NRDEVICES, VolumeModel, dev};
use sound::pcm::{HwSpec, MixerHook, Pcm, PcmConfig};
use sync::SpinLock;

use crate::playback::{BLOCK_BYTES, BLOCK_FRAMES, BLOCKS};
use crate::route::RATE;

/// What the driver of the hardware names the sound device.
pub const CLASS: &str = "lpasspcm";
const DESC: &str = "WCD938x Headphones";

/// The controls' level at first (`snd_mixerdefaults`).
const INITIAL: u8 = 75;

/// What the thread and the sound device share.
#[derive(Debug)]
pub struct Face {
    parent: u32,
    /// The sound device, while it is attached.
    pcm: SpinLock<Option<Arc<Pcm>>>,
    /// Its `vol` control, and whether it is muted.
    level: AtomicU32,
    mute: AtomicU32,
    pub wake: WaitQueue,
}

impl Face {
    /// For the sound device of `qcom_lpass<parent>`.
    #[must_use]
    pub fn new(parent: u32) -> Self {
        Self {
            parent,
            pcm: SpinLock::new(None),
            level: AtomicU32::new(INITIAL.into()),
            mute: AtomicU32::new(0),
            wake: WaitQueue::new(),
        }
    }

    pub fn pcm(&self) -> Option<Arc<Pcm>> {
        self.pcm.lock().clone()
    }

    /// The volume, from 0 to 100.
    pub fn volume(&self) -> u8 {
        let muted = self.mute.load(Ordering::Acquire) & 1 << dev::VOLUME != 0;
        let level = self.level.load(Ordering::Acquire);
        if muted {
            0
        } else {
            u8::try_from(level).unwrap_or(100)
        }
    }
}

/// Leaves changes of the controls for the thread.
struct Hook(Arc<Face>);

impl MixerHook for Hook {
    fn level(&self, control: usize, left: u8, _: u8) {
        if control == dev::VOLUME {
            self.0.level.store(left.into(), Ordering::Release);
            self.0.wake.wake_all();
        }
    }

    fn mute(&self, mask: u32) {
        self.0.mute.store(mask, Ordering::Release);
        self.0.wake.wake_all();
    }

    fn recsrc(&self, _: u32) {}
}

/// `pcmN`.
#[derive(Debug)]
pub struct LpassPcm {
    face: Arc<Face>,
    pcm: Arc<Pcm>,
}

impl Driver for LpassPcm {
    const NAME: &'static str = "pcm";
    const IDS: Ids = Ids::Nexus(&[CLASS]);

    fn describe(_: &Ident) -> String {
        DESC.into()
    }

    fn attach(cx: &mut AttachCx<'_>) -> Result<Self, AttachError> {
        let face = cx.bus_data_arc::<Face>().ok_or(AttachError::Decline)?;
        // The DSP has one volume for both sides; the engine scales programs by `pcm`.
        let controls = 1 << dev::VOLUME | 1 << dev::PCM;
        let cfg = PcmConfig {
            unit: cx.unit(),
            desc: DESC.into(),
            status: alloc::format!("on qcom_lpass{}", face.parent),
            play: 1,
            rec: 0,
            hw: HwSpec {
                min_rate: 1,
                max_rate: 2_016_000,
                formats: 0x10,
                min_channels: 2,
                max_channels: 2,
            },
            mixer: MixerSpec {
                devmask: controls,
                recmask: 0,
                stereodevs: 1 << dev::PCM,
                caps: controls,
                multiple_sources: false,
                recsrc: 0,
                initial: INITIAL,
                levels: [None; NRDEVICES],
                volume: VolumeModel::Software,
            },
            mix_format: Format::new(SampleFormat::S16Le, 2),
            mix_rate: RATE,
            alias: None,
            hw_buffer: (BLOCKS * BLOCK_BYTES, BLOCK_BYTES),
            attach_info: String::new(),
            buffer_size: 65536,
        };
        let pcm = Pcm::new(cfg);
        let queued = BLOCKS as usize * BLOCK_FRAMES;
        pcm.set_output_latency(u32::try_from(queued).unwrap_or(0));
        // As the new mixer has them.
        face.level.store(INITIAL.into(), Ordering::Release);
        face.mute.store(0, Ordering::Release);
        pcm.set_mixer_hook(Arc::new(Hook(Arc::clone(&face))));
        Ok(Self { face, pcm })
    }

    fn start(&self, cx: &mut StartCx<'_, Self>) -> Result<(), AttachError> {
        *self.face.pcm.lock() = Some(Arc::clone(&self.pcm));
        sound::registry::add(cx.sleepable(), Arc::clone(&self.pcm));
        Ok(())
    }

    fn stop(&self, cx: &mut StopCx<'_>, _: StopReason) {
        sound::registry::remove(cx.sleepable(), &self.pcm);
        *self.face.pcm.lock() = None;
        self.face.wake.wake_all();
    }
}

/// The declaration for the build's driver table.
pub const PCM: DriverDecl = DriverDecl::of::<LpassPcm>();
