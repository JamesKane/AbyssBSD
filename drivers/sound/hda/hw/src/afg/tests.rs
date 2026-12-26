// SPDX-License-Identifier: BSD-2-Clause
//! Tests: the configuration against what FreeBSD 15.1 made of a Realtek
//! ALC1220 (Gigabyte X870E, subsystem 0x1458a0c3), and individual passes on
//! small graphs.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use std::collections::BTreeMap;

use super::*;
use crate::graph::WidgetKind;

/// What FreeBSD's `sysctl dev.hdaa.2`, `dev.pcm.8..10` and `mixer` printed.
const DUMP: &str = include_str!("../../../../../../tests/corpus/x870e/freebsd/alc1220-full.txt");

/// What FreeBSD printed for the NVIDIA and ATI HDMI codecs of the same machine (`sysctl dev.hdaa.0`,
/// `dev.hdaa.1`, `dev.pcm.0..7`, `mixer`).
const HDMI_DUMP: &str = include_str!("../../../../../../tests/corpus/x870e/freebsd/hdmi-full.txt");

/// What FreeBSD 15.2 printed for the Realtek and Intel codecs of a Dell OptiPlex 3060 (`sysctl
/// dev.hdaa`, `dev.pcm`, `mixer`).
const DELL_DUMP: &str = include_str!("../../../../../../tests/corpus/opt3060/freebsd/hda-full.txt");

/// The same machine's Realtek codec after `sysctl dev.hdaa.0.nid33_config="as=2 seq=15"` and
/// `dev.hdaa.0.reconfig=1`, with headphones plugged into that jack: what `pin_groups` does.
const DELL_HEADPHONES_DUMP: &str =
    include_str!("../../../../../../tests/corpus/opt3060/freebsd/hda-headphones.txt");

/// One codec of a dump: where its widgets are, and which sound devices it made.
struct Fx {
    text: &'static str,
    /// The `### ` section its widgets are in.
    section: &'static str,
    /// What a widget line starts with (`dev.hdaa.2.nid`).
    prefix: &'static str,
    codec_id: u32,
    subsystem: u32,
    name: &'static str,
    /// The `dev.pcm` units it made.
    pcms: core::ops::RangeInclusive<u32>,
    /// How many mixers of the dump belong to codecs before it.
    mixers_before: usize,
}

const FIXTURES: [Fx; 6] = [
    Fx {
        text: DUMP,
        section: "hdaa2",
        prefix: "dev.hdaa.2.nid",
        codec_id: 0x10ec_1220,
        subsystem: 0x1458_a0c3,
        name: "Realtek ALC1220",
        pcms: 8..=10,
        mixers_before: 0,
    },
    Fx {
        text: HDMI_DUMP,
        section: "hdaa0",
        prefix: "dev.hdaa.0.nid",
        codec_id: 0x10de_00a5,
        subsystem: 0x1462_5137,
        name: "NVIDIA (0x00a5)",
        pcms: 0..=3,
        mixers_before: 0,
    },
    Fx {
        text: HDMI_DUMP,
        section: "hdaa1",
        prefix: "dev.hdaa.1.nid",
        codec_id: 0x1002_aa01,
        subsystem: 0x00aa_0100,
        name: "ATI R6xx",
        pcms: 4..=7,
        mixers_before: 4,
    },
    Fx {
        text: DELL_DUMP,
        section: "hdaa0",
        prefix: "dev.hdaa.0.nid",
        codec_id: 0x10ec_0255,
        // Not the machine's own, 0x1028085c: its pins as the firmware groups them.
        subsystem: 0,
        name: "Realtek ALC255",
        pcms: 0..=0,
        mixers_before: 0,
    },
    Fx {
        text: DELL_DUMP,
        section: "hdaa1",
        prefix: "dev.hdaa.1.nid",
        codec_id: 0x8086_280b,
        subsystem: 0x8086_0101,
        name: "Intel Kaby Lake",
        pcms: 1..=1,
        mixers_before: 1,
    },
    Fx {
        text: DELL_HEADPHONES_DUMP,
        section: "hdaa0",
        prefix: "dev.hdaa.0.nid",
        codec_id: 0x10ec_0255,
        subsystem: 0x1028_085c,
        name: "Realtek ALC255",
        pcms: 0..=0,
        mixers_before: 0,
    },
];

/// The lines of the `### name` section.
fn section<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut on = false;
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("### ") {
            on = h.trim() == name;
            continue;
        }
        if on {
            out.push(line);
        }
    }
    out
}

/// One widget as the dump shows it after the passes.
#[derive(Debug, Default)]
struct Shown {
    /// The widest stripe the capability line names, 0 for none.
    stripe: u8,
    type_name: String,
    disabled: bool,
    caps: u32,
    assoc: Option<(i32, u32)>,
    oss: Option<(Vec<String>, Option<String>)>,
    pin_cap: Option<u32>,
    pin_ctrl: Option<u32>,
    pin_original: Option<u32>,
    eapd: Option<u32>,
    out_amp: Option<u32>,
    in_amp: Option<u32>,
    stream_cap: Option<u32>,
    pcm_cap: Option<u32>,
    /// `(nid, disabled, selected)` per connection.
    conns: Vec<(u8, bool, bool)>,
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap()
}

/// The codec's widgets, by node number.
fn parse_dump(fx: &Fx) -> BTreeMap<u8, Shown> {
    let mut out: BTreeMap<u8, Shown> = BTreeMap::new();
    let mut cur: Option<u8> = None;
    for line in section(fx.text, fx.section) {
        if let Some(rest) = line.strip_prefix(fx.prefix) {
            let (num, tail) = rest.split_once(':').unwrap();
            if let Some(n) = num.strip_suffix("_original") {
                let nid: u8 = n.parse().unwrap();
                let conf = tail.split_whitespace().next().unwrap();
                out.entry(nid).or_default().pin_original = Some(hex(conf));
                continue;
            }
            if num.ends_with("_config") {
                continue;
            }
            let nid: u8 = num.parse().unwrap();
            let s = out.entry(nid).or_default();
            let tail = tail.trim();
            s.disabled = tail.ends_with("[DISABLED]");
            let tail = tail.trim_end_matches("[DISABLED]").trim();
            s.type_name = tail.split(':').next().unwrap().to_string();
            cur = Some(nid);
            continue;
        }
        let Some(nid) = cur else { continue };
        let s = out.get_mut(&nid).unwrap();
        let t = line.trim();
        if let Some(v) = t.strip_prefix("Widget cap:") {
            s.caps = hex(v.split_whitespace().next().unwrap());
            s.stripe = v
                .split("STRIPE(x")
                .nth(1)
                .and_then(|t| t.split(')').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
        } else if let Some(v) = t.strip_prefix("Association:") {
            let mut it = v.split_whitespace();
            let a: i32 = it.next().unwrap().parse().unwrap();
            let m = hex(it.next().unwrap().trim_matches(|c| c == '(' || c == ')'));
            s.assoc = Some((a, m));
        } else if let Some(v) = t.strip_prefix("OSS:") {
            let (names, dev) = match v.split_once('(') {
                Some((n, d)) => (n, Some(d.trim_end_matches(')').trim().to_string())),
                None => (v, None),
            };
            let names = names
                .split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect();
            s.oss = Some((names, dev));
        } else if let Some(v) = t.strip_prefix("Pin cap:") {
            s.pin_cap = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("Pin control:") {
            s.pin_ctrl = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("EAPD:") {
            s.eapd = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("Output amp:") {
            s.out_amp = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("Input amp:") {
            s.in_amp = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("Stream cap:") {
            s.stream_cap = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("PCM cap:") {
            s.pcm_cap = Some(hex(v.split_whitespace().next().unwrap()));
        } else if let Some(v) = t.strip_prefix("+ ") {
            let disabled = v.starts_with("[DISABLED]");
            let nid: u8 = v
                .split("nid=")
                .nth(1)
                .unwrap()
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap()
                .parse()
                .unwrap();
            s.conns.push((nid, disabled, v.contains("(selected)")));
        }
    }
    out
}

/// The function group's inputs, rebuilt from the dump.
///
/// Assumptions, where the dump does not say:
/// - the pin control found at attach had only the input-enable bit (what
///   the pins FreeBSD left alone still show, e.g. nid 23), so the dump's
///   output, headphone and reference-voltage bits are what the passes set;
/// - the beep input (nid 29) was a pin before the Realtek patch made it a
///   beep widget; the dump shows its patched capabilities;
/// - the function group's default formats are the converters' (every
///   widget here overrides them, so nothing depends on it).
fn inputs_from_dump() -> Inputs {
    inputs_from(&FIXTURES[0])
}

fn inputs_from(fx: &Fx) -> Inputs {
    let shown = parse_dump(fx);
    let first = *shown.keys().next().unwrap();
    let last = *shown.keys().last().unwrap();
    let mut widgets = Vec::new();
    for nid in first..=last {
        let s = &shown[&nid];
        let mut caps = s.caps;
        let mut r = RawWidget {
            nid,
            caps,
            ..RawWidget::default()
        };
        if s.type_name == "beep widget" && s.pin_cap.is_some() {
            caps = (caps & !(0xf << 20)) | (4 << 20);
            r.caps = caps;
        }
        r.conns = s.conns.iter().map(|c| c.0).collect();
        r.out_amp_cap = s.out_amp.unwrap_or(0);
        r.in_amp_cap = s.in_amp.unwrap_or(0);
        r.stream_formats = s.stream_cap.unwrap_or(0);
        r.pcm_size_rate = s.pcm_cap.unwrap_or(0);
        r.stripe_cap = s.stripe;
        if let Some(cap) = s.pin_cap {
            r.pin = Some(RawPin {
                config: s.pin_original.unwrap(),
                cap,
                // A disabled pin keeps what it was found with; the others were found listening
                // at most.
                ctrl: if s.disabled {
                    s.pin_ctrl.unwrap_or(0)
                } else {
                    s.pin_ctrl.unwrap_or(0) & 0x20
                },
                eapd: s.eapd.unwrap_or(0),
            });
        }
        widgets.push(r);
    }
    Inputs {
        afg: 1,
        codec_id: fx.codec_id,
        subsystem: fx.subsystem,
        card_id: fx.subsystem,
        codec_name: fx.name.to_string(),
        stream_formats: shown.values().find_map(|s| s.stream_cap).unwrap(),
        pcm_size_rate: shown.values().find_map(|s| s.pcm_cap).unwrap(),
        out_amp_cap: 0,
        in_amp_cap: 0,
        widgets,
    }
}

fn oss_names(mask: u32) -> Vec<String> {
    (0..oss::COUNT as u8)
        .filter(|&d| mask & oss::bit(d) != 0)
        .map(|d| oss::NAMES[usize::from(d)].to_string())
        .collect()
}

#[test]
fn widgets_match_the_dump() {
    for fx in &FIXTURES {
        widgets_match(fx);
    }
}

fn widgets_match(fx: &Fx) {
    let inp = inputs_from(fx);
    let cfg = Config::build(&inp);
    let shown = parse_dump(fx);
    let mut bad: Vec<String> = Vec::new();
    for (nid, s) in &shown {
        let w = cfg.widget(*nid).unwrap();
        if w.enabled == s.disabled {
            bad.push(format!(
                "nid{nid}: enabled={} but dump disabled={}",
                w.enabled, s.disabled
            ));
        }
        let assoc = match w.bind {
            Bind::Unbound => None,
            Bind::Any => Some((-2, w.seq_mask)),
            Bind::Assoc(a) => Some((a as i32, w.seq_mask)),
        };
        let want = s.assoc;
        if assoc.map(|(a, m)| (a, u32::from(m))) != want {
            bad.push(format!("nid{nid}: association {assoc:?}, dump {want:?}"));
        }
        let oss = (w.oss_mask != 0 || w.oss_dev.is_some()).then(|| {
            (
                oss_names(w.oss_mask),
                w.oss_dev.map(|d| oss::NAMES[usize::from(d)].to_string()),
            )
        });
        if oss != s.oss {
            bad.push(format!("nid{nid}: OSS {oss:?}, dump {:?}", s.oss));
        }
        if w.conns.len() != s.conns.len() {
            bad.push(format!(
                "nid{nid}: {} connections, dump {}",
                w.conns.len(),
                s.conns.len()
            ));
            continue;
        }
        for (j, (c, (cn, dis, sel))) in w.conns.iter().zip(&s.conns).enumerate() {
            let selected =
                w.conns.len() > 1 && w.kind != WidgetKind::Mixer && w.selected == Some(j);
            if c.nid != *cn || c.enabled == *dis || selected != *sel {
                bad.push(format!(
                    "nid{nid} conn {j}: nid {} enabled {} selected {selected}; dump nid {cn} disabled {dis} selected {sel}",
                    c.nid, c.enabled
                ));
            }
        }
        if let Some(c) = s.pin_ctrl {
            let got = w.pin.map(|p| p.ctrl);
            if got != Some(c) {
                bad.push(format!("nid{nid}: pin control {got:x?}, dump {c:#x}"));
            }
        }
        if s.eapd.is_some() != w.eapd.is_some() {
            bad.push(format!("nid{nid}: eapd {:?}, dump {:?}", w.eapd, s.eapd));
        }
    }
    assert!(
        bad.is_empty(),
        "{}: {} differences:\n{}",
        fx.name,
        bad.len(),
        bad.join("\n")
    );
}

/// `dev.pcm.N.%desc`, `%location` and whether it records.
fn pcm_dump(fx: &Fx) -> Vec<(String, String, bool, bool)> {
    let mut out = Vec::new();
    for n in fx.pcms.clone() {
        let get = |suffix: &str| {
            fx.text
                .lines()
                .find_map(|l| l.strip_prefix(&format!("dev.pcm.{n}.{suffix}: ")))
                .map(ToString::to_string)
        };
        let name = get("%desc").unwrap();
        let loc = get("%location").unwrap();
        out.push((
            name,
            loc,
            get("play.vchans").is_some(),
            get("rec.vchans").is_some(),
        ));
    }
    out
}

#[test]
fn sound_devices_match_the_dump() {
    for fx in &FIXTURES {
        sound_devices_match(fx);
    }
}

fn sound_devices_match(fx: &Fx) {
    let cfg = Config::build(&inputs_from(fx));
    let want = pcm_dump(fx);
    assert_eq!(
        cfg.pcms.len(),
        want.len(),
        "{}: number of sound devices",
        fx.name
    );
    for (p, (name, loc, play, rec)) in cfg.pcms.iter().zip(&want) {
        assert_eq!(&p.name, name);
        assert_eq!(&p.location, loc);
        assert_eq!(p.play.is_some(), *play, "{name}: playback");
        assert_eq!(p.rec.is_some(), *rec, "{name}: recording");
    }
}

#[test]
fn mixers_match_the_dump() {
    for fx in &FIXTURES {
        mixers_match(fx);
    }
}

fn mixers_match(fx: &Fx) {
    let cfg = Config::build(&inputs_from(fx));
    let mut want: Vec<Vec<(String, u8, bool, bool)>> = Vec::new();
    for line in section(fx.text, "mixers") {
        if line.contains(":mixer:") {
            want.push(Vec::new());
            continue;
        }
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        // The sound core's own tone controls, not the codec's (stock 15.2 lists them).
        if matches!(name.trim(), "bass" | "treble") {
            continue;
        }
        let level: f64 = rest.split(':').next().unwrap().trim().parse().unwrap();
        let level = (level * 100.0).round() as u8;
        want.last_mut().unwrap().push((
            name.trim().to_string(),
            level,
            rest.contains("rec"),
            rest.contains("rec src"),
        ));
    }
    let want = &want[fx.mixers_before..fx.mixers_before + cfg.pcms.len()];
    assert_eq!(want.len(), cfg.pcms.len());
    for (p, want) in cfg.pcms.iter().zip(want) {
        let m = &p.mixer;
        let mut got: Vec<(String, u8, bool, bool)> = Vec::new();
        for d in 0..oss::COUNT as u8 {
            if m.devs & oss::bit(d) != 0 {
                got.push((
                    oss::NAMES[usize::from(d)].to_string(),
                    m.level[usize::from(d)].0,
                    m.rec_devs & oss::bit(d) != 0,
                    m.rec_src & oss::bit(d) != 0,
                ));
                assert_eq!(m.level[usize::from(d)].0, m.level[usize::from(d)].1);
            }
        }
        assert_eq!(&got, want, "{} {}", fx.name, p.name);
    }
}

// Small graphs ------------------------------------------------------------

const PIN_CAP_OUT: u32 = 1 << 4;
const PIN_CAP_IN: u32 = 1 << 5;
const PIN_CAP_HP: u32 = 1 << 3;
const PIN_CAP_HDMI: u32 = 1 << 7;
const PIN_CAP_PRESENCE: u32 = 1 << 2;

/// A pin default configuration.
fn conf(device: u32, assoc: u32, seq: u32, connectivity: u32, location: u32) -> u32 {
    (connectivity << 30) | (location << 24) | (device << 20) | (assoc << 4) | seq
}

fn pin(nid: u8, config: u32, cap: u32, conns: &[u8]) -> RawWidget {
    RawWidget {
        nid,
        // A pin with a connection list, stereo.
        caps: (4 << 20) | 0x101,
        conns: conns.to_vec(),
        pin: Some(RawPin {
            config,
            cap,
            ctrl: 0,
            eapd: 0,
        }),
        ..RawWidget::default()
    }
}

fn dac(nid: u8) -> RawWidget {
    RawWidget {
        nid,
        // Stereo, overrides formats.
        caps: 0x11,
        stream_formats: 1,
        pcm_size_rate: 0x000e_07e0,
        ..RawWidget::default()
    }
}

fn adc(nid: u8, conns: &[u8]) -> RawWidget {
    RawWidget {
        nid,
        caps: (1 << 20) | 0x111,
        conns: conns.to_vec(),
        stream_formats: 1,
        pcm_size_rate: 0x000e_07e0,
        ..RawWidget::default()
    }
}

fn mixer(nid: u8, conns: &[u8]) -> RawWidget {
    RawWidget {
        nid,
        caps: (2 << 20) | 0x101,
        conns: conns.to_vec(),
        ..RawWidget::default()
    }
}

fn selector(nid: u8, conns: &[u8]) -> RawWidget {
    RawWidget {
        nid,
        caps: (3 << 20) | 0x101,
        conns: conns.to_vec(),
        ..RawWidget::default()
    }
}

fn inputs(widgets: Vec<RawWidget>) -> Inputs {
    Inputs {
        afg: 1,
        codec_id: 0x1234_5678,
        subsystem: 0,
        card_id: 0,
        codec_name: "Test codec".to_string(),
        stream_formats: 1,
        pcm_size_rate: 0x000e_07e0,
        out_amp_cap: 0,
        in_amp_cap: 0,
        widgets,
    }
}

const LINE_OUT: u32 = 0;
const HP_OUT: u32 = 2;
const SPDIF_OUT: u32 = 4;
const LINE_IN: u32 = 8;
const MIC_IN: u32 = 10;
const JACK: u32 = 0;
const NONE: u32 = 1;
const REAR: u32 = 1;

#[test]
fn a_duplicate_sequence_disables_the_association() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        pin(3, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
        pin(4, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
    ]));
    assert_eq!(cfg.assocs.len(), 1);
    assert!(!cfg.assocs[0].enabled);
    assert!(cfg.pcms.is_empty());
}

#[test]
fn a_pin_with_the_wrong_direction_disables_the_association() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        pin(3, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
        pin(4, conf(LINE_IN, 1, 1, JACK, REAR), PIN_CAP_IN, &[]),
    ]));
    assert!(!cfg.assocs[0].enabled);
}

#[test]
fn hdmi_pins_with_the_same_sequence_take_the_next_free_slot() {
    let hdmi_pin = |nid, dac| {
        let mut p = pin(
            nid,
            conf(SPDIF_OUT, 2, 0, JACK, REAR),
            PIN_CAP_OUT | PIN_CAP_HDMI,
            &[dac],
        );
        p.caps |= 1 << 9;
        p
    };
    let mut d2 = dac(2);
    d2.caps |= 1 << 9;
    let mut d3 = dac(3);
    d3.caps |= 1 << 9;
    let cfg = Config::build(&inputs(vec![d2, d3, hdmi_pin(4, 2), hdmi_pin(5, 3)]));
    let a = &cfg.assocs[0];
    assert!(a.enabled);
    assert_eq!((a.pins[0], a.pins[1]), (4, 5));
    assert_eq!(a.digital, 3);
    assert_eq!((a.dacs[0][0], a.dacs[0][1]), (2, 3));
    // Two stereo pins make the "3.1" layout of `hdaa_chan_formula`.
    assert_eq!(cfg.pcms[0].name, "Test codec (Rear HDMI 3.1)");
}

#[test]
fn headphones_on_sequence_15_share_the_first_pin_converter() {
    // Line-out (seq 0) and headphones (seq 15) both reach converters 2 and 3.
    let cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        pin(4, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2, 3]),
        pin(
            5,
            conf(HP_OUT, 1, 15, JACK, REAR),
            PIN_CAP_OUT | PIN_CAP_HP,
            &[2, 3],
        ),
    ]));
    let a = &cfg.assocs[0];
    assert!(a.enabled);
    assert_eq!(a.hp_redir, Some(0));
    assert!(!a.fake_redir);
    assert_eq!((a.dacs[0][0], a.dacs[0][15]), (2, 2));
    assert_eq!(cfg.path(0, 15), vec![5, 2]);
    // The headphone pin is the one to sense, and redirects.
    let sense = cfg.jack_sense_candidates();
    assert!(
        sense.is_empty(),
        "no presence capability, so none: {sense:?}"
    );
}

#[test]
fn headphone_redirection_falls_back_to_a_second_converter() {
    // The headphone pin cannot reach the converter of the first pin.
    let cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        pin(4, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
        pin(
            5,
            conf(HP_OUT, 1, 15, JACK, REAR),
            PIN_CAP_OUT | PIN_CAP_HP | PIN_CAP_PRESENCE,
            &[3],
        ),
    ]));
    let a = &cfg.assocs[0];
    assert!(a.enabled);
    assert!(a.fake_redir);
    assert_eq!((a.dacs[0][0], a.dacs[0][15]), (2, 3));
    let sense = cfg.jack_sense_candidates();
    assert_eq!(sense.len(), 1);
    assert!(sense[0].redirects && sense[0].nid == 5);
}

#[test]
fn a_trace_through_a_mixer_takes_the_smallest_converter() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        mixer(4, &[3, 2]),
        pin(5, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[4]),
    ]));
    assert_eq!(cfg.assocs[0].dacs[0][0], 2);
    assert_eq!(cfg.path(0, 0), vec![5, 4, 2]);
    let m = cfg.widget(4).unwrap();
    assert_eq!((m.bind, m.seq_mask), (Bind::Assoc(0), 1));
    // Converter 3 is equivalent (both reach the same mixer), so it carries
    // the second channel pair of the association.
    let a = &cfg.assocs[0];
    assert_eq!((a.num_chans, a.dacs[1][0]), (2, 3));
    assert_eq!(cfg.widget(3).unwrap().bind, Bind::Assoc(0));
    assert_eq!(cfg.chans[a.chans[1]].converters, vec![3]);
}

#[test]
fn a_trace_through_a_selector_selects_the_smallest_converter() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        selector(4, &[3, 2]),
        pin(5, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[4]),
    ]));
    let s = cfg.widget(4).unwrap();
    assert_eq!(s.selected, Some(1));
    // The unselected input of a selector on a playback path is dropped.
    assert_eq!(
        s.conns.iter().map(|c| c.enabled).collect::<Vec<_>>(),
        vec![false, true]
    );
    assert_eq!(cfg.selections().iter().find(|s| s.0 == 4), Some(&(4, 1)));
}

#[test]
fn a_busy_converter_makes_the_next_pin_take_another() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        pin(4, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2, 3]),
        pin(5, conf(LINE_OUT, 2, 0, JACK, REAR), PIN_CAP_OUT, &[2, 3]),
    ]));
    assert_eq!(cfg.assocs[0].dacs[0][0], 2);
    assert_eq!(cfg.assocs[1].dacs[0][0], 3);
    // Two output associations of the same kind are two sound devices.
    assert_eq!(cfg.pcms.len(), 2);
    assert_eq!((cfg.pcms[0].play, cfg.pcms[1].play), (Some(0), Some(1)));
    assert_eq!(cfg.pcms[1].name, "Test codec (Rear Analog Line-out)");
}

#[test]
fn pins_without_connectivity_or_association_are_dropped_with_their_mixer() {
    let cfg = Config::build(&inputs(vec![
        dac(2),
        mixer(3, &[2]),
        pin(4, conf(LINE_OUT, 1, 0, NONE, REAR), PIN_CAP_OUT, &[3]),
        pin(5, conf(LINE_OUT, 0, 0, JACK, REAR), PIN_CAP_OUT, &[3]),
    ]));
    assert!(cfg.assocs.is_empty());
    assert!(!cfg.widget(4).unwrap().enabled && !cfg.widget(5).unwrap().enabled);
    // Nothing consumes the mixer any more, so it goes too.
    assert!(!cfg.widget(3).unwrap().enabled);
}

#[test]
fn pin_controls_follow_direction_and_quirks() {
    let mut mic_cap = PIN_CAP_IN;
    mic_cap |= 1 << 13 | 1 << 12 | 1 << 9;
    let cfg = Config::build(&inputs(vec![
        dac(2),
        adc(3, &[4]),
        pin(4, conf(MIC_IN, 3, 0, JACK, REAR), mic_cap, &[]),
        pin(
            5,
            conf(HP_OUT, 1, 0, JACK, REAR),
            PIN_CAP_OUT | PIN_CAP_HP,
            &[2],
        ),
    ]));
    let ctrl = |nid| cfg.widget(nid).unwrap().pin.unwrap().ctrl;
    // Input enable and 100% reference voltage (the first input reference
    // quirk in the order the C code tests them).
    assert_eq!(ctrl(4), pin_ctrl::INPUT | pin_ctrl::VREF_100);
    assert_eq!(ctrl(5), pin_ctrl::OUTPUT | pin_ctrl::HEADPHONE);
    assert_eq!(cfg.pin_controls(), vec![(4, 0x25), (5, 0xc0)]);
}

#[test]
fn signal_sources_get_oss_names_in_order() {
    let cfg = Config::build(&inputs(vec![
        adc(2, &[5]),
        adc(3, &[6]),
        adc(4, &[7]),
        pin(5, conf(LINE_IN, 1, 0, JACK, REAR), PIN_CAP_IN, &[]),
        pin(6, conf(LINE_IN, 2, 0, JACK, REAR), PIN_CAP_IN, &[]),
        pin(7, conf(MIC_IN, 3, 0, JACK, REAR), PIN_CAP_IN, &[]),
    ]));
    let name = |nid| cfg.widget(nid).unwrap().oss_dev;
    assert_eq!(name(5), Some(oss::LINE));
    assert_eq!(name(6), Some(oss::LINE1));
    // A microphone with a jack is only named in the second pass.
    assert_eq!(name(7), Some(oss::MIC));
}

#[test]
fn amplifier_controls_convert_between_steps_and_quarter_decibels() {
    // 0x00025757: no mute, 87 steps of 3/4 dB... as the stock ALC1220 DAC.
    let mut raw = dac(2);
    raw.caps |= 1 << 2 | 1 << 3;
    raw.out_amp_cap = 0x0002_5757;
    let cfg = Config::build(&inputs(vec![
        raw,
        pin(3, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
    ]));
    let ci = cfg.ctl_amp_get(2, Some(Dir::Out), -1).unwrap();
    let c = &cfg.ctls[ci];
    assert_eq!((c.min_qdb(), c.max_qdb()), (-261, 0));
    assert_eq!(c.qdb_to_val(0), 87);
    assert_eq!(c.qdb_to_val(-261), 0);
    assert_eq!(c.qdb_to_val(-1000), 0);
    assert_eq!(c.val_to_qdb(87), 0);
    assert_eq!(
        c.register(),
        AmpRegister {
            input: false,
            index: 0
        }
    );
    // Volume 85% is -10 dB: (-40 + 261) / 261.
    let m = &cfg.pcms[0].mixer;
    assert_eq!(m.level[usize::from(oss::VOLUME)], (85, 85));
}

// The codec reader ----------------------------------------------------------

struct Table;

impl crate::graph::Codec for Table {
    fn command(&mut self, v: u32) -> Option<u32> {
        let (nid, verb, payload) = ((v >> 20) as u8, (v >> 8) & 0xfff, v as u8);
        Some(match (nid, verb, payload) {
            (0, 0xf00, 0x00) => 0x10ec_1220,
            (1, 0xf00, 0x05) => 0x0000_0001,
            (1, 0xf00, 0x04) => 0x0002_0002,
            (1, 0xf20, _) => 0x1458_a0c3,
            (1, 0xf00, 0x0b) => 1,
            (1, 0xf00, 0x0a) => 0x000e_07e0,
            // Converter 2 and pin 3 (line-out, rear jack, EAPD capable).
            (2, 0xf00, 0x09) => 0x0000_0011,
            (3, 0xf00, 0x09) => 0x0040_0181,
            (3, 0xf00, 0x0e) => 0x0000_0001,
            (3, 0xf02, 0) => 0x0000_0002,
            (3, 0xf1c, _) => conf(LINE_OUT, 1, 0, JACK, REAR),
            (3, 0xf00, 0x0c) => PIN_CAP_OUT | (1 << 16),
            (3, 0xf07, _) => 0x20,
            (3, 0xf0c, _) => 0,
            _ => 0,
        })
    }
}

#[test]
fn the_reader_gathers_what_the_passes_need() {
    let inp = read_inputs(&mut Table, 0, 1, "Realtek ALC1220", 0x1458_a0c3).unwrap();
    assert_eq!(inp.codec_id, 0x10ec_1220);
    assert_eq!(inp.subsystem, 0x1458_a0c3);
    assert_eq!(inp.widgets.len(), 2);
    assert_eq!(inp.widgets[1].conns, vec![2]);
    let p = inp.widgets[1].pin.unwrap();
    assert_eq!(
        (p.config, p.cap, p.ctrl),
        (
            conf(LINE_OUT, 1, 0, JACK, REAR),
            PIN_CAP_OUT | (1 << 16),
            0x20
        )
    );
    let cfg = Config::build(&inp);
    assert_eq!(cfg.path(0, 0), vec![3, 2]);
    // Output enable on top of what was found; EAPD is on.
    assert_eq!(cfg.pin_controls(), vec![(3, 0x60)]);
    assert_eq!(cfg.widget(3).unwrap().eapd, Some(2));
    assert_eq!(cfg.pcms[0].name, "Realtek ALC1220 (Rear Analog Line-out)");
}

#[test]
fn a_silent_codec_is_an_error() {
    struct Mute;
    impl crate::graph::Codec for Mute {
        fn command(&mut self, _: u32) -> Option<u32> {
            None
        }
    }
    assert!(read_inputs(&mut Mute, 0, 1, "x", 0).is_err());
}

#[test]
fn a_hostile_graph_is_bounded() {
    // Fifty mixers, each fed by every other, between a converter and a pin:
    // the traces would take longer than the universe lasts without a budget.
    let ids: Vec<u8> = (3..53).collect();
    let mut widgets = vec![dac(2)];
    for &n in &ids {
        let mut conns: Vec<u8> = ids.iter().copied().filter(|&m| m != n).collect();
        conns.push(2);
        widgets.push(mixer(n, &conns));
    }
    widgets.push(pin(53, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &ids));
    widgets.push(adc(54, &ids));
    widgets.push(pin(55, conf(MIC_IN, 2, 0, JACK, REAR), PIN_CAP_IN, &[]));
    let start = std::time::Instant::now();
    let cfg = Config::build(&inputs(widgets));
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
    assert_eq!(cfg.assocs.len(), 2);
}

#[test]
fn a_level_set_after_attach_changes_the_amplifiers_it_controls() {
    let mut c = Config::build(&inputs_from_dump());
    let before = c.amp_settings();
    // Master volume of the first sound device (the line out).
    c.set_level(0, oss::VOLUME, 50, 50);
    let after = c.amp_settings();
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(changed > 0, "the master volume moved no amplifier");
    // Back where it was: the same amplifiers as the attach left.
    let (l, r) = c.pcms[0].mixer.level[usize::from(oss::VOLUME)];
    c.set_level(0, oss::VOLUME, l, r);
    assert_eq!(c.amp_settings(), before);
}

#[test]
fn a_control_the_device_lacks_changes_nothing() {
    let mut c = Config::build(&inputs_from_dump());
    let before = c.amp_settings();
    // The digital output has no microphone; neither does a device number that does not exist.
    c.set_level(2, oss::MIC, 10, 10);
    c.set_level(0, 40, 10, 10);
    c.set_level(9, oss::VOLUME, 10, 10);
    assert_eq!(c.amp_settings(), before);
}

#[test]
fn output_gain_is_the_external_amplifier_enable_of_the_first_pin_that_has_one() {
    // FreeBSD's `hdaa_audio_ctl_ossmixer_set` takes the first enabled pin with an external
    // amplifier, whichever sound device the mixer belongs to.
    let mut c = Config::build(&inputs_from_dump());
    let (nid, start) = c.eapd_settings()[0];
    let now = |c: &Config| c.eapd_settings().iter().find(|e| e.0 == nid).unwrap().1;
    assert_eq!(start & 2, 2, "the amplifier starts on");
    c.set_level(1, oss::OGAIN, 0, 0);
    assert_eq!(now(&c) & 2, 0);
    c.set_level(1, oss::OGAIN, 100, 100);
    assert_eq!(now(&c) & 2, 2);
}

#[test]
fn headphones_in_silence_the_other_pins_of_their_association() {
    const OUT: u32 = 0x40;
    let mut cfg = Config::build(&inputs(vec![
        dac(2),
        dac(3),
        pin(4, conf(LINE_OUT, 1, 0, JACK, REAR), PIN_CAP_OUT, &[2]),
        pin(
            5,
            conf(HP_OUT, 1, 15, JACK, REAR),
            PIN_CAP_OUT | PIN_CAP_HP | PIN_CAP_PRESENCE,
            &[3],
        ),
    ]));
    let ctrl = |c: &Config, nid| {
        c.pin_controls()
            .iter()
            .find(|p| p.0 == nid)
            .map(|p| p.1)
            .unwrap()
    };
    // Nothing plugged in yet: the first sense is "not there".
    let p = cfg.presence(5, false).expect("the first sense is a change");
    assert!(p.first && !p.connected && p.redirects);
    assert_eq!(ctrl(&cfg, 5) & OUT, 0, "the headphone pin is quiet");
    assert_eq!(ctrl(&cfg, 4) & OUT, OUT, "the speaker plays");
    // Plugged in: the other way round.
    let p = cfg.presence(5, true).unwrap();
    assert!(p.connected && !p.first);
    assert_eq!(ctrl(&cfg, 5) & OUT, OUT);
    assert_eq!(ctrl(&cfg, 4) & OUT, 0);
    // The same sense again changes nothing.
    assert_eq!(cfg.presence(5, true), None);
    cfg.presence(5, false).unwrap();
    assert_eq!(ctrl(&cfg, 4) & OUT, OUT);
}

#[test]
fn the_dells_headphone_jack_takes_over_from_its_line_out() {
    let mut c = Config::build(&inputs_from(&FIXTURES[5]));
    // Both pins' output amplifiers can mute, and no pin's output is turned off.
    let muted = |c: &Config, nid| {
        c.amp_settings()
            .iter()
            .find(|a| a.nid == nid && !a.register.input)
            .map(|a| a.mute_left && a.mute_right)
            .unwrap()
    };
    assert!(c.presence(33, false).unwrap().redirects);
    assert!(muted(&c, 33) && !muted(&c, 27));
    c.presence(33, true).unwrap();
    assert!(!muted(&c, 33) && muted(&c, 27));
}

#[test]
fn the_pin_with_a_monitor_is_found() {
    let pin = |n: usize| {
        let c = Config::build(&inputs_from(&FIXTURES[n]));
        let assoc = c.pcms[0].play.unwrap();
        let channel = c.assocs[assoc].chans[0];
        c.monitor_pin(assoc, c.chans[channel].converters[0])
    };
    let dell = |n: &usize| FIXTURES[*n].codec_id == 0x8086_280b;
    assert_eq!((0..6).find(dell).map(pin), Some(Some(3)));
    // Headphones are none.
    assert_eq!(pin(5), None);
}

#[test]
fn a_newly_plugged_in_input_becomes_the_recording_source() {
    let mut c = Config::build(&inputs_from_dump());
    let sense: Vec<_> = c.jack_sense_candidates();
    let mics: Vec<u8> = sense
        .iter()
        .filter(|j| c.assocs[j.assoc].dir == Dir::In)
        .map(|j| j.nid)
        .collect();
    assert!(mics.contains(&24) && mics.contains(&25), "{mics:?}");
    let before = c.pcms[0].mixer.rec_src;
    assert_eq!(
        before,
        oss::bit(oss::MIC),
        "stock records from the microphone"
    );
    // Looking for the first time chooses nothing.
    assert_eq!(c.presence(24, false).unwrap().rec_source, None);
    assert_eq!(c.presence(25, false).unwrap().rec_source, None);
    // The second microphone is plugged in: it takes over (the monitor, FreeBSD's name for it).
    let p = c.presence(25, true).unwrap();
    assert_eq!(p.rec_source, Some((0, oss::bit(oss::MONITOR))));
    // And back to the first when it is plugged in too (a newly connected input wins).
    let p = c.presence(24, true).unwrap();
    assert_eq!(p.rec_source, Some((0, oss::bit(oss::MIC))));
}

/// What `sysctl dev.hdaa.N` printed for the function group's own entries: the lines of node `nid`
/// (its name line without the key, then the indented lines up to the blank one).
fn stock_node_text(fx: &Fx, key: &str) -> Option<String> {
    let lines = section(fx.text, fx.section);
    let head = format!("{}{}: ", fx.prefix.trim_end_matches("nid"), key);
    let at = lines.iter().position(|l| l.starts_with(&head))?;
    let mut out = String::new();
    out.push_str(&lines[at][head.len()..]);
    out.push('\n');
    for l in &lines[at + 1..] {
        if l.is_empty() || l.starts_with("dev.") {
            break;
        }
        out.push_str(l);
        out.push('\n');
    }
    Some(out)
}

#[test]
fn each_node_reads_as_it_does_on_freebsd() {
    for fx in &FIXTURES {
        let cfg = Config::build(&inputs_from(fx));
        let mut seen = 0;
        for w in &cfg.widgets {
            let want = stock_node_text(fx, &format!("nid{}", w.nid)).unwrap();
            let got = cfg.widget_text(w.nid).unwrap();
            assert_eq!(got, want, "{} nid{}", fx.name, w.nid);
            if let Some(p) = w.pin {
                for (suffix, conf) in [("_config", p.config), ("_original", p.original)] {
                    let want = stock_node_text(fx, &format!("nid{}{suffix}", w.nid)).unwrap();
                    assert_eq!(
                        format!("{}\n", pin_config_text(conf)),
                        want,
                        "{} nid{}{suffix}",
                        fx.name,
                        w.nid
                    );
                }
            }
            seen += 1;
        }
        assert!(seen > 1);
        let want = section(fx.text, fx.section)
            .into_iter()
            .find_map(|l| l.split_once(".config: ").map(|x| x.1))
            .unwrap();
        assert_eq!(quirks_text(cfg.quirks), want, "{} quirks", fx.name);
    }
}

#[test]
fn only_the_boards_named_have_a_pin_switch_their_amplifier() {
    let word = |codec_id, subsystem| {
        Config::build(&Inputs {
            codec_id,
            subsystem,
            ..inputs(Vec::new())
        })
        .gpio
    };
    // The MacBook Airs of FreeBSD's rows, and the Mac Pro.
    for board in [0x106b_7100, 0x106b_7200, 0x106b_7800] {
        assert_eq!(word(0x1013_4208, board), 1);
    }
    assert_eq!(word(0x1013_4208, 0x106b_0000), 0);
    assert_eq!(word(0x10ec_0897, 0x106b_7800), 0);
}
