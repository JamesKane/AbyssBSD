// SPDX-License-Identifier: BSD-2-Clause
//! The USB Audio Class 1.0 descriptors of a configuration (USB Audio Class 1.0, sections 4.3
//! to 4.6, and Audio Data Formats 1.0, section 2): the interface's streaming settings, with the
//! format each offers and the endpoints that carry it.
//!
//! Pure: bytes in, a description out, so the host tests run it on descriptors captured from real
//! devices. Behaviour reference: sys/dev/sound/usb/uaudio.c.

use alloc::vec::Vec;

/// `bInterfaceClass` of an audio interface.
pub const CLASS_AUDIO: u8 = 1;
/// `bInterfaceSubClass`: the control interface.
pub const SUBCLASS_CONTROL: u8 = 1;
/// `bInterfaceSubClass`: a streaming interface.
pub const SUBCLASS_STREAMING: u8 = 2;

const DT_INTERFACE: u8 = 4;
const DT_ENDPOINT: u8 = 5;
const DT_CS_INTERFACE: u8 = 0x24;

/// The sample rates a setting takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rates {
    /// Any rate from the first to the second.
    Range(u32, u32),
    /// These rates.
    List(Vec<u32>),
}

impl Rates {
    /// Whether `rate` is one the setting takes.
    #[must_use]
    pub fn has(&self, rate: u32) -> bool {
        match self {
            Self::Range(lo, hi) => (*lo..=*hi).contains(&rate),
            Self::List(l) => l.contains(&rate),
        }
    }
}

/// One alternate setting of a streaming interface that carries sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// The interface number and the setting that selects this.
    pub interface: u8,
    pub alternate: u8,
    /// The terminal it links to.
    pub terminal: u8,
    /// `wFormatTag`: 1 is PCM.
    pub format_tag: u16,
    pub channels: u8,
    /// Bytes per sample slot, and the bits of it that are the sample.
    pub subframe: u8,
    pub bits: u8,
    pub rates: Rates,
    /// The data endpoint's address, its largest packet and its `bInterval`.
    pub endpoint: u8,
    pub max_packet: u16,
    pub interval: u8,
    /// The endpoint takes the sampling frequency control (`SET_CUR` on the endpoint).
    pub rate_control: bool,
    /// The endpoint that says how fast the device consumes (asynchronous OUT), if any.
    pub feedback: Option<u8>,
    /// The data endpoint's synchronisation type: 1 asynchronous, 2 adaptive, 3 synchronous.
    pub sync: u8,
}

impl Stream {
    /// The data flows from the host to the device.
    #[must_use]
    pub fn is_out(&self) -> bool {
        self.endpoint & 0x80 == 0
    }
}

/// A feature unit: the volume and mute controls on the way to or from a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feature {
    pub id: u8,
    pub source: u8,
    /// `bmaControls`: one word per logical channel, the master first.
    pub controls: Vec<u16>,
}

/// A selector or mixer unit: which units feed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Junction {
    pub id: u8,
    /// A selector (one source chosen at a time, `SET_CUR` of its pin number from 1), else a mixer.
    pub selector: bool,
    pub sources: Vec<u8>,
}

/// A terminal: where sound enters or leaves the device's units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terminal {
    pub id: u8,
    /// An output terminal (sound leaves the units), else an input one.
    pub output: bool,
    /// `wTerminalType`: 0x0101 is the USB stream.
    pub kind: u16,
    /// For an output terminal, the unit it takes from.
    pub source: u8,
}

/// What one configuration says about its audio.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Audio {
    /// The control interface's number.
    pub control: Option<u8>,
    /// The streaming interfaces the control interface lists.
    pub members: Vec<u8>,
    /// Every streaming setting that moves sound.
    pub streams: Vec<Stream>,
    pub features: Vec<Feature>,
    pub terminals: Vec<Terminal>,
    pub junctions: Vec<Junction>,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from(b[at]) | u16::from(b[at + 1]) << 8
}

fn le24(b: &[u8], at: usize) -> u32 {
    u32::from(b[at]) | u32::from(b[at + 1]) << 8 | u32::from(b[at + 2]) << 16
}

/// Parses a configuration descriptor's bytes (the whole of it, with everything under it).
#[must_use]
pub fn parse(raw: &[u8]) -> Audio {
    let mut out = Audio::default();
    // The interface and setting the walk is in, and what it learned of its streaming setting.
    let mut cur: Option<(u8, u8, u8)> = None;
    let mut general: Option<(u8, u16)> = None;
    let mut format: Option<(u8, u8, u8, Rates)> = None;
    let mut eps: Vec<(u8, u8, u16, u8)> = Vec::new();
    let mut rate_control = false;
    let flush = |cur: Option<(u8, u8, u8)>,
                 general: &mut Option<(u8, u16)>,
                 format: &mut Option<(u8, u8, u8, Rates)>,
                 eps: &mut Vec<(u8, u8, u16, u8)>,
                 rate_control: &mut bool,
                 out: &mut Audio| {
        if let (Some((interface, alternate, SUBCLASS_STREAMING)), Some((terminal, tag)), Some(f)) =
            (cur, general.take(), format.take())
        {
            // The data endpoint is the first (an isochronous one with the synchronisation type
            // in bits 3:2 of `bmAttributes`); a second, the other way, is the feedback.
            if let Some(&(address, attr, max_packet, interval)) = eps.first() {
                let data_out = address & 0x80 == 0;
                let feedback = eps
                    .get(1)
                    .filter(|e| (e.0 & 0x80 != 0) == data_out)
                    .map(|e| e.0);
                out.streams.push(Stream {
                    interface,
                    alternate,
                    terminal,
                    format_tag: tag,
                    channels: f.0,
                    subframe: f.1,
                    bits: f.2,
                    rates: f.3,
                    endpoint: address,
                    max_packet,
                    interval,
                    rate_control: *rate_control,
                    feedback,
                    sync: attr >> 2 & 3,
                });
            }
        }
        eps.clear();
        *rate_control = false;
        *general = None;
        *format = None;
    };
    let mut at = 0;
    while at + 2 <= raw.len() {
        let len = usize::from(raw[at]);
        if len < 2 || at + len > raw.len() {
            break;
        }
        let d = &raw[at..at + len];
        match d[1] {
            DT_INTERFACE if len >= 9 => {
                flush(
                    cur,
                    &mut general,
                    &mut format,
                    &mut eps,
                    &mut rate_control,
                    &mut out,
                );
                cur = (d[5] == CLASS_AUDIO).then_some((d[2], d[3], d[6]));
                if let Some((n, 0, SUBCLASS_CONTROL)) = cur {
                    out.control = Some(n);
                }
            }
            DT_ENDPOINT if len >= 7 && cur.is_some() => {
                // Only isochronous endpoints (the transfer type in bits 1:0 is 1).
                if d[3] & 3 == 1 {
                    eps.push((d[2], d[3], le16(d, 4), d[6]));
                }
            }
            DT_CS_INTERFACE if len >= 3 => match (cur, d[2]) {
                (Some((_, _, SUBCLASS_CONTROL)), 1) if len >= 8 => {
                    let n = usize::from(d[7]);
                    out.members = d[8..].iter().take(n).copied().collect();
                }
                (Some((_, _, SUBCLASS_CONTROL)), 2) if len >= 8 => out.terminals.push(Terminal {
                    id: d[3],
                    output: false,
                    kind: le16(d, 4),
                    source: 0,
                }),
                (Some((_, _, SUBCLASS_CONTROL)), 3) if len >= 9 => out.terminals.push(Terminal {
                    id: d[3],
                    output: true,
                    kind: le16(d, 4),
                    source: d[7],
                }),
                (Some((_, _, SUBCLASS_CONTROL)), kind @ (4 | 5)) if len >= 6 => {
                    let n = usize::from(d[4]);
                    out.junctions.push(Junction {
                        id: d[3],
                        selector: kind == 5,
                        sources: d[5..].iter().take(n).copied().collect(),
                    });
                }
                (Some((_, _, SUBCLASS_CONTROL)), 6) if len >= 7 => {
                    let size = usize::from(d[5]).max(1);
                    let controls = d[6..len - 1]
                        .chunks(size)
                        .filter(|c| c.len() == size)
                        .map(|c| {
                            if size >= 2 {
                                le16(c, 0)
                            } else {
                                u16::from(c[0])
                            }
                        })
                        .collect();
                    out.features.push(Feature {
                        id: d[3],
                        source: d[4],
                        controls,
                    });
                }
                (Some((_, _, SUBCLASS_STREAMING)), 1) if len >= 7 => {
                    general = Some((d[3], le16(d, 5)));
                }
                (Some((_, _, SUBCLASS_STREAMING)), 2) if len >= 8 && d[3] == 1 => {
                    let kinds = usize::from(d[7]);
                    let rates = if kinds == 0 && len >= 14 {
                        Some(Rates::Range(le24(d, 8), le24(d, 11)))
                    } else if kinds > 0 && len >= 8 + 3 * kinds {
                        Some(Rates::List(
                            (0..kinds).map(|i| le24(d, 8 + 3 * i)).collect(),
                        ))
                    } else {
                        None
                    };
                    if let Some(r) = rates {
                        format = Some((d[4], d[5], d[6], r));
                    }
                }
                _ => {}
            },
            // Class-specific endpoint: audio endpoint general (subtype 1), `bmAttributes` bit 0
            // is the sampling frequency control.
            0x25 if len >= 4 && d[2] == 1 => rate_control = d[3] & 1 != 0,
            _ => {}
        }
        at += len;
    }
    flush(
        cur,
        &mut general,
        &mut format,
        &mut eps,
        &mut rate_control,
        &mut out,
    );
    out
}

/// One unit on a path that has something to set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hop {
    /// A feature unit: mute and volume.
    Feature(Feature),
    /// A selector unit and the pin (counted from 1) that leads to the stream.
    Selector { id: u8, pin: u8 },
}

impl Audio {
    /// The units between a streaming setting's terminal and the outside (the jacks), the ones
    /// with controls to set. Recording walks back from the USB output terminal to an input
    /// terminal, taking the first source of a mixer and the one a selector leads the stream
    /// through; playing walks forward from the USB input terminal to an output terminal.
    #[must_use]
    pub fn chain(&self, s: &Stream) -> Vec<Hop> {
        let mut hops = Vec::new();
        if s.is_out() {
            // Forward: whichever unit takes from the one just left.
            let mut at = s.terminal;
            for _ in 0..8 {
                if let Some(f) = self.features.iter().find(|f| f.source == at) {
                    hops.push(Hop::Feature(f.clone()));
                    at = f.id;
                } else if let Some(j) = self.junctions.iter().find(|j| j.sources.contains(&at)) {
                    if j.selector {
                        let pin = j.sources.iter().position(|&x| x == at).unwrap_or(0);
                        hops.push(Hop::Selector {
                            id: j.id,
                            pin: u8::try_from(pin + 1).unwrap_or(1),
                        });
                    }
                    at = j.id;
                } else {
                    break;
                }
            }
        } else {
            // Backward: from the USB output terminal toward the jack.
            let mut at = self
                .terminals
                .iter()
                .find(|t| t.id == s.terminal && t.output)
                .map_or(0, |t| t.source);
            for _ in 0..8 {
                if let Some(f) = self.features.iter().find(|f| f.id == at) {
                    hops.push(Hop::Feature(f.clone()));
                    at = f.source;
                } else if let Some(j) = self.junctions.iter().find(|j| j.id == at) {
                    if j.selector {
                        hops.push(Hop::Selector { id: j.id, pin: 1 });
                    }
                    at = j.sources.first().copied().unwrap_or(0);
                } else {
                    break;
                }
            }
        }
        hops
    }
}

/// The rates tried, best first: the engine's own, then the ones devices commonly have.
const PREFERRED: [u32; 11] = [
    48_000, 44_100, 96_000, 88_200, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
];

/// The rate to run the device at: the best one both directions take, or, if there is none, the
/// best one at least one does (the other direction is then left out). `None` for a device with
/// no PCM stereo 16-bit setting at any of them.
#[must_use]
pub fn choose_rate(a: &Audio) -> Option<u32> {
    let any = |out: bool, rate: u32| pick(a, out, rate).is_some();
    let has = |out: bool| a.streams.iter().any(|s| usable(s, out));
    let (play, rec) = (has(true), has(false));
    if !play && !rec {
        return None;
    }
    let both = |r: u32| (!play || any(true, r)) && (!rec || any(false, r));
    PREFERRED.iter().copied().find(|&r| both(r)).or_else(|| {
        PREFERRED
            .iter()
            .copied()
            .find(|&r| any(true, r) || any(false, r))
    })
}

/// Whether `s` is PCM, two channels of 16 bits in two-byte slots, in direction `out`.
fn usable(s: &Stream, out: bool) -> bool {
    s.is_out() == out && s.format_tag == 1 && s.channels == 2 && s.subframe == 2 && s.bits == 16
}

/// The setting to play on at `rate`.
#[must_use]
pub fn pick_play(a: &Audio, rate: u32) -> Option<&Stream> {
    pick(a, true, rate)
}

/// The setting to record on at `rate`.
#[must_use]
pub fn pick_record(a: &Audio, rate: u32) -> Option<&Stream> {
    pick(a, false, rate)
}

fn pick(a: &Audio, out: bool, rate: u32) -> Option<&Stream> {
    a.streams
        .iter()
        .find(|s| usable(s, out) && s.rates.has(rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    extern crate std;

    /// A configuration shaped like a typical headset's: a control interface with a feature
    /// unit, a playback interface with two settings (the second 24 bits), and a capture one.
    fn headset() -> Vec<u8> {
        let mut c = Vec::new();
        // Configuration header (not parsed).
        c.extend_from_slice(&[9, 2, 0, 0, 3, 1, 0, 0x80, 50]);
        // Interface 0: control, with the class header listing interfaces 1 and 2.
        c.extend_from_slice(&[9, 4, 0, 0, 0, 1, 1, 0, 0]);
        c.extend_from_slice(&[10, 0x24, 1, 0, 1, 0x4a, 0, 2, 1, 2]);
        // A feature unit: id 5, source 1, one-byte control words, master and two channels.
        c.extend_from_slice(&[10, 0x24, 6, 5, 1, 1, 3, 3, 3, 0]);
        // Interface 1, setting 0 (no endpoints), then setting 1: PCM stereo 16 bits, 44.1 and
        // 48 kHz, asynchronous OUT with a feedback endpoint.
        c.extend_from_slice(&[9, 4, 1, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 1, 1, 2, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 1, 1, 1, 0]);
        c.extend_from_slice(&[14, 0x24, 2, 1, 2, 2, 16, 2, 0x44, 0xac, 0, 0x80, 0xbb, 0]);
        c.extend_from_slice(&[9, 5, 0x01, 0x05, 0xc8, 0, 1, 0, 0x83]);
        c.extend_from_slice(&[7, 0x25, 1, 1, 0, 0, 0]);
        c.extend_from_slice(&[9, 5, 0x83, 0x01, 3, 0, 1, 5, 0]);
        // Setting 2: 24 bits in three-byte slots, a continuous range.
        c.extend_from_slice(&[9, 4, 1, 2, 2, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 1, 1, 1, 0]);
        c.extend_from_slice(&[14, 0x24, 2, 1, 2, 3, 24, 0, 0x40, 0x1f, 0, 0x00, 0xee, 2]);
        c.extend_from_slice(&[9, 5, 0x01, 0x05, 0x2c, 1, 1, 0, 0x83]);
        c.extend_from_slice(&[7, 0x25, 1, 1, 0, 0, 0]);
        c.extend_from_slice(&[9, 5, 0x83, 0x01, 3, 0, 1, 5, 0]);
        // Interface 2: capture, one setting, 16 bits at 48 kHz, asynchronous IN, no feedback.
        c.extend_from_slice(&[9, 4, 2, 0, 0, 1, 2, 0, 0]);
        c.extend_from_slice(&[9, 4, 2, 1, 1, 1, 2, 0, 0]);
        c.extend_from_slice(&[7, 0x24, 1, 7, 1, 1, 0]);
        c.extend_from_slice(&[11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xbb, 0]);
        c.extend_from_slice(&[9, 5, 0x81, 0x05, 0xc8, 0, 1, 0, 0]);
        c.extend_from_slice(&[7, 0x25, 1, 0, 0, 0, 0]);
        // Interface 3: an interrupt endpoint of another class, ignored.
        c.extend_from_slice(&[9, 4, 3, 0, 1, 3, 0, 0, 0]);
        c.extend_from_slice(&[7, 5, 0x84, 3, 4, 0, 10]);
        c
    }

    #[test]
    fn the_control_interface_and_its_members() {
        let a = parse(&headset());
        assert_eq!(a.control, Some(0));
        assert_eq!(a.members, vec![1, 2]);
        assert_eq!(a.features.len(), 1);
        assert_eq!(a.features[0].id, 5);
        assert_eq!(a.features[0].source, 1);
        assert_eq!(a.features[0].controls, vec![3, 3, 3]);
    }

    #[test]
    fn every_streaming_setting_that_moves_sound() {
        let a = parse(&headset());
        assert_eq!(a.streams.len(), 3);
        let s = &a.streams[0];
        assert_eq!((s.interface, s.alternate), (1, 1));
        assert_eq!(
            (s.format_tag, s.channels, s.subframe, s.bits),
            (1, 2, 2, 16)
        );
        assert_eq!(s.rates, Rates::List(vec![44_100, 48_000]));
        assert_eq!((s.endpoint, s.max_packet, s.interval), (0x01, 200, 1));
        assert!(s.rate_control && s.is_out());
        assert_eq!(s.feedback, Some(0x83));
        assert_eq!(s.sync, 1);
        let wide = &a.streams[1];
        assert_eq!((wide.alternate, wide.subframe, wide.bits), (2, 3, 24));
        assert_eq!(wide.rates, Rates::Range(8000, 192_000));
        let rec = &a.streams[2];
        assert!(!rec.is_out());
        assert_eq!((rec.interface, rec.alternate, rec.endpoint), (2, 1, 0x81));
        assert_eq!(rec.feedback, None);
        assert!(!rec.rate_control);
    }

    #[test]
    fn the_settings_to_play_and_record_on() {
        let a = parse(&headset());
        assert_eq!(choose_rate(&a), Some(48_000));
        let p = pick_play(&a, 48_000).unwrap();
        assert_eq!((p.interface, p.alternate), (1, 1));
        let r = pick_record(&a, 48_000).unwrap();
        assert_eq!((r.interface, r.alternate), (2, 1));
    }

    #[test]
    fn the_feature_unit_on_a_path() {
        let mut a = parse(&headset());
        // The headset's bytes have no terminals: add the ones its descriptors would.
        a.terminals = vec![
            Terminal {
                id: 1,
                output: false,
                kind: 0x0101,
                source: 0,
            },
            Terminal {
                id: 7,
                output: true,
                kind: 0x0301,
                source: 5,
            },
        ];
        let play = pick_play(&a, 48_000).unwrap();
        assert!(matches!(a.chain(play).first(), Some(Hop::Feature(f)) if f.id == 5));
        let rec = pick_record(&a, 48_000).unwrap();
        assert_eq!(rec.terminal, 7);
        // The output terminal takes from unit 5, which is the feature unit.
        assert!(matches!(a.chain(rec).first(), Some(Hop::Feature(f)) if f.id == 5));
    }

    #[test]
    fn the_capture_path_of_a_stick_goes_through_a_selector_and_a_feature_unit() {
        // The X-Fi Go! Pro: microphone terminal 1, feature unit 6, selector 10, USB output 3;
        // playing, USB input 2, feature unit 5, speaker terminal 4.
        let f = |id, source| Feature {
            id,
            source,
            controls: vec![1, 2, 2],
        };
        let t = |id, output, kind, source| Terminal {
            id,
            output,
            kind,
            source,
        };
        let a = Audio {
            features: vec![f(5, 2), f(6, 1)],
            terminals: vec![
                t(2, false, 0x101, 0),
                t(1, false, 0x201, 0),
                t(3, true, 0x101, 10),
                t(4, true, 0x301, 5),
            ],
            junctions: vec![Junction {
                id: 10,
                selector: true,
                sources: vec![6],
            }],
            ..Audio::default()
        };
        let s = |out: bool, terminal| Stream {
            interface: 1,
            alternate: 1,
            terminal,
            format_tag: 1,
            channels: 2,
            subframe: 2,
            bits: 16,
            rates: Rates::List(vec![44_100]),
            endpoint: if out { 1 } else { 0x81 },
            max_packet: 200,
            interval: 1,
            rate_control: false,
            feedback: None,
            sync: 1,
        };
        let rec = a.chain(&s(false, 3));
        assert_eq!(rec.len(), 2);
        assert_eq!(rec[0], Hop::Selector { id: 10, pin: 1 });
        assert!(matches!(&rec[1], Hop::Feature(f) if f.id == 6));
        let play = a.chain(&s(true, 2));
        assert_eq!(play.len(), 1);
        assert!(matches!(&play[0], Hop::Feature(f) if f.id == 5));
    }

    #[test]
    fn rubbish_does_not_panic() {
        for cut in 0..headset().len() {
            let _ = parse(&headset()[..cut]);
        }
        let mut junk = headset();
        for b in &mut junk[20..60] {
            *b = 0xff;
        }
        let _ = parse(&junk);
        assert!(parse(&[]).streams.is_empty());
    }
}

#[cfg(test)]
mod rate_tests {
    use super::*;
    use alloc::vec;

    fn stream(out: bool, rates: Rates) -> Stream {
        Stream {
            interface: 1,
            alternate: 1,
            terminal: 1,
            format_tag: 1,
            channels: 2,
            subframe: 2,
            bits: 16,
            rates,
            endpoint: if out { 1 } else { 0x81 },
            max_packet: 200,
            interval: 1,
            rate_control: false,
            feedback: None,
            sync: 1,
        }
    }

    fn audio(s: Vec<Stream>) -> Audio {
        Audio {
            streams: s,
            ..Audio::default()
        }
    }

    #[test]
    fn the_rate_is_the_best_both_directions_take() {
        // The X-Fi Go! Pro: 44.1 kHz only, both ways.
        let a = audio(vec![
            stream(true, Rates::List(vec![44_100])),
            stream(false, Rates::List(vec![44_100])),
        ]);
        assert_eq!(choose_rate(&a), Some(44_100));
        // 48 kHz is preferred when both have it.
        let b = audio(vec![
            stream(true, Rates::List(vec![44_100, 48_000])),
            stream(false, Rates::Range(8_000, 48_000)),
        ]);
        assert_eq!(choose_rate(&b), Some(48_000));
        // No common rate: the best one playing has, and recording is left out.
        let c = audio(vec![
            stream(true, Rates::List(vec![48_000])),
            stream(false, Rates::List(vec![44_100])),
        ]);
        assert_eq!(choose_rate(&c), Some(48_000));
        assert!(pick_record(&c, 48_000).is_none());
        // A device that only records.
        let d = audio(vec![stream(false, Rates::List(vec![16_000]))]);
        assert_eq!(choose_rate(&d), Some(16_000));
        assert_eq!(choose_rate(&Audio::default()), None);
    }
}
