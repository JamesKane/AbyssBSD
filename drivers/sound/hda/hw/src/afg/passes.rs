// SPDX-License-Identifier: BSD-2-Clause
//! The passes that decide what is used: `disable_*`, `as_parse`,
//! `bind_as` (with `hdaa_pcmchannel_setup`) and `hdaa_prepare_pcms`.

use alloc::string::String;
use alloc::vec::Vec;

use super::model::{Assoc, Bind, Chan, Dir, Location, Pcm, oss};
use super::parse::{defconf, pincap};
use super::{Config, Nid};
use crate::graph::WidgetKind;

impl Config {
    /// `hdaa_audio_disable_nonaudio`: power and volume knob widgets.
    pub(crate) fn disable_nonaudio(&mut self) {
        for w in &mut self.widgets {
            if matches!(w.kind, WidgetKind::Power | WidgetKind::VolumeKnob) {
                w.enabled = false;
            }
        }
    }

    /// `hdaa_audio_disable_useless`: pins with no connectivity or no
    /// association, then, until nothing changes, controls of disabled
    /// widgets, connections to disabled widgets, and mixers or selectors
    /// without inputs or without consumers.
    pub(crate) fn disable_useless(&mut self) {
        for w in &mut self.widgets {
            if !w.enabled || w.kind != WidgetKind::Pin {
                continue;
            }
            let config = w.pin.map_or(0, |p| p.config);
            if defconf::connectivity(config) == defconf::CONN_NONE
                || defconf::association(config) == 0
            {
                w.enabled = false;
            }
        }
        loop {
            let mut done = true;
            for ci in 0..self.ctls.len() {
                let c = &self.ctls[ci];
                if !c.enabled {
                    continue;
                }
                let child_off = c.child.is_some_and(|k| !self.widgets[k].enabled);
                if !self.widgets[c.widget].enabled || child_off {
                    let (wi, idx, ndir) = (c.widget, c.index, c.ndir);
                    self.ctl_kill(ci);
                    if ndir == Dir::In
                        && let Some(conn) = self.widgets[wi].conns.get_mut(idx)
                    {
                        conn.enabled = false;
                    }
                    done = false;
                }
            }
            for i in 0..self.widgets.len() {
                if !self.widgets[i].enabled {
                    continue;
                }
                for j in 0..self.widgets[i].conns.len() {
                    if !self.widgets[i].conns[j].enabled {
                        continue;
                    }
                    let child = self.widgets[i].conns[j].nid;
                    if self.widget(child).is_none_or(|c| !c.enabled) {
                        self.widgets[i].conns[j].enabled = false;
                    }
                }
                if !matches!(
                    self.widgets[i].kind,
                    WidgetKind::Selector | WidgetKind::Mixer
                ) {
                    continue;
                }
                if !self.widgets[i].conns.iter().any(|c| c.enabled) {
                    self.widgets[i].enabled = false;
                    done = false;
                }
                // The consumers test runs for a widget just disabled too.
                let nid = self.widgets[i].nid;
                let consumed = self
                    .widgets
                    .iter()
                    .any(|k| k.enabled && k.conns.iter().any(|c| c.enabled && c.nid == nid));
                if !consumed {
                    self.widgets[i].enabled = false;
                    done = false;
                }
            }
            if done {
                break;
            }
        }
    }

    /// `hdaa_audio_as_parse`: groups pins by association number and sequence.
    pub(crate) fn as_parse(&mut self) {
        let pin_info = |w: &super::model::Widget| -> Option<u32> {
            (w.enabled && w.kind == WidgetKind::Pin).then(|| w.pin.map_or(0, |p| p.config))
        };
        // Count present associations.
        let mut max = 0usize;
        for j in 1u8..16 {
            for w in &self.widgets {
                if pin_info(w).is_some_and(|c| defconf::association(c) == j) {
                    max += 1;
                    if j != 15 {
                        break;
                    }
                }
            }
        }
        let mut assocs: Vec<Assoc> = (0..max)
            .map(|_| {
                let mut a = Assoc::new(0, Dir::In);
                a.enabled = false;
                a
            })
            .collect();
        let mut cnt = 0usize;
        for j in 1u8..16 {
            if cnt >= max {
                break;
            }
            let mut first = 16usize;
            let mut hp_redir = false;
            for wi in 0..self.widgets.len() {
                let w = &self.widgets[wi];
                let Some(config) = pin_info(w) else { continue };
                if defconf::association(config) != j {
                    continue;
                }
                if cnt >= max {
                    break;
                }
                let mut seq = usize::from(defconf::sequence(config));
                let device = defconf::device(config);
                let dir = if matches!(
                    device,
                    defconf::DEV_LINE_OUT
                        | defconf::DEV_SPEAKER
                        | defconf::DEV_HP_OUT
                        | defconf::DEV_SPDIF_OUT
                        | defconf::DEV_DIGITAL_OTHER_OUT
                ) {
                    Dir::Out
                } else {
                    Dir::In
                };
                let pin_cap = w.pin.map_or(0, |p| p.cap);
                let digital = w.digital();
                let nid = w.nid;
                let a = &mut assocs[cnt];
                if a.pin_count == 0 {
                    a.enabled = true;
                    a.index = j;
                    a.dir = dir;
                }
                first = first.min(seq);
                if a.pins[seq] != 0 {
                    // Some firmware gives every HDMI or DisplayPort output
                    // pin sequence 0: move the duplicate to the next free
                    // slot instead of disabling the association.
                    let mut newseq = None;
                    if seq == 0
                        && dir == Dir::Out
                        && digital
                        && pin_cap & (pincap::HDMI | pincap::DISPLAY_PORT) != 0
                    {
                        newseq = (1..16).find(|&c| a.pins[c] == 0);
                    }
                    if let Some(n) = newseq {
                        seq = n;
                        first = first.min(n);
                    } else {
                        a.enabled = false;
                    }
                }
                if dir != a.dir {
                    a.enabled = false;
                }
                if digital {
                    a.digital |= 1;
                    if pin_cap & pincap::HDMI != 0 {
                        a.digital |= 2;
                    }
                    if pin_cap & pincap::DISPLAY_PORT != 0 {
                        a.digital |= 4;
                    }
                }
                if device == defconf::DEV_SPEAKER
                    && defconf::connectivity(config) == defconf::CONN_FIXED
                {
                    a.speaker = true;
                }
                let loc = defconf::location(config);
                a.location = match a.location {
                    Location::Unset => Location::At(loc),
                    Location::At(l) if l == loc => Location::At(l),
                    _ => Location::Mixed,
                };
                if device == defconf::DEV_HP_OUT && seq == 15 {
                    hp_redir = true;
                }
                a.pins[seq] = nid;
                a.pin_count += 1;
                // Association 15 is several unassociated pins.
                if j == 15 {
                    cnt += 1;
                }
            }
            if j != 15 && cnt < max && assocs[cnt].pin_count > 0 {
                if hp_redir && assocs[cnt].pin_count > 1 {
                    assocs[cnt].hp_redir = Some(first);
                }
                cnt += 1;
            }
        }
        for a in &mut assocs {
            if a.dir == Dir::In && (a.pin_count == 1 || a.pins[14] > 0 || a.pins[15] > 0) {
                a.mixed = true;
            }
        }
        self.assocs = assocs;
    }

    /// `hdaa_audio_disable_unas`: widgets no association uses, the input
    /// connections of input pins, and what feeds output pins.
    pub(crate) fn disable_unas(&mut self) {
        for w in &mut self.widgets {
            if w.enabled && w.bind == Bind::Unbound {
                w.enabled = false;
            }
        }
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.kind != WidgetKind::Pin {
                continue;
            }
            let Some(a) = w.bind.assoc() else { continue };
            let nid = w.nid;
            if self.assocs[a].dir == Dir::In {
                for c in &mut self.widgets[i].conns {
                    c.enabled = false;
                }
                if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::In), -1) {
                    self.ctl_kill(ci);
                }
            } else {
                if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::Out), -1) {
                    self.ctl_kill(ci);
                }
                for k in 0..self.widgets.len() {
                    if !self.widgets[k].enabled {
                        continue;
                    }
                    for j in 0..self.widgets[k].conns.len() {
                        let c = self.widgets[k].conns[j];
                        if !(c.enabled && c.nid == nid) {
                            continue;
                        }
                        self.widgets[k].conns[j].enabled = false;
                        if self.widgets[k].kind == WidgetKind::Pin
                            && self.widgets[k].conns.len() > 1
                        {
                            continue;
                        }
                        let knid = self.widgets[k].nid;
                        let j32 = i32::try_from(j).unwrap_or(i32::MAX);
                        if let Some(ci) = self.ctl_amp_get(knid, Some(Dir::In), j32) {
                            self.ctl_kill(ci);
                        }
                    }
                }
            }
        }
    }

    /// `hdaa_audio_disable_notselected`: on playback paths, every input of
    /// a selector except the selected one.
    pub(crate) fn disable_notselected(&mut self) {
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.conns.len() <= 1 || w.kind == WidgetKind::Mixer {
                continue;
            }
            let Some(a) = w.bind.assoc() else { continue };
            if self.assocs[a].dir == Dir::In {
                continue;
            }
            let sel = w.selected;
            for j in 0..self.widgets[i].conns.len() {
                if !self.widgets[i].conns[j].enabled {
                    continue;
                }
                match sel {
                    Some(s) if s != j => self.widgets[i].conns[j].enabled = false,
                    _ => {}
                }
            }
        }
    }

    /// `hdaa_audio_disable_crossas`: connections between widgets of
    /// different associations. The tests follow the C code, including that
    /// its "child exists" check reads the parent's enable flag.
    pub(crate) fn disable_crossas(&mut self) {
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled || w.conns.len() <= 1 || w.kind == WidgetKind::Mixer {
                continue;
            }
            // Allow any -> mix.
            if w.bind == Bind::Any {
                continue;
            }
            for j in 0..self.widgets[i].conns.len() {
                let w = &self.widgets[i];
                if !w.conns[j].enabled {
                    continue;
                }
                let Some(ci) = self.index_of(w.conns[j].nid) else {
                    continue;
                };
                if !self.cross_allowed(i, ci) {
                    self.widgets[i].conns[j].enabled = false;
                }
            }
        }
        for k in 0..self.ctls.len() {
            let c = &self.ctls[k];
            let Some(child) = c.child else { continue };
            if !c.enabled {
                continue;
            }
            let (wi, idx, ndir) = (c.widget, c.index, c.ndir);
            if self.cross_allowed(wi, child) {
                continue;
            }
            self.ctl_kill(k);
            if ndir == Dir::In
                && let Some(conn) = self.widgets[wi].conns.get_mut(idx)
            {
                conn.enabled = false;
            }
        }
    }

    /// The four exceptions and the common-sequence rule that keep a
    /// connection from widget `w` to its child `cw`.
    fn cross_allowed(&self, w: usize, cw: usize) -> bool {
        let (w, cw) = (&self.widgets[w], &self.widgets[cw]);
        // Allow mix -> out.
        if cw.bind == Bind::Any
            && w.bind
                .assoc()
                .is_some_and(|a| self.assocs[a].dir == Dir::Out)
        {
            return true;
        }
        // Allow mix -> mixed-in.
        if cw.bind == Bind::Any && w.bind.assoc().is_some_and(|a| self.assocs[a].mixed) {
            return true;
        }
        // Allow in -> mix.
        if w.adc_monitor
            && cw
                .bind
                .assoc()
                .is_some_and(|a| self.assocs[a].dir == Dir::In)
        {
            return true;
        }
        // Allow if they have common association and sequence.
        w.bind == cw.bind && w.seq_mask & cw.seq_mask != 0
    }

    /// `hdaa_audio_bind_as`: a channel per converter set of each enabled
    /// association, in order, then `hdaa_pcmchannel_setup` on each.
    pub(crate) fn bind_as(&mut self) {
        let mut chans: Vec<Chan> = Vec::new();
        for a in 0..self.assocs.len() {
            if !self.assocs[a].enabled {
                continue;
            }
            for i in 0..self.assocs[a].num_chans.min(2) {
                let dir = self.assocs[a].dir;
                let chan = self.channel_setup(a, i, dir);
                self.assocs[a].chans[i] = chans.len();
                chans.push(chan);
            }
        }
        self.chans = chans;
    }

    fn channel_setup(&mut self, a: usize, asindex: usize, dir: Dir) -> Chan {
        let mut fmtcap = self.afg_stream_formats;
        let mut pcmcap = self.afg_pcm_size_rate;
        let mut io: Vec<Nid> = Vec::new();
        let mut channels = 0u32;
        let mut onlystereo = true;
        let mut pinset = 0u16;
        let mut stripe = 0xffu8;
        for i in 0..16 {
            let nid = self.assocs[a].dacs[asindex][i];
            if nid == 0 || io.contains(&nid) {
                continue;
            }
            let Some(wi) = self.index_of(nid) else {
                continue;
            };
            let w = &self.widgets[wi];
            if !w.enabled {
                continue;
            }
            let mut cap = w.stream_formats;
            if cap & 1 == 0 && cap & 4 == 0 {
                continue;
            }
            // Many codecs do not declare AC-3 on S/PDIF; they support it.
            if w.digital() {
                cap |= 4;
            }
            if io.is_empty() {
                fmtcap = cap;
                pcmcap = w.pcm_size_rate;
            } else {
                fmtcap &= cap;
                pcmcap &= w.pcm_size_rate;
            }
            io.push(nid);
            stripe &= w.stripe_cap;
            // Do not count redirection pin and converter channels.
            if i == 15 && self.assocs[a].hp_redir.is_some() {
                continue;
            }
            let cc = w.channel_count_field();
            channels += cc + 1;
            if cc != 1 {
                onlystereo = false;
            }
            pinset |= 1 << i;
        }
        if !onlystereo || self.assocs[a].mixed {
            pinset = 0;
        }
        self.assocs[a].pinset = pinset;
        let mut bit16 = true;
        let mut bit32 = 0u8;
        let mut rates = alloc::vec![48000u32];
        if !io.is_empty() {
            if fmtcap & 1 != 0 {
                if pcmcap & (1 << 17) != 0 {
                    bit16 = true;
                } else if pcmcap & (1 << 16) != 0 {
                    bit16 = false;
                }
                if pcmcap & (1 << 19) != 0 {
                    bit32 = 3;
                } else if pcmcap & (1 << 18) != 0 {
                    bit32 = 2;
                } else if pcmcap & (1 << 20) != 0 {
                    bit32 = 4;
                }
            }
            const RATES: [(u32, u32); 11] = [
                (0, 8000),
                (1, 11025),
                (2, 16000),
                (3, 22050),
                (4, 32000),
                (5, 44100),
                (6, 48000),
                (7, 88200),
                (8, 96000),
                (9, 176_400),
                (10, 192_000),
            ];
            rates = RATES
                .iter()
                .filter(|&&(bit, hz)| hz == 48000 || pcmcap & (1 << bit) != 0)
                .map(|&(_, hz)| hz)
                .collect();
        }
        Chan {
            assoc: a,
            assoc_index: asindex,
            dir,
            converters: io,
            channels,
            stream_formats: fmtcap,
            pcm_size_rate: pcmcap,
            rates,
            bit16,
            bit32,
            stripe_cap: stripe,
        }
    }

    /// `hdaa_prepare_pcms`: sound devices, each with one playback and one
    /// recording association of the same digital kind.
    pub(crate) fn prepare_pcms(&mut self) {
        let (mut apdev, mut ardev, mut dpdev, mut drdev) = (0usize, 0usize, 0usize, 0usize);
        for a in self.assocs.iter().filter(|a| a.enabled) {
            match (a.dir, a.digital != 0) {
                (Dir::In, true) => drdev += 1,
                (Dir::In, false) => ardev += 1,
                (Dir::Out, true) => dpdev += 1,
                (Dir::Out, false) => apdev += 1,
            }
        }
        let num = ardev.max(apdev) + drdev.max(dpdev);
        let mut digital: Vec<Option<u8>> = alloc::vec![None; num];
        self.pcms = (0..num)
            .map(|index| Pcm {
                index,
                play: None,
                rec: None,
                digital: 0,
                oss_mask: 0,
                min_amp: [0; oss::COUNT],
                max_amp: [0; oss::COUNT],
                name: String::new(),
                location: String::new(),
                mixer: super::model::Mixer {
                    devs: 0,
                    rec_devs: 0,
                    rec_src: 0,
                    level: [(0, 0); oss::COUNT],
                    soft_pcm: false,
                    master_is_pcm: false,
                },
            })
            .collect();
        for i in 0..self.assocs.len() {
            if !self.assocs[i].enabled {
                continue;
            }
            for (j, dig) in digital.iter_mut().enumerate() {
                if dig.is_some_and(|d| (d != 0) != (self.assocs[i].digital != 0)) {
                    continue;
                }
                let slot = if self.assocs[i].dir == Dir::In {
                    &mut self.pcms[j].rec
                } else {
                    &mut self.pcms[j].play
                };
                if slot.is_some() {
                    continue;
                }
                *slot = Some(i);
                self.assocs[i].pcm = Some(j);
                *dig = Some(self.assocs[i].digital);
                self.pcms[j].digital = self.assocs[i].digital;
                break;
            }
        }
    }
}
