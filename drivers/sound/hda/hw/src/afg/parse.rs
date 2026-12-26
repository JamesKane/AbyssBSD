// SPDX-License-Identifier: BSD-2-Clause
//! Widget parse, built-in patches and postprocess (`hdaa_widget_parse`,
//! `hdaa_patch`, `hdaa_widget_patch`, `hdaa_audio_postprocess`).

use alloc::vec::Vec;

use super::gpio;
use super::model::{Bind, Conn, Pin, Widget};
use super::{Config, Inputs, RawWidget, quirk};
use crate::graph::WidgetKind;

const REALTEK: u32 = 0x10ec;
const ALC260: u32 = 0x10ec_0260;
const AD1984A: u32 = 0x11d4_194a;

/// Widget capability bits.
pub(crate) mod cap {
    pub(crate) const IN_AMP: u32 = 1 << 1;
    pub(crate) const OUT_AMP: u32 = 1 << 2;
    pub(crate) const AMP_OVERRIDE: u32 = 1 << 3;
    pub(crate) const FORMAT_OVERRIDE: u32 = 1 << 4;
}

/// Pin capability bits.
pub(crate) mod pincap {
    pub(crate) const PRESENCE_DETECT: u32 = 1 << 2;
    pub(crate) const HEADPHONE: u32 = 1 << 3;
    pub(crate) const OUTPUT: u32 = 1 << 4;
    pub(crate) const INPUT: u32 = 1 << 5;
    pub(crate) const HDMI: u32 = 1 << 7;
    pub(crate) const VREF_50: u32 = 1 << 9;
    pub(crate) const VREF_80: u32 = 1 << 12;
    pub(crate) const VREF_100: u32 = 1 << 13;
    pub(crate) const EAPD: u32 = 1 << 16;
    pub(crate) const DISPLAY_PORT: u32 = 1 << 24;
}

/// Default configuration fields.
pub(crate) mod defconf {
    pub(crate) const fn association(c: u32) -> u8 {
        ((c >> 4) & 0xf) as u8
    }
    pub(crate) const fn sequence(c: u32) -> u8 {
        (c & 0xf) as u8
    }
    pub(crate) const fn device(c: u32) -> u8 {
        ((c >> 20) & 0xf) as u8
    }
    pub(crate) const fn connectivity(c: u32) -> u8 {
        ((c >> 30) & 3) as u8
    }
    pub(crate) const fn location(c: u32) -> u8 {
        ((c >> 24) & 0x3f) as u8
    }
    pub(crate) const fn misc(c: u32) -> u8 {
        ((c >> 8) & 0xf) as u8
    }
    pub(crate) const CONN_JACK: u8 = 0;
    pub(crate) const CONN_NONE: u8 = 1;
    pub(crate) const CONN_FIXED: u8 = 2;
    pub(crate) const DEV_LINE_OUT: u8 = 0;
    pub(crate) const DEV_SPEAKER: u8 = 1;
    pub(crate) const DEV_HP_OUT: u8 = 2;
    pub(crate) const DEV_CD: u8 = 3;
    pub(crate) const DEV_SPDIF_OUT: u8 = 4;
    pub(crate) const DEV_DIGITAL_OTHER_OUT: u8 = 5;
    pub(crate) const DEV_LINE_IN: u8 = 8;
    pub(crate) const DEV_AUX: u8 = 9;
    pub(crate) const DEV_MIC_IN: u8 = 10;
    pub(crate) const DEV_SPDIF_IN: u8 = 12;
    pub(crate) const DEV_DIGITAL_OTHER_IN: u8 = 13;
}

impl Config {
    /// Widget parse, patches and postprocess.
    pub(crate) fn parse(inp: &Inputs) -> Self {
        let first_nid = inp.widgets.first().map_or(0, |w| w.nid);
        let mut widgets: Vec<Widget> = inp.widgets.iter().map(|r| widget_parse(inp, r)).collect();
        let quirks = quirks_for(inp.codec_id);
        let gpio = gpio_for(inp.codec_id, inp.subsystem);
        // hdaa_widget_patch: the beeper. On some codecs it is an input pin
        // that cannot be recorded alone; make the parser see a beep widget.
        let beeper = match inp.codec_id {
            0x11d4_1882 | 0x11d4_1883 | 0x11d4_1984 | 0x11d4_194a | 0x11d4_194b | 0x11d4_1987
            | 0x11d4_1988 | 0x11d4_198b | 0x11d4_989b => Some(26),
            ALC260 => Some(23),
            _ => None,
        }
        .or_else(|| (inp.codec_id >> 16 == REALTEK).then_some(29));
        for w in &mut widgets {
            if Some(w.nid) == beeper {
                w.caps = (w.caps & !(0xf << 20)) | (7 << 20);
                w.was_pin = true;
            }
            // The digital microphone's signal goes to the analog mixer.
            if inp.codec_id == AD1984A && w.nid == 23 {
                w.caps &= !(1 << 9);
            }
        }
        // hdac_pin_patch: `nidN_original` keeps what the firmware said.
        for &(nid, group) in pin_groups(inp.codec_id, inp.subsystem) {
            for pin in widgets
                .iter_mut()
                .filter(|w| w.nid == nid)
                .filter_map(|w| w.pin.as_mut())
            {
                pin.config = pin.config & !0xff | u32::from(group);
            }
        }
        // hdaa_audio_postprocess: the type follows the patched capabilities.
        for w in &mut widgets {
            w.kind = WidgetKind::of(w.caps);
        }
        Self {
            codec_id: inp.codec_id,
            subsystem: inp.subsystem,
            quirks,
            gpio,
            first_nid,
            widgets,
            ctls: Vec::new(),
            assocs: Vec::new(),
            chans: Vec::new(),
            pcms: Vec::new(),
            mix: Vec::new(),
            codec_name: inp.codec_name.clone(),
            afg_stream_formats: inp.stream_formats,
            afg_pcm_size_rate: inp.pcm_size_rate,
            steps: 0,
        }
    }
}

/// Machines whose firmware groups the pins so that a jack stays silent, with the group each pin
/// belongs in: the association in bits 7:4 and the sequence in bits 3:0 of its configuration.
/// FreeBSD's `hdac_pin_patch` has such rows for other machines.
fn pin_groups(codec_id: u32, subsystem: u32) -> &'static [(u8, u8)] {
    match (codec_id, subsystem) {
        // Dell OptiPlex 3060 Micro, Realtek ALC255. The firmware groups the headphone jack (33)
        // with the internal speaker (20), whose only converter the line-out (27) has, so FreeBSD
        // drops both. As the line-out's headphones (association 2, sequence 15) the jack plays,
        // and takes over from the line-out while something is plugged in.
        (0x10ec_0255, 0x1028_085c) => &[(33, 0x2f)],
        _ => &[],
    }
}

/// Boards whose speakers have an amplifier that a general purpose pin of the
/// codec switches on: the word for the pins (`hdac_quirks`' `HDAA_GPIO_SET`).
fn gpio_for(codec_id: u32, subsystem: u32) -> u32 {
    match (codec_id, subsystem) {
        // Cirrus Logic CS4208: FreeBSD's rows for the MacBook Air 6,1 and
        // 6,2. The Mac Pro 6,1 has none there; its firmware leaves the pin an
        // output at 0, and it is taken to do the same.
        (0x1013_4208, 0x106b_7100 | 0x106b_7200 | 0x106b_7800) => gpio::set(0),
        _ => 0,
    }
}

/// The quirk rows of `hdac_quirks` that name no board (they match by codec
/// alone): every codec forces stereo and takes any input reference
/// voltage; the AD1988 and AD1988B take 80% only; the CX20549 does not
/// force stereo.
fn quirks_for(codec_id: u32) -> u32 {
    let mut q = quirk::FORCE_STEREO | quirk::IVREF;
    match codec_id {
        0x11d4_1988 | 0x11d4_198b => {
            q |= quirk::IVREF80;
            q &= !(quirk::IVREF50 | quirk::IVREF100);
        }
        0x14f1_5045 => q &= !quirk::FORCE_STEREO,
        _ => {}
    }
    q
}

/// `hdaa_widget_parse`: what the codec said, with the function group's
/// defaults where a widget does not override them.
fn widget_parse(inp: &Inputs, r: &RawWidget) -> Widget {
    let caps = r.caps;
    let kind = WidgetKind::of(caps);
    let out_amp_cap = if caps & cap::OUT_AMP == 0 {
        0
    } else if caps & cap::AMP_OVERRIDE != 0 {
        r.out_amp_cap
    } else {
        inp.out_amp_cap
    };
    let in_amp_cap = if caps & cap::IN_AMP == 0 {
        0
    } else if caps & cap::AMP_OVERRIDE != 0 {
        r.in_amp_cap
    } else {
        inp.in_amp_cap
    };
    let converter = matches!(kind, WidgetKind::Output | WidgetKind::Input);
    let (stream_formats, pcm_size_rate, stripe_cap) = if converter {
        let (f, p) = if caps & cap::FORMAT_OVERRIDE != 0 {
            (
                if r.stream_formats != 0 {
                    r.stream_formats
                } else {
                    inp.stream_formats
                },
                if r.pcm_size_rate != 0 {
                    r.pcm_size_rate
                } else {
                    inp.pcm_size_rate
                },
            )
        } else {
            (inp.stream_formats, inp.pcm_size_rate)
        };
        let stripe = if caps & (1 << 5) != 0 {
            r.stripe_cap
        } else {
            1
        };
        (f, p, stripe)
    } else {
        (0, 0, 0)
    };
    let (pin, eapd) = match (kind, r.pin) {
        (WidgetKind::Pin, Some(p)) => {
            let eapd = (p.cap & pincap::EAPD != 0).then_some((p.eapd & 7) | 2);
            (
                Some(Pin {
                    config: p.config,
                    original: p.config,
                    cap: p.cap,
                    ctrl: p.ctrl,
                    connected: 2,
                }),
                eapd,
            )
        }
        _ => (None, None),
    };
    Widget {
        nid: r.nid,
        kind,
        caps,
        enabled: true,
        conns: r
            .conns
            .iter()
            .map(|&nid| Conn { nid, enabled: true })
            .collect(),
        selected: None,
        bind: Bind::Unbound,
        seq_mask: 0,
        oss_dev: None,
        oss_mask: 0,
        adc_monitor: false,
        imix_as_dst: false,
        was_pin: false,
        out_amp_cap,
        in_amp_cap,
        stream_formats,
        pcm_size_rate,
        eapd,
        stripe_cap,
        pin,
    }
}
