// SPDX-License-Identifier: BSD-2-Clause
//! The text FreeBSD's `hdaa` shows under `dev.hdaa.N`: a node's capabilities
//! (`nidN`), a pin's configuration (`nidN_config`, `nidN_original`), the
//! quirk list (`config`), and the general purpose pins' state and
//! configuration (`gpi_state`, `gpio_state`, `gpio_config`, `gpo_state`).
//!
//! The formats are FreeBSD's (`hdaa_sysctl_caps`, `hdaa_dump_pin_sb`,
//! `hdaa_dump_amp_sb`, `hdaa_dump_audio_formats_sb`, `hdaa_sysctl_config`,
//! `hdaa_sysctl_quirks`, and the `gpio` handlers), so that a tool written
//! for one reads the other.

use alloc::format;
use alloc::string::String;
use core::fmt::Write as _;

use super::model::{Widget, oss};
use super::names::{COLORS, CONNECTORS, CONNS, DEVS, LOCS};
use super::parse::{defconf, pincap};
use super::{Config, quirk};
use crate::graph::WidgetKind;

/// The quirk names and bits, in the order FreeBSD lists them
/// (`hdaa_quirks_tab`).
const QUIRKS: [(&str, u32); 14] = [
    ("softpcmvol", quirk::SOFT_PCM_VOLUME),
    ("fixedrate", quirk::FIXED_RATE),
    ("forcestereo", quirk::FORCE_STEREO),
    ("eapdinv", quirk::EAPD_INVERTED),
    ("senseinv", quirk::SENSE_INVERTED),
    ("ivref50", quirk::IVREF50),
    ("ivref80", quirk::IVREF80),
    ("ivref100", quirk::IVREF100),
    ("ovref50", quirk::OVREF50),
    ("ovref80", quirk::OVREF80),
    ("ovref100", quirk::OVREF100),
    ("ivref", quirk::IVREF),
    ("ovref", quirk::OVREF),
    ("vref", quirk::IVREF | quirk::OVREF),
];

/// What a general purpose pin's configuration can ask for
/// (`HDA_GPIO_ACTIONS`).
const GPIO_ACTIONS: [&str; 8] = [
    "keep", "set", "clear", "disable", "input", "0x05", "0x06", "0x07",
];

/// The quirks in force, as the `config` value shows them: the names whose
/// bits are set, comma separated.
#[must_use]
pub fn quirks_text(quirks: u32) -> String {
    let mut out = String::new();
    for (name, bit) in QUIRKS {
        if quirks & bit != 0 {
            if !out.is_empty() {
                out.push(',');
            }
            out.push_str(name);
        }
    }
    out
}

/// A pin's default configuration in words (`nidN_config`).
#[must_use]
pub fn pin_config_text(conf: u32) -> String {
    format!(
        "{conf:#010x} as={} seq={} device={} conn={} ctype={} loc={} color={} misc={}",
        defconf::association(conf),
        defconf::sequence(conf),
        DEVS[usize::from(defconf::device(conf))],
        CONNS[usize::from(defconf::connectivity(conf))],
        CONNECTORS[((conf >> 16) & 0xf) as usize],
        LOCS[usize::from(defconf::location(conf))],
        COLORS[((conf >> 12) & 0xf) as usize],
        defconf::misc(conf),
    )
}

/// What the general purpose pins' configuration asks for, one word per
/// pin (`gpio_config`, `gpo_config`): `0=keep 1=set ...`.
#[must_use]
pub fn gpio_config_text(config: u32, count: u32) -> String {
    let mut out = String::new();
    for i in 0..count.min(10) {
        if i != 0 {
            out.push(' ');
        }
        let action = (config >> (i * 3)) & 7;
        let _ = write!(out, "{i}={}", GPIO_ACTIONS[action as usize]);
    }
    out
}

/// The input pins' states (`gpi_state`, `gpo_state`): `0=1 1=0 ...`.
#[must_use]
pub fn bits_text(data: u32, count: u32) -> String {
    let mut out = String::new();
    for i in 0..count.min(32) {
        if i != 0 {
            out.push(' ');
        }
        let _ = write!(out, "{i}={}", (data >> i) & 1);
    }
    out
}

/// The bidirectional pins' states (`gpio_state`): `0=disabled 1=input(0)
/// 2=output(1) ...`.
#[must_use]
pub fn gpio_state_text(data: u32, enable: u32, direction: u32, count: u32) -> String {
    let mut out = String::new();
    for i in 0..count.min(32) {
        if i != 0 {
            out.push(' ');
        }
        if enable & (1 << i) == 0 {
            let _ = write!(out, "{i}=disabled");
        } else {
            let way = if (direction >> i) & 1 != 0 {
                "out"
            } else {
                "in"
            };
            let _ = write!(out, "{i}={way}put({})", (data >> i) & 1);
        }
    }
    out
}

/// The amplifier line of a node (`hdaa_dump_amp_sb`).
fn amp_line(out: &mut String, cap: u32, banner: &str) {
    let offset = (cap & 0x7f) as i32;
    let step = ((cap >> 8) & 0x7f) as i32;
    let size = ((cap >> 16) & 0x7f) as i32;
    let _ = writeln!(
        out,
        "     {banner} amp: {cap:#010x} mute={} step={step} size={size} offset={offset} ({:+}/{:+}dB)",
        cap >> 31,
        ((0 - offset) * (size + 1)) / 4,
        ((step - offset) * (size + 1)) / 4,
    );
}

/// The converter's formats (`hdaa_dump_audio_formats_sb`).
fn format_lines(out: &mut String, formats: u32, sizes: u32) {
    if formats != 0 {
        let _ = write!(out, "     Stream cap: {formats:#010x}");
        if formats & 4 != 0 {
            out.push_str(" AC3");
        }
        if formats & 2 != 0 {
            out.push_str(" FLOAT32");
        }
        if formats & 1 != 0 {
            out.push_str(" PCM");
        }
        out.push('\n');
    }
    if sizes != 0 {
        let _ = write!(out, "        PCM cap: {sizes:#010x}");
        for (bit, name) in [
            (16, " 8"),
            (17, " 16"),
            (18, " 20"),
            (19, " 24"),
            (20, " 32"),
        ] {
            if sizes & (1 << bit) != 0 {
                out.push_str(name);
            }
        }
        out.push_str(" bits,");
        for (bit, name) in [
            (0, " 8"),
            (1, " 11"),
            (2, " 16"),
            (3, " 22"),
            (4, " 32"),
            (5, " 44"),
        ] {
            if sizes & (1 << bit) != 0 {
                out.push_str(name);
            }
        }
        out.push_str(" 48");
        for (bit, name) in [(7, " 88"), (8, " 96"), (9, " 176"), (10, " 192")] {
            if sizes & (1 << bit) != 0 {
                out.push_str(name);
            }
        }
        out.push_str(" KHz\n");
    }
}

impl Config {
    /// A widget's name: its type, and for a pin its device and connector
    /// (`hdaa_widget_postprocess`).
    #[must_use]
    pub fn widget_name(&self, w: &Widget) -> String {
        let kind = match w.kind {
            WidgetKind::Output => "audio output",
            WidgetKind::Input => "audio input",
            WidgetKind::Mixer => "audio mixer",
            WidgetKind::Selector => "audio selector",
            WidgetKind::Pin => "pin",
            WidgetKind::Power => "power widget",
            WidgetKind::VolumeKnob => "volume widget",
            WidgetKind::BeepGenerator => "beep widget",
            WidgetKind::Vendor => "vendor widget",
            WidgetKind::Reserved(_) => "unknown type",
        };
        let mut name = String::from(kind);
        if w.kind == WidgetKind::Pin {
            let conf = w.pin.map_or(0, |p| p.config);
            let conn = defconf::connectivity(conf);
            let color = (conf >> 12) & 0xf;
            let _ = write!(name, ": {} (", DEVS[usize::from(defconf::device(conf))]);
            if conn == 0 && color != 0 && color != 15 {
                name.push_str(COLORS[color as usize]);
                name.push(' ');
            }
            name.push_str(CONNS[usize::from(conn)]);
            name.push(')');
        }
        name
    }

    /// What `sysctl dev.hdaa.N.nidM` shows (`hdaa_sysctl_caps`); `None` if
    /// the node is not one of the function group's.
    #[must_use]
    pub fn widget_text(&self, nid: u8) -> Option<String> {
        let w = self.widget(nid)?;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{}{}",
            self.widget_name(w),
            if w.enabled { "" } else { " [DISABLED]" }
        );
        let _ = write!(out, "     Widget cap: {:#010x}", w.caps);
        if w.caps & 0x0ee1 != 0 {
            if w.caps & (1 << 11) != 0 {
                out.push_str(" LRSWAP");
            }
            if w.caps & (1 << 10) != 0 {
                out.push_str(" PWR");
            }
            if w.caps & (1 << 9) != 0 {
                out.push_str(" DIGITAL");
            }
            if w.caps & (1 << 7) != 0 {
                out.push_str(" UNSOL");
            }
            if w.caps & (1 << 6) != 0 {
                out.push_str(" PROC");
            }
            if w.caps & (1 << 5) != 0 {
                let stripe = u32::from(w.stripe_cap).max(1);
                let _ = write!(out, " STRIPE(x{})", 1u32 << (31 - stripe.leading_zeros()));
            }
            let channels = w.channel_count_field();
            if channels == 1 {
                out.push_str(" STEREO");
            } else if channels > 1 {
                let _ = write!(out, " {}CH", channels + 1);
            }
        }
        out.push('\n');
        if let Some(a) = w.bind.assoc() {
            let _ = writeln!(out, "    Association: {a} ({:#06x})", w.seq_mask);
        } else if w.bind == super::model::Bind::Any {
            let _ = writeln!(out, "    Association: -2 ({:#06x})", w.seq_mask);
        }
        if w.oss_mask != 0 || w.oss_dev.is_some() {
            let _ = write!(out, "            OSS: ");
            let mut first = true;
            for d in 0..oss::COUNT as u8 {
                if w.oss_mask & oss::bit(d) != 0 {
                    if !first {
                        out.push_str(", ");
                    }
                    out.push_str(oss::NAMES[usize::from(d)]);
                    first = false;
                }
            }
            if let Some(d) = w.oss_dev {
                let _ = write!(out, " ({})", oss::NAMES[usize::from(d)]);
            }
            out.push('\n');
        }
        if matches!(w.kind, WidgetKind::Output | WidgetKind::Input) {
            format_lines(&mut out, w.stream_formats, w.pcm_size_rate);
        } else if let Some(p) = w.pin {
            let _ = write!(out, "        Pin cap: {:#010x}", p.cap);
            for (bit, name) in [
                (0, " ISC"),
                (1, " TRQD"),
                (2, " PDC"),
                (3, " HP"),
                (4, " OUT"),
                (5, " IN"),
                (6, " BAL"),
                (7, " HDMI"),
            ] {
                if p.cap & (1 << bit) != 0 {
                    out.push_str(name);
                }
            }
            if p.cap & 0xff00 != 0 {
                out.push_str(" VREF[");
                for (bit, name) in [
                    (9, " 50"),
                    (12, " 80"),
                    (13, " 100"),
                    (10, " GROUND"),
                    (8, " HIZ"),
                ] {
                    if p.cap & (1 << bit) != 0 {
                        out.push_str(name);
                    }
                }
                out.push_str(" ]");
            }
            if p.cap & pincap::EAPD != 0 {
                out.push_str(" EAPD");
            }
            if p.cap & pincap::DISPLAY_PORT != 0 {
                out.push_str(" DP");
            }
            if p.cap & (1 << 27) != 0 {
                out.push_str(" HBR");
            }
            out.push('\n');
            let _ = writeln!(out, "     Pin config: {}", pin_config_text(p.config));
            let _ = write!(out, "    Pin control: {:#010x}", p.ctrl);
            if p.ctrl & 0x80 != 0 {
                out.push_str(" HP");
            }
            if p.ctrl & 0x20 != 0 {
                out.push_str(" IN");
            }
            if p.ctrl & 0x40 != 0 {
                out.push_str(" OUT");
            }
            let vref = p.ctrl & 7;
            if w.caps & (1 << 9) != 0 {
                if vref == 3 {
                    out.push_str(" HBR");
                } else if vref != 0 {
                    out.push_str(" EPTs");
                }
            } else if vref != 0 {
                out.push_str(" VREFs");
            }
            out.push('\n');
        }
        if let Some(e) = w.eapd {
            let _ = writeln!(
                out,
                "           EAPD: {e:#010x}{}{}{}",
                if e & 4 != 0 { " LRSWAP" } else { "" },
                if e & 2 != 0 { " EAPD" } else { "" },
                if e & 1 != 0 { " BTL" } else { "" },
            );
        }
        if w.caps & (1 << 2) != 0 && w.out_amp_cap != 0 {
            amp_line(&mut out, w.out_amp_cap, "Output");
        }
        if w.caps & (1 << 1) != 0 && w.in_amp_cap != 0 {
            amp_line(&mut out, w.in_amp_cap, " Input");
        }
        if !w.conns.is_empty() {
            let _ = writeln!(out, "    Connections: {}", w.conns.len());
        }
        for (j, c) in w.conns.iter().enumerate() {
            let from = self.widget(c.nid);
            let _ = write!(
                out,
                "          + {}<- nid={} [{}]",
                if c.enabled { "" } else { "[DISABLED] " },
                c.nid,
                from.map_or_else(|| String::from("GHOST!"), |f| self.widget_name(f)),
            );
            match from {
                None => out.push_str(" [UNKNOWN]"),
                Some(f) if !f.enabled => out.push_str(" [DISABLED]"),
                Some(_) => {}
            }
            if w.conns.len() > 1 && w.selected == Some(j) && w.kind != WidgetKind::Mixer {
                out.push_str(" (selected)");
            }
            out.push('\n');
        }
        Some(out)
    }
}
