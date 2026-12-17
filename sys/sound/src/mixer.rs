// SPDX-License-Identifier: BSD-2-Clause
//! A device's mixer: the controls its hardware offers, as FreeBSD's `mixer(4)` keeps them.
//!
//! Levels are percentages, 0 to 100, left and right. A control the device does not have answers
//! `ENXIO` as FreeBSD's does. Behavior reference: sys/dev/sound/pcm/mixer.c.

extern crate alloc;

use abi::errno::Errno;

/// `SOUND_MIXER_NRDEVICES`.
pub const NRDEVICES: usize = 25;

/// Device indices (`SOUND_MIXER_*`).
pub mod dev {
    pub const VOLUME: usize = 0;
    pub const BASS: usize = 1;
    pub const TREBLE: usize = 2;
    pub const PCM: usize = 4;
    pub const RECLEV: usize = 11;
}

/// The software equalizer's preamp range in decibels, in steps of one (`FEEDEQ_GAIN_MIN`,
/// `FEEDEQ_GAIN_MAX`, `FEEDEQ_GAIN_STEP` of the presets `-9,9,1.0`).
pub const PREAMP_MIN: i8 = -9;
pub const PREAMP_MAX: i8 = 9;

/// `dev.pcm.N.eq_preamp` as it reads (`+0.0dB`).
#[must_use]
pub fn format_preamp(db: i8) -> alloc::string::String {
    alloc::format!(
        "{}{}.0dB",
        if db < 0 { '-' } else { '+' },
        db.unsigned_abs()
    )
}

/// A value written to `dev.pcm.N.eq_preamp`, as `feed_eq_scan_preamp_arg` takes it: an integer
/// part from -192 to 192, an optional one-digit fraction, and an optional `dB`, written the way
/// the canonical form would (`+3.0dB`, `3.0dB`, `-3`); the sign may be left out before a digit.
/// The fraction is below the one decibel step and dropped, and the result is clamped to the
/// range. `None` for anything else (`EINVAL`).
#[must_use]
pub fn parse_preamp(s: &str) -> Option<i8> {
    let b = s.as_bytes();
    // `%d`: an optional sign, then digits.
    let mut at = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = b[at..].iter().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let int: i64 = core::str::from_utf8(&b[..at + digits]).ok()?.parse().ok()?;
    at += digits;
    // `.%d`: a fraction, if digits follow the point.
    let frac_digits = if b.get(at) == Some(&b'.') {
        b[at + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    } else {
        0
    };
    let frac: Option<i64> = if frac_digits > 0 {
        core::str::from_utf8(&b[at + 1..at + 1 + frac_digits])
            .ok()?
            .parse()
            .ok()
    } else {
        None
    };
    if !(-192..=192).contains(&int) || frac.is_some_and(|f| !(0..=9).contains(&f)) {
        return None;
    }
    let mut canon = alloc::format!("{}{}", if int < 0 { '-' } else { '+' }, int.unsigned_abs());
    if let Some(f) = frac {
        canon.push_str(&alloc::format!(".{f}"));
    }
    if b.len() > 2 && b[b.len() - 2..].eq_ignore_ascii_case(b"dB") {
        canon.push_str("dB");
    }
    let negative = int < 0 || (int == 0 && b.first() == Some(&b'-'));
    if negative {
        canon.replace_range(..1, "-");
    }
    let compared = if b.first().is_some_and(u8::is_ascii_digit) {
        &canon[1..]
    } else {
        &canon[..]
    };
    if !compared.eq_ignore_ascii_case(s) {
        return None;
    }
    let db = int.clamp(i64::from(PREAMP_MIN), i64::from(PREAMP_MAX));
    i8::try_from(db).ok()
}

/// One control: its level, and whether it is muted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Level {
    pub left: u8,
    pub right: u8,
}

impl Level {
    /// The two levels as the request encodes them: left in the low byte, right in the next.
    #[must_use]
    pub fn encode(self) -> u32 {
        u32::from(self.left) | u32::from(self.right) << 8
    }

    /// The level a request asks for, each side clamped to 100.
    #[must_use]
    pub fn decode(v: u32) -> Self {
        Self {
            left: ((v & 0xff).min(100)) as u8,
            right: (((v >> 8) & 0xff).min(100)) as u8,
        }
    }
}

/// What the hardware offers: which controls, which are stereo, which can record.
#[derive(Clone, Copy, Debug)]
pub struct MixerSpec {
    pub devmask: u32,
    pub recmask: u32,
    pub stereodevs: u32,
    /// `SOUND_MIXER_READ_CAPS`.
    pub caps: u32,
    /// Whether more than one source may record at once (`SOUND_CAP_EXCL_INPUT` absent).
    pub multiple_sources: bool,
    /// The sources recording from the start.
    pub recsrc: u32,
    /// Initial level of every control.
    pub initial: u8,
    /// Starting levels for particular controls, as a driver's mixer initialisation leaves them
    /// (`initial` stands for any control left `None`).
    pub levels: [Option<Level>; NRDEVICES],
    /// Who applies the `pcm` control.
    pub volume: VolumeModel,
}

/// Who applies the `pcm` control (`mixer.c`: `SD_F_SOFTPCMVOL`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeModel {
    /// The engine scales programs' streams by `pcm` itself (a device with no hardware `pcm`
    /// control, or one that asks for software volume).
    Software,
    /// The hardware has the control: the driver applies it and the engine leaves the streams
    /// at full scale.
    Hardware,
}

opaque_debug!(Mixer);

/// The state of a mixer.
pub struct Mixer {
    spec: MixerSpec,
    levels: [Level; NRDEVICES],
    mute: u32,
    recsrc: u32,
    /// Counts changes (`modify_counter`).
    pub modify_counter: u32,
}

impl Mixer {
    /// A mixer with `spec`'s controls at their initial levels. Every mixer has bass and treble
    /// besides, the software equalizer's controls, which start at 50 (FreeBSD 15.2's
    /// `mix_setdevs` and `snd_mixerdefaults`).
    #[must_use]
    pub fn new(mut spec: MixerSpec) -> Self {
        let tone = 1 << dev::BASS | 1 << dev::TREBLE;
        for d in [dev::BASS, dev::TREBLE] {
            if spec.devmask & (1 << d) == 0 {
                spec.levels[d] = Some(Level {
                    left: 50,
                    right: 50,
                });
            }
        }
        spec.devmask |= tone;
        spec.stereodevs |= tone;
        spec.caps |= tone;
        let mut levels = [Level::default(); NRDEVICES];
        for (i, l) in levels.iter_mut().enumerate() {
            if spec.devmask & (1 << i) != 0 {
                *l = spec.levels[i].unwrap_or(Level {
                    left: spec.initial,
                    right: spec.initial,
                });
            }
        }
        Self {
            recsrc: spec.recsrc,
            spec,
            levels,
            mute: 0,
            modify_counter: 0,
        }
    }

    /// Controls the device has.
    #[must_use]
    pub fn devmask(&self) -> u32 {
        self.spec.devmask
    }

    /// Sources that can record.
    #[must_use]
    pub fn recmask(&self) -> u32 {
        self.spec.recmask
    }

    /// Stereo controls.
    #[must_use]
    pub fn stereodevs(&self) -> u32 {
        self.spec.stereodevs
    }

    /// Capability bits.
    #[must_use]
    pub fn caps(&self) -> u32 {
        self.spec.caps
    }

    /// Whether `dev` is a control this device has.
    #[must_use]
    pub fn has(&self, dev: usize) -> bool {
        dev < NRDEVICES && self.spec.devmask & (1 << dev) != 0
    }

    /// The level of `dev`.
    ///
    /// # Errors
    ///
    /// `ENXIO` for a control the device lacks.
    pub fn get(&self, dev: usize) -> Result<Level, Errno> {
        if self.has(dev) {
            Ok(self.levels[dev])
        } else {
            Err(Errno::ENXIO)
        }
    }

    /// Sets the level of `dev`, returning what it now is (a mono control has one level for both
    /// sides, the left's).
    ///
    /// # Errors
    ///
    /// `EINVAL` for a control the device lacks (`mixer_set`).
    pub fn set(&mut self, dev: usize, level: Level) -> Result<Level, Errno> {
        if !self.has(dev) {
            return Err(Errno::EINVAL);
        }
        let mut l = level;
        if self.spec.stereodevs & (1 << dev) == 0 {
            l.right = l.left;
        }
        self.levels[dev] = l;
        self.modify_counter = self.modify_counter.wrapping_add(1);
        Ok(l)
    }

    /// The muted controls.
    #[must_use]
    pub fn mute(&self) -> u32 {
        self.mute
    }

    /// Mutes exactly the controls in `mask` that exist.
    pub fn set_mute(&mut self, mask: u32) -> u32 {
        self.mute = mask & self.spec.devmask;
        self.modify_counter = self.modify_counter.wrapping_add(1);
        self.mute
    }

    /// The sources recording.
    #[must_use]
    pub fn recsrc(&self) -> u32 {
        self.recsrc
    }

    /// Selects the recording sources: those of `mask` that can record; with no valid bit, the
    /// current ones stay. Without multiple sources the lowest bit alone is kept.
    pub fn set_recsrc(&mut self, mask: u32) -> u32 {
        let mut m = mask & self.spec.recmask;
        if m != 0 {
            if !self.spec.multiple_sources {
                m &= m.wrapping_neg();
            }
            self.recsrc = m;
        }
        self.modify_counter = self.modify_counter.wrapping_add(1);
        self.recsrc
    }

    /// The level that applies to playback of programs' streams in software: `pcm`, less the mute
    /// (`mixer_set_softpcmvol`), or full scale when the hardware applies it.
    #[must_use]
    pub fn pcm_level(&self) -> Level {
        if self.spec.volume != VolumeModel::Software {
            return Level {
                left: 100,
                right: 100,
            };
        }
        if self.mute & (1 << dev::PCM) != 0 {
            Level::default()
        } else {
            self.levels[dev::PCM]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> MixerSpec {
        MixerSpec {
            devmask: 0x811,
            recmask: 0x800,
            stereodevs: 0x811,
            caps: 0x811,
            multiple_sources: false,
            recsrc: 0x800,
            initial: 75,
            levels: [None; NRDEVICES],
            volume: VolumeModel::Software,
        }
    }

    #[test]
    fn starts_at_the_initial_level() {
        let m = Mixer::new(spec());
        assert_eq!(m.get(0).unwrap().encode(), 0x4b4b);
        assert_eq!(m.get(3), Err(Errno::ENXIO));
        assert_eq!(m.get(31), Err(Errno::ENXIO));
    }

    #[test]
    fn preamp_parses_as_feeder_eq_does() {
        assert_eq!(format_preamp(0), "+0.0dB");
        assert_eq!(format_preamp(-9), "-9.0dB");
        for (s, v) in [
            ("+0.0dB", Some(0)),
            ("0", Some(0)),
            ("-0", Some(0)),
            ("3", Some(3)),
            ("+3", Some(3)),
            ("3.0dB", Some(3)),
            ("-3.5DB", Some(-3)),
            ("12", Some(9)),
            ("-192", Some(-9)),
            ("193", None),
            ("3.10", None),
            ("3.05", None),
            ("3.", None),
            ("3 dB", None),
            ("dB", None),
            ("", None),
            ("+", None),
        ] {
            assert_eq!(parse_preamp(s), v, "{s}");
        }
    }

    #[test]
    fn every_mixer_has_bass_and_treble() {
        let m = Mixer::new(spec());
        assert_eq!(m.devmask(), 0x817);
        assert_eq!(m.stereodevs(), 0x817);
        assert_eq!(m.caps(), 0x817);
        assert_eq!(m.get(dev::BASS).unwrap().encode(), 0x3232);
        assert_eq!(m.get(dev::TREBLE).unwrap().encode(), 0x3232);
    }

    #[test]
    fn clamps_to_one_hundred() {
        let mut m = Mixer::new(spec());
        assert_eq!(m.set(0, Level::decode(0xffff)).unwrap().encode(), 0x6464);
    }

    #[test]
    fn recsrc_keeps_the_valid_bits() {
        let mut m = Mixer::new(spec());
        assert_eq!(m.set_recsrc(0), 0x800);
        assert_eq!(m.set_recsrc(0x80), 0x800);
        assert_eq!(m.set_recsrc(1), 0x800);
    }

    #[test]
    fn controls_start_where_the_driver_put_them() {
        let mut sp = spec();
        sp.devmask = 0x811 | 1 << 24;
        sp.levels[0] = Some(Level {
            left: 85,
            right: 85,
        });
        sp.levels[24] = Some(Level {
            left: 67,
            right: 67,
        });
        let m = Mixer::new(sp);
        assert_eq!(m.get(0).unwrap().left, 85);
        assert_eq!(m.get(4).unwrap().left, 75);
        assert_eq!(m.get(24).unwrap().right, 67);
    }

    #[test]
    fn a_hardware_pcm_is_not_scaled_by_the_engine() {
        let mut sp = spec();
        sp.volume = VolumeModel::Hardware;
        let mut m = Mixer::new(sp);
        m.set(
            dev::PCM,
            Level {
                left: 30,
                right: 30,
            },
        )
        .unwrap();
        assert_eq!(m.pcm_level().left, 100);
        let m = Mixer::new(spec());
        assert_eq!(m.pcm_level().left, 75);
    }

    #[test]
    fn mute_only_what_exists() {
        let mut m = Mixer::new(spec());
        assert_eq!(m.set_mute(0x10), 0x10);
        assert_eq!(m.set_mute(0x1000_0008), 0);
    }
}
