// SPDX-License-Identifier: BSD-2-Clause
//! The data the configuration works on: widgets, amplifier controls,
//! associations of pins, channels, and the sound devices built from them.
//!
//! These mirror the state FreeBSD's `hdaa` keeps (`struct hdaa_widget`,
//! `hdaa_audio_ctl`, `hdaa_audio_as`, `hdaa_chan`, `hdaa_pcm_devinfo`), with
//! the sentinel integers of the C code replaced by enums and options.

use alloc::string::String;
use alloc::vec::Vec;

use crate::graph::WidgetKind;

/// A node number.
pub type Nid = u8;

/// The deepest a trace goes (`HDA_PARSE_MAXDEPTH`).
pub const MAX_DEPTH: u32 = 10;

/// Open Sound System mixer device numbers (`SOUND_MIXER_*`).
pub mod oss {
    /// Master volume.
    pub const VOLUME: u8 = 0;
    /// Playback converters' level.
    pub const PCM: u8 = 4;
    /// The beep generator.
    pub const SPEAKER: u8 = 5;
    /// A line input.
    pub const LINE: u8 = 6;
    /// A microphone.
    pub const MIC: u8 = 7;
    /// A compact disc input.
    pub const CD: u8 = 8;
    /// The input monitor mix.
    pub const IMIX: u8 = 9;
    /// Recording level.
    pub const RECLEV: u8 = 11;
    /// Input gain.
    pub const IGAIN: u8 = 12;
    /// Output gain (here: the external amplifier enable).
    pub const OGAIN: u8 = 13;
    /// A second line input.
    pub const LINE1: u8 = 14;
    /// A third line input.
    pub const LINE2: u8 = 15;
    /// A fourth line input.
    pub const LINE3: u8 = 16;
    /// A first digital input.
    pub const DIGITAL1: u8 = 17;
    /// A second digital input.
    pub const DIGITAL2: u8 = 18;
    /// A third digital input.
    pub const DIGITAL3: u8 = 19;
    /// Telephone input.
    pub const PHONEIN: u8 = 20;
    /// Telephone output.
    pub const PHONEOUT: u8 = 21;
    /// Video input.
    pub const VIDEO: u8 = 22;
    /// Radio input.
    pub const RADIO: u8 = 23;
    /// The monitor.
    pub const MONITOR: u8 = 24;
    /// How many devices there are (`SOUND_MIXER_NRDEVICES`).
    pub const COUNT: usize = 25;

    /// Device names, as `SOUND_DEVICE_NAMES` has them.
    pub const NAMES: [&str; COUNT] = [
        "vol", "bass", "treble", "synth", "pcm", "speaker", "line", "mic", "cd", "mix", "pcm2",
        "rec", "igain", "ogain", "line1", "line2", "line3", "dig1", "dig2", "dig3", "phin",
        "phout", "video", "radio", "monitor",
    ];

    /// The bit for device `dev` in a mask.
    #[must_use]
    pub const fn bit(dev: u8) -> u32 {
        1 << dev
    }
}

/// Direction of an amplifier control or association (`HDAA_CTL_OUT` /
/// `HDAA_CTL_IN`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Signal leaves the widget; an output association plays.
    Out,
    /// Signal enters the widget; an input association records.
    In,
}

/// Which association (if any) a widget serves (`w->bindas`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bind {
    /// None yet (`-1`).
    Unbound,
    /// The shared monitor and beep signal, which any association may use
    /// (`-2`).
    Any,
    /// The association with this index.
    Assoc(usize),
}

impl Bind {
    /// The association index, if bound to one.
    #[must_use]
    pub const fn assoc(self) -> Option<usize> {
        match self {
            Self::Assoc(a) => Some(a),
            _ => None,
        }
    }
}

/// One connection of a widget's input list, with its enable flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conn {
    /// The node it comes from.
    pub nid: Nid,
    /// Whether the configuration keeps it (`connsenable`).
    pub enabled: bool,
}

/// A pin's registers (`w->wclass.pin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    /// Default configuration after patches.
    pub config: u32,
    /// Default configuration as the codec reported it.
    pub original: u32,
    /// Pin capabilities.
    pub cap: u32,
    /// Pin widget control; after configuration, the word to write.
    pub ctrl: u32,
    /// What jack sensing last found (`w->wclass.pin.connected`): 0 nothing plugged in, 1 plugged
    /// in, 2 not known yet.
    pub connected: u8,
}

/// One widget and what the configuration has decided about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    /// Its node number.
    pub nid: Nid,
    /// Its type, after patches.
    pub kind: WidgetKind,
    /// Its capabilities, after patches.
    pub caps: u32,
    /// Whether the configuration uses it.
    pub enabled: bool,
    /// Its connection list.
    pub conns: Vec<Conn>,
    /// The connection chosen (`selconn`); `None` until decided.
    pub selected: Option<usize>,
    /// The association it serves.
    pub bind: Bind,
    /// The sequence numbers of that association's pins it serves.
    pub seq_mask: u16,
    /// The OSS device it is named as (`ossdev`).
    pub oss_dev: Option<u8>,
    /// The OSS devices whose signal passes it (`ossmask`).
    pub oss_mask: u32,
    /// A playback widget that receives recorded signal
    /// (`HDAA_ADC_MONITOR`).
    pub adc_monitor: bool,
    /// The input monitor mixer needs a volume control as a destination
    /// (`HDAA_IMIX_AS_DST`).
    pub imix_as_dst: bool,
    /// It was a pin before a patch turned it into something else (the
    /// beep input).
    pub was_pin: bool,
    /// Output amplifier capabilities (after the function group fallback).
    pub out_amp_cap: u32,
    /// Input amplifier capabilities (after the fallback).
    pub in_amp_cap: u32,
    /// Supported stream formats (converters only).
    pub stream_formats: u32,
    /// Supported PCM sizes and rates (converters only).
    pub pcm_size_rate: u32,
    /// External amplifier control (`EAPD`), for pins that have one.
    pub eapd: Option<u32>,
    /// Stripe capability (converters only).
    pub stripe_cap: u8,
    /// Pin registers, if it is or was a pin.
    pub pin: Option<Pin>,
}

impl Widget {
    /// Whether it is a pin complex.
    #[must_use]
    pub fn is_pin(&self) -> bool {
        self.kind == WidgetKind::Pin
    }

    /// The channel count the capabilities state (`CC`: 0 is mono).
    #[must_use]
    pub const fn channel_count_field(&self) -> u32 {
        ((self.caps >> 12) & 0xe) | (self.caps & 1)
    }

    /// Whether it carries digital signal.
    #[must_use]
    pub const fn digital(&self) -> bool {
        self.caps & (1 << 9) != 0
    }
}

/// An amplifier control (`struct hdaa_audio_ctl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ctl {
    /// Index of the widget it belongs to.
    pub widget: usize,
    /// The widget a mixer or selector input control reaches.
    pub child: Option<usize>,
    /// Whether it is still in use.
    pub enabled: bool,
    /// The input it controls (mixer and selector inputs), else 0.
    pub index: usize,
    /// Which amplifier register it is: `Out` is the output amplifier.
    pub dir: Dir,
    /// How the signal flows, for matching: a pin's output amplifier is
    /// `In`, and its input amplifier `Out` (the C code's `ndir`).
    pub ndir: Dir,
    /// The amplifier can mute.
    pub mute: bool,
    /// Number of steps above step 0.
    pub step: i32,
    /// Step size in units of a quarter of a decibel, minus one.
    pub size: i32,
    /// The step that is 0 dB.
    pub offset: i32,
    /// Current left step.
    pub left: i32,
    /// Current right step.
    pub right: i32,
    /// Muted regardless of the mixer.
    pub force_mute: bool,
    /// Current mute bits (bit 0 left, bit 1 right).
    pub muted: u32,
    /// OSS devices this control can serve.
    pub oss_mask: u32,
    /// Per OSS device: left level, in quarter decibels.
    pub dev_left: [i32; oss::COUNT],
    /// Per OSS device: right level, in quarter decibels.
    pub dev_right: [i32; oss::COUNT],
    /// Per OSS device: muted.
    pub dev_mute: [u32; oss::COUNT],
}

impl Ctl {
    /// Lowest level in quarter decibels (`MINQDB`).
    #[must_use]
    pub const fn min_qdb(&self) -> i32 {
        (0 - self.offset) * (self.size + 1)
    }

    /// Highest level in quarter decibels (`MAXQDB`).
    #[must_use]
    pub const fn max_qdb(&self) -> i32 {
        (self.step - self.offset) * (self.size + 1)
    }

    /// Quarter decibels of step `val` (`VAL2QDB`).
    #[must_use]
    pub const fn val_to_qdb(&self, val: i32) -> i32 {
        (self.size + 1) * (val - self.offset)
    }

    /// The step nearest `qdb` quarter decibels (`QDB2VAL`).
    #[must_use]
    pub fn qdb_to_val(&self, qdb: i32) -> i32 {
        let round = self.size / 2 * if qdb > 0 { 1 } else { -1 };
        ((qdb + round) / (self.size + 1) + self.offset)
            .min(self.step)
            .max(0)
    }

    /// The amplifier's address: `(output?, index)` for the set-gain verb.
    #[must_use]
    pub fn register(&self) -> AmpRegister {
        AmpRegister {
            input: self.dir == Dir::In,
            index: self.index,
        }
    }
}

/// Which amplifier of a widget a control is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmpRegister {
    /// The input amplifier (else the output amplifier).
    pub input: bool,
    /// The input's index (mixer and selector inputs); 0 for the output.
    pub index: usize,
}

/// Where an association's pins are (`as->location`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    /// No pin seen yet.
    Unset,
    /// The pins differ.
    Mixed,
    /// All pins are here (the six-bit location field).
    At(u8),
}

/// A group of pins used together (`struct hdaa_audio_as`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assoc {
    /// Whether it is usable.
    pub enabled: bool,
    /// The default-configuration association number (1 to 15).
    pub index: u8,
    /// Playback or recording.
    pub dir: Dir,
    /// How many pins it has.
    pub pin_count: u8,
    /// Redirection to a second converter was needed (`fakeredir`).
    pub fake_redir: bool,
    /// Bit 0 digital, bit 1 HDMI, bit 2 DisplayPort (`digital`).
    pub digital: u8,
    /// It has a fixed internal speaker.
    pub speaker: bool,
    /// Which speaker pairs it has (`pinset`), filled by channel setup.
    pub pinset: u16,
    /// The sequence number of the headphone redirection pin's group
    /// (`hpredir`), which also marks "real" redirection.
    pub hp_redir: Option<usize>,
    /// Pins by sequence number; 0 is none.
    pub pins: [Nid; 16],
    /// Converters by sequence number, per channel pair; 0 is none.
    pub dacs: [[Nid; 16]; 2],
    /// How many channel pairs (converter sets) it has.
    pub num_chans: usize,
    /// Indices of its channels in [`Config::chans`](super::Config).
    pub chans: [usize; 2],
    /// Where its pins are.
    pub location: Location,
    /// Recording mixes its pins into one stream rather than several.
    pub mixed: bool,
    /// The sound device that owns it.
    pub pcm: Option<usize>,
}

impl Assoc {
    pub(crate) fn new(index: u8, dir: Dir) -> Self {
        Self {
            enabled: true,
            index,
            dir,
            pin_count: 0,
            fake_redir: false,
            digital: 0,
            speaker: false,
            pinset: 0,
            hp_redir: None,
            pins: [0; 16],
            dacs: [[0; 16]; 2],
            num_chans: 1,
            chans: [0; 2],
            location: Location::Unset,
            mixed: false,
            pcm: None,
        }
    }

    /// The pin nodes in sequence order.
    pub fn pin_nids(&self) -> impl Iterator<Item = Nid> + '_ {
        self.pins.iter().copied().filter(|&n| n != 0)
    }
}

/// One stream's converters (`struct hdaa_chan`, the parts that follow from
/// the graph).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chan {
    /// Index of its association.
    pub assoc: usize,
    /// Which channel pair of the association.
    pub assoc_index: usize,
    /// Playback or recording.
    pub dir: Dir,
    /// The converters, distinct, in sequence order.
    pub converters: Vec<Nid>,
    /// Total channels over the converters (redirection excluded).
    pub channels: u32,
    /// Supported stream formats common to the converters.
    pub stream_formats: u32,
    /// Supported sizes and rates common to the converters.
    pub pcm_size_rate: u32,
    /// Sample rates in hertz, ascending, 48000 always present.
    pub rates: Vec<u32>,
    /// 16-bit samples supported (else 8).
    pub bit16: bool,
    /// The widest sample size above 16: 0 none, 2 is 20, 3 is 24, 4 is 32
    /// bits (the C code's `bit32`).
    pub bit32: u8,
    /// AND of the stripe capabilities.
    pub stripe_cap: u8,
}

/// What the mixer of one sound device has after attach.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mixer {
    /// Devices it has (`mix_setdevs`).
    pub devs: u32,
    /// Devices that can be a recording source (`mix_setrecdevs`).
    pub rec_devs: u32,
    /// The chosen recording source (as the mixer reports `rec src`).
    pub rec_src: u32,
    /// Level per device, percent, left and right; meaningful for `devs`.
    pub level: [(u8, u8); oss::COUNT],
    /// PCM level is a software multiplier (`SD_F_SOFTPCMVOL`).
    pub soft_pcm: bool,
    /// Master volume is only the PCM level scaled (no codec control).
    pub master_is_pcm: bool,
}

/// A sound device (`struct hdaa_pcm_devinfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pcm {
    /// Its number within the function group.
    pub index: usize,
    /// The playback association.
    pub play: Option<usize>,
    /// The recording association.
    pub rec: Option<usize>,
    /// Bit 0 digital, bit 1 HDMI, bit 2 DisplayPort of its associations.
    pub digital: u8,
    /// The OSS devices it may offer (before the mixer adds forced ones).
    pub oss_mask: u32,
    /// Lowest level per OSS device, quarter decibels.
    pub min_amp: [i32; oss::COUNT],
    /// Highest level per OSS device, quarter decibels.
    pub max_amp: [i32; oss::COUNT],
    /// The device name: codec name plus the kind in parentheses.
    pub name: String,
    /// The location text: `nid=` and the pin nodes.
    pub location: String,
    /// Its mixer as attach leaves it.
    pub mixer: Mixer,
}

/// One amplifier's setting to write: the gain step of each side, and whether it is muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmpSetting {
    /// The widget the amplifier belongs to.
    pub nid: Nid,
    /// Which of its amplifiers.
    pub register: AmpRegister,
    /// Left gain step.
    pub left: u8,
    /// Right gain step.
    pub right: u8,
    /// Left is muted.
    pub mute_left: bool,
    /// Right is muted.
    pub mute_right: bool,
}
