// SPDX-License-Identifier: BSD-2-Clause
//! Names: OSS device names for signal sources (`hdaa_audio_assign_names`)
//! and the sound devices' names and locations (`hdaa_pcm_probe`,
//! `hdaa_child_location`).

use alloc::format;
use alloc::string::{String, ToString};

use super::Config;
use super::model::{Bind, Dir, Location, oss};
use super::parse::defconf;
use crate::graph::WidgetKind;

/// Device names of the default configuration (`HDA_DEVS`).
pub(crate) const DEVS: [&str; 16] = [
    "Line-out",
    "Speaker",
    "Headphones",
    "CD",
    "SPDIF-out",
    "Digital-out",
    "Modem-line",
    "Modem-handset",
    "Line-in",
    "AUX",
    "Mic",
    "Telephony",
    "SPDIF-in",
    "Digital-in",
    "Res.E",
    "Other",
];

/// Colour names (`HDA_COLORS`).
pub(crate) const COLORS: [&str; 16] = [
    "Unknown", "Black", "Grey", "Blue", "Green", "Red", "Orange", "Yellow", "Purple", "Pink",
    "Res.A", "Res.B", "Res.C", "Res.D", "White", "Other",
];

/// Connectivity names (`HDA_CONNS`).
pub(crate) const CONNS: [&str; 4] = ["Jack", "None", "Fixed", "Both"];

/// Connector names (`HDA_CONNECTORS`).
pub(crate) const CONNECTORS: [&str; 16] = [
    "Unknown", "1/8", "1/4", "ATAPI", "RCA", "Optical", "Digital", "Analog", "DIN", "XLR", "RJ-11",
    "Combo", "0xc", "0xd", "0xe", "Other",
];

/// Location names (`HDA_LOCS`).
pub(crate) const LOCS: [&str; 64] = [
    "0x00",
    "Rear",
    "Front",
    "Left",
    "Right",
    "Top",
    "Bottom",
    "Rear-panel",
    "Drive-bay",
    "0x09",
    "0x0a",
    "0x0b",
    "0x0c",
    "0x0d",
    "0x0e",
    "0x0f",
    "Internal",
    "0x11",
    "0x12",
    "0x13",
    "0x14",
    "0x15",
    "0x16",
    "Riser",
    "0x18",
    "Onboard",
    "0x1a",
    "0x1b",
    "0x1c",
    "0x1d",
    "0x1e",
    "0x1f",
    "External",
    "Ext-Rear",
    "Ext-Front",
    "Ext-Left",
    "Ext-Right",
    "Ext-Top",
    "Ext-Bottom",
    "0x07",
    "0x28",
    "0x29",
    "0x2a",
    "0x2b",
    "0x2c",
    "0x2d",
    "0x2e",
    "0x2f",
    "Other",
    "0x31",
    "0x32",
    "0x33",
    "0x34",
    "0x35",
    "Other-Bott",
    "Lid-In",
    "Lid-Out",
    "0x39",
    "0x3a",
    "0x3b",
    "0x3c",
    "0x3d",
    "0x3e",
    "0x3f",
];

/// Names to try, by kind of signal source (`types` in
/// `hdaa_audio_assign_names`): line, internal microphone, external
/// microphone, CD, speaker, digital, others.
const TYPES: [&[u8]; 7] = [
    &[oss::LINE, oss::LINE1, oss::LINE2, oss::LINE3],
    &[oss::MONITOR, oss::MIC],
    &[oss::MIC, oss::MONITOR],
    &[oss::CD],
    &[oss::SPEAKER],
    &[oss::DIGITAL1, oss::DIGITAL2, oss::DIGITAL3],
    &[
        oss::LINE,
        oss::LINE1,
        oss::LINE2,
        oss::LINE3,
        oss::PHONEIN,
        oss::PHONEOUT,
        oss::VIDEO,
        oss::RADIO,
        oss::DIGITAL1,
        oss::DIGITAL2,
        oss::DIGITAL3,
        oss::MONITOR,
    ],
];

fn first_free(kind: usize, used: u32) -> Option<u8> {
    TYPES[kind]
        .iter()
        .copied()
        .find(|&d| used & oss::bit(d) == 0)
}

impl Config {
    /// `hdaa_audio_assign_names`: three passes, the surely known names
    /// first.
    pub(crate) fn assign_names(&mut self) {
        let mut used = 0u32;
        let in_pin = |c: &Self, i: usize| -> Option<bool> {
            // Some(true) for an input pin, Some(false) for an output pin.
            let w = &c.widgets[i];
            w.bind.assoc().map(|a| c.assocs[a].dir == Dir::In)
        };
        // Surely known names.
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.bind == Bind::Unbound {
                continue;
            }
            let mut usage = None;
            match w.kind {
                WidgetKind::Pin => {
                    if in_pin(self, i) != Some(true) {
                        continue;
                    }
                    let config = w.pin.map_or(0, |p| p.config);
                    let kind = match defconf::device(config) {
                        defconf::DEV_LINE_IN => Some(0),
                        defconf::DEV_MIC_IN => {
                            (defconf::connectivity(config) != defconf::CONN_JACK).then_some(1)
                        }
                        defconf::DEV_CD => Some(3),
                        defconf::DEV_SPEAKER => Some(4),
                        defconf::DEV_SPDIF_IN | defconf::DEV_DIGITAL_OTHER_IN => Some(5),
                        _ => None,
                    };
                    if let Some(k) = kind {
                        usage = first_free(k, used);
                    }
                }
                WidgetKind::Output => usage = Some(oss::PCM),
                WidgetKind::BeepGenerator => usage = Some(oss::SPEAKER),
                _ => {}
            }
            if let Some(u) = usage {
                self.widgets[i].oss_dev = Some(u);
                used |= oss::bit(u);
            }
        }
        // Semi-known names.
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.oss_dev.is_some() || w.bind == Bind::Unbound {
                continue;
            }
            if w.kind != WidgetKind::Pin || in_pin(self, i) != Some(true) {
                continue;
            }
            let config = w.pin.map_or(0, |p| p.config);
            let kind = match defconf::device(config) {
                defconf::DEV_LINE_OUT
                | defconf::DEV_SPEAKER
                | defconf::DEV_HP_OUT
                | defconf::DEV_AUX => Some(0),
                defconf::DEV_MIC_IN => Some(2),
                defconf::DEV_SPDIF_OUT | defconf::DEV_DIGITAL_OTHER_OUT => Some(5),
                _ => None,
            };
            // The C code leaves the whole pass here, not just this widget.
            let Some(k) = kind else { break };
            if let Some(u) = first_free(k, used) {
                self.widgets[i].oss_dev = Some(u);
                used |= oss::bit(u);
            }
        }
        // Others.
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.oss_dev.is_some() || w.bind == Bind::Unbound {
                continue;
            }
            if w.kind != WidgetKind::Pin || in_pin(self, i) != Some(true) {
                continue;
            }
            if let Some(u) = first_free(6, used) {
                self.widgets[i].oss_dev = Some(u);
                used |= oss::bit(u);
            }
        }
    }

    /// `hdaa_chan_formula`.
    fn chan_formula(&self, a: usize) -> String {
        let assoc = &self.assocs[a];
        let c = self.chans.get(assoc.chans[0]).map_or(0, |ch| ch.channels);
        let mut s = match c {
            1 => "mono".to_string(),
            2 if assoc.hp_redir.is_none() => String::new(),
            2 => "2.0".to_string(),
            _ => match assoc.pinset {
                0x0003 => "3.1".to_string(),
                0x0005 | 0x0011 => "4.0".to_string(),
                0x0007 | 0x0013 => "5.1".to_string(),
                0x0017 => "7.1".to_string(),
                _ => format!("{c}ch"),
            },
        };
        if assoc.hp_redir.is_some() {
            s.push_str("+HP");
        }
        s
    }

    /// `hdaa_chan_type`: the pins' device type if all agree (`Some(Some(t))`),
    /// `Some(None)` if they differ, `None` if there is none.
    fn chan_type(&self, a: usize) -> Option<Option<u8>> {
        let mut t: Option<Option<u8>> = None;
        for nid in self.assocs[a].pin_nids() {
            let Some(w) = self.widget(nid) else { continue };
            if !w.enabled || w.kind != WidgetKind::Pin {
                continue;
            }
            let t1 = defconf::device(w.pin.map_or(0, |p| p.config));
            match t {
                None => t = Some(Some(t1)),
                Some(Some(p)) if p != t1 => return Some(None),
                _ => {}
            }
        }
        t
    }

    /// `hdaa_pcm_probe`'s description: the codec name and, in
    /// parentheses, location, kind, channel layout and device type.
    pub(crate) fn pcm_name(&self, pi: usize) -> String {
        let pcm = &self.pcms[pi];
        let loc_of = |a: usize| self.assocs[a].location;
        let l1 = match (pcm.play, pcm.rec) {
            (Some(p), _) => loc_of(p),
            (None, Some(r)) => loc_of(r),
            (None, None) => Location::Unset,
        };
        let l2 = pcm.rec.map_or(l1, loc_of);
        let mut loc = if l1 == l2 { l1 } else { Location::Mixed };
        if let Location::At(n) = loc
            && LOCS[usize::from(n)].starts_with('0')
        {
            loc = Location::Mixed;
        }
        let (mut chans1, mut chans2) = (String::new(), String::new());
        let (mut t1, mut t2) = (None, None);
        if let Some(p) = pcm.play {
            chans1 = self.chan_formula(p);
            t1 = self.chan_type(p);
        }
        if let Some(r) = pcm.rec {
            chans2 = self.chan_formula(r);
            t2 = self.chan_type(r);
        }
        if !chans1.is_empty() || !chans2.is_empty() {
            if chans1.is_empty() && pcm.play.is_some() {
                chans1 = "2.0".to_string();
            } else if chans2.is_empty() && pcm.rec.is_some() {
                chans2 = "2.0".to_string();
            }
            if chans1 == chans2 {
                chans2.clear();
            }
        }
        let t = match (t1, t2) {
            (None, t2) => t2,
            (t1, None) => t1,
            (t1, t2) if t1 == t2 => t1,
            _ => Some(None),
        };
        let t = if pcm.digital != 0 { Some(None) } else { t };
        let kind = match pcm.digital {
            7 => "HDMI/DP",
            5 => "DisplayPort",
            3 => "HDMI",
            0 => "Analog",
            _ => "Digital",
        };
        let mut s = format!("{} (", self.codec_name);
        if let Location::At(n) = loc {
            s.push_str(LOCS[usize::from(n)]);
            s.push(' ');
        }
        s.push_str(kind);
        if !chans1.is_empty() {
            s.push(' ');
            s.push_str(&chans1);
        }
        if !chans2.is_empty() {
            s.push('/');
            s.push_str(&chans2);
        }
        if let Some(Some(t)) = t {
            s.push(' ');
            s.push_str(DEVS[usize::from(t)]);
        }
        s.push(')');
        s
    }

    /// `hdaa_child_location`: `nid=` and the pins of the playback then the
    /// recording association.
    pub(crate) fn pcm_location(&self, pi: usize) -> String {
        let pcm = &self.pcms[pi];
        let mut s = String::from("nid=");
        let mut first = true;
        for a in [pcm.play, pcm.rec].into_iter().flatten() {
            for nid in self.assocs[a].pin_nids() {
                if !first {
                    s.push(',');
                }
                s.push_str(&nid.to_string());
                first = false;
            }
        }
        s
    }
}
