// SPDX-License-Identifier: BSD-2-Clause
//! Mixers: which controls serve which OSS devices
//! (`hdaa_audio_assign_mixers`, `hdaa_audio_ctl_source_amp`,
//! `hdaa_audio_ctl_dest_amp`), and the state a sound device's mixer has
//! right after attach (`hdaa_audio_ctl_ossmixer_init`, the mixer core's
//! defaults, `hdaa_audio_ctl_set_defaults`, `hdaa_audio_ctl_dev_volume`).

use alloc::vec::Vec;

use super::Config;
use super::model::{AmpSetting, Bind, Dir, MAX_DEPTH, Mixer, Nid, oss};
use crate::graph::WidgetKind;

const LEFT: u32 = 1;
const RIGHT: u32 = 2;

impl Config {
    /// `hdaa_adjust_amp`: the sound device a widget's signal belongs to
    /// learns the OSS device is controllable and its range.
    fn adjust_amp(&mut self, wi: usize, dev: u8, found: i32, minamp: i32, maxamp: i32) {
        let pcm = match self.widgets[wi].bind {
            Bind::Assoc(a) => self.assocs[a].pcm,
            _ => (!self.pcms.is_empty()).then_some(0),
        };
        let Some(p) = pcm else { return };
        let pd = &mut self.pcms[p];
        let d = usize::from(dev);
        if found != 0 {
            pd.oss_mask |= oss::bit(dev);
        }
        if minamp == 0 && maxamp == 0 {
            return;
        }
        if pd.min_amp[d] == 0 && pd.max_amp[d] == 0 {
            pd.min_amp[d] = minamp;
            pd.max_amp[d] = maxamp;
        } else {
            pd.min_amp[d] = pd.min_amp[d].max(minamp);
            pd.max_amp[d] = pd.max_amp[d].min(maxamp);
        }
    }

    /// `hdaa_audio_ctl_source_amp`: finds the controls that scale the
    /// signal of OSS device `dev` from source `nid` on, and their range.
    #[allow(clippy::too_many_arguments, reason = "the C function's signature")]
    fn source_amp(
        &mut self,
        nid: Nid,
        index: i32,
        dev: u8,
        mut ctlable: bool,
        depth: u32,
        minamp: &mut i32,
        maxamp: &mut i32,
    ) -> i32 {
        if !self.spend() {
            return 0;
        }
        let mut found = 0;
        if depth > MAX_DEPTH {
            return found;
        }
        let Some(wi) = self.index_of(nid) else {
            return found;
        };
        if !self.widgets[wi].enabled {
            return found;
        }
        let conns = if depth > 0 {
            self.widgets[wi].conns.iter().filter(|c| c.enabled).count()
        } else {
            0
        };
        let kind = self.widgets[wi].kind;
        // After the first step use the input amplifier; pins have a common
        // input control, so care is needed.
        if depth > 0
            && ctlable
            && (conns == 1 || kind != WidgetKind::Pin)
            && let Some(ci) = self.ctl_amp_get(nid, Some(Dir::In), index)
        {
            self.ctls[ci].oss_mask |= oss::bit(dev);
            found += 1;
            if *minamp == *maxamp {
                *minamp += self.ctls[ci].min_qdb();
                *maxamp += self.ctls[ci].max_qdb();
            }
        }
        // A widget with its own name is traversed on its own.
        if self.widgets[wi].oss_dev.is_some() && depth > 0 {
            return found;
        }
        if matches!(kind, WidgetKind::Input | WidgetKind::Pin) && depth > 0 {
            return found;
        }
        // Record that this widget exports such signal.
        self.widgets[wi].oss_mask |= oss::bit(dev);
        // Mixed signals cannot be controlled farther on.
        if conns > 1 && kind == WidgetKind::Mixer {
            ctlable = false;
        }
        if ctlable && let Some(ci) = self.ctl_amp_get(nid, Some(Dir::Out), -1) {
            self.ctls[ci].oss_mask |= oss::bit(dev);
            found += 1;
            if *minamp == *maxamp {
                *minamp += self.ctls[ci].min_qdb();
                *maxamp += self.ctls[ci].max_qdb();
            }
        }
        let (mut cmin, mut cmax) = (0, 0);
        for i in 0..self.widgets.len() {
            if !self.widgets[i].enabled {
                continue;
            }
            for j in 0..self.widgets[i].conns.len() {
                let c = self.widgets[i].conns[j];
                if c.enabled && c.nid == nid {
                    let (mut tmin, mut tmax) = (0, 0);
                    let wn = self.widgets[i].nid;
                    found += self.source_amp(
                        wn,
                        i32::try_from(j).unwrap_or(0),
                        dev,
                        ctlable,
                        depth + 1,
                        &mut tmin,
                        &mut tmax,
                    );
                    if cmin == 0 && cmax == 0 {
                        cmin = tmin;
                        cmax = tmax;
                    } else if tmin != tmax {
                        cmin = cmin.max(tmin);
                        cmax = cmax.min(tmax);
                    }
                }
            }
        }
        if *minamp == *maxamp && cmin < cmax {
            *minamp += cmin;
            *maxamp += cmax;
        }
        found
    }

    /// How many enabled connections lead from enabled widgets to `nid`.
    fn consumers(&self, nid: Nid) -> usize {
        self.widgets
            .iter()
            .filter(|w| w.enabled)
            .flat_map(|w| w.conns.iter())
            .filter(|c| c.enabled && c.nid == nid)
            .count()
    }

    /// Whether a node with `consumers` consumers may not be touched
    /// (except at a real headphone redirection's duplication point).
    fn shared_signal(&self, wi: usize, consumers: usize) -> bool {
        let w = &self.widgets[wi];
        let redir_dup = w.bind.assoc().is_some_and(|a| {
            self.assocs[a].hp_redir.is_some()
                && !self.assocs[a].fake_redir
                && w.seq_mask & (1 << 15) != 0
        });
        (consumers == 2 && !redir_dup) || consumers > 2
    }

    /// `hdaa_audio_ctl_dest_amp`: the same toward a destination.
    fn dest_amp(
        &mut self,
        nid: Nid,
        index: i32,
        dev: u8,
        depth: u32,
        minamp: &mut i32,
        maxamp: &mut i32,
    ) -> i32 {
        if !self.spend() {
            return 0;
        }
        let mut found = 0;
        if depth > MAX_DEPTH {
            return found;
        }
        let Some(wi) = self.index_of(nid) else {
            return found;
        };
        if !self.widgets[wi].enabled {
            return found;
        }
        if depth > 0 {
            let consumers = self.consumers(nid);
            if self.shared_signal(wi, consumers) {
                return found;
            }
            if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::Out), -1) {
                self.ctls[ci].oss_mask |= oss::bit(dev);
                found += 1;
                if *minamp == *maxamp {
                    *minamp += self.ctls[ci].min_qdb();
                    *maxamp += self.ctls[ci].max_qdb();
                }
            }
        }
        if self.widgets[wi].kind == WidgetKind::Pin && depth > 0 {
            return found;
        }
        let (mut cmin, mut cmax) = (0, 0);
        for i in 0..self.widgets[wi].conns.len() {
            let c = self.widgets[wi].conns[i];
            if !c.enabled {
                continue;
            }
            let ii = i32::try_from(i).unwrap_or(0);
            if index >= 0 && ii != index {
                continue;
            }
            let (mut tmin, mut tmax) = (0, 0);
            if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::In), ii) {
                self.ctls[ci].oss_mask |= oss::bit(dev);
                found += 1;
                if *minamp == *maxamp {
                    tmin += self.ctls[ci].min_qdb();
                    tmax += self.ctls[ci].max_qdb();
                }
            }
            found += self.dest_amp(c.nid, -1, dev, depth + 1, &mut tmin, &mut tmax);
            if cmin == 0 && cmax == 0 {
                cmin = tmin;
                cmax = tmax;
            } else if tmin != tmax {
                cmin = cmin.max(tmin);
                cmax = cmax.min(tmax);
            }
        }
        if *minamp == *maxamp && cmin < cmax {
            *minamp += cmin;
            *maxamp += cmax;
        }
        found
    }

    /// `hdaa_audio_assign_mixers`.
    pub(crate) fn assign_mixers(&mut self) {
        for i in 0..self.widgets.len() {
            if !self.widgets[i].enabled {
                continue;
            }
            let (mut minamp, mut maxamp) = (0, 0);
            let (nid, kind, oss_dev) = {
                let w = &self.widgets[i];
                (w.nid, w.kind, w.oss_dev)
            };
            let dir = self.widgets[i].bind.assoc().map(|a| self.assocs[a].dir);
            if kind == WidgetKind::Output
                || kind == WidgetKind::BeepGenerator
                || (kind == WidgetKind::Pin && dir == Some(Dir::In))
            {
                let Some(dev) = oss_dev else { continue };
                let found = self.source_amp(nid, -1, dev, true, 0, &mut minamp, &mut maxamp);
                self.adjust_amp(i, dev, found, minamp, maxamp);
            } else if kind == WidgetKind::Input {
                let found = self.dest_amp(nid, -1, oss::RECLEV, 0, &mut minamp, &mut maxamp);
                self.adjust_amp(i, oss::RECLEV, found, minamp, maxamp);
            } else if kind == WidgetKind::Pin && dir == Some(Dir::Out) {
                let found = self.dest_amp(nid, -1, oss::VOLUME, 0, &mut minamp, &mut maxamp);
                self.adjust_amp(i, oss::VOLUME, found, minamp, maxamp);
            }
            if oss_dev == Some(oss::IMIX) {
                minamp = 0;
                maxamp = 0;
                let mut found =
                    self.source_amp(nid, -1, oss::IMIX, true, 0, &mut minamp, &mut maxamp);
                if minamp == maxamp {
                    // Unable to control the input monitor as a source: try
                    // as a destination.
                    found += self.dest_amp(nid, -1, oss::IMIX, 0, &mut minamp, &mut maxamp);
                    self.widgets[i].imix_as_dst = true;
                }
                self.adjust_amp(i, oss::IMIX, found, minamp, maxamp);
            }
            if self.widgets[i].adc_monitor {
                for j in 0..self.widgets[i].conns.len() {
                    let c = self.widgets[i].conns[j];
                    if !c.enabled {
                        continue;
                    }
                    let Some(cw) = self.widget(c.nid) else {
                        continue;
                    };
                    if !cw.enabled || cw.bind == Bind::Unbound {
                        continue;
                    }
                    if cw
                        .bind
                        .assoc()
                        .is_some_and(|a| self.assocs[a].dir != Dir::In)
                    {
                        continue;
                    }
                    minamp = 0;
                    maxamp = 0;
                    let found = self.dest_amp(
                        nid,
                        i32::try_from(j).unwrap_or(0),
                        oss::IGAIN,
                        0,
                        &mut minamp,
                        &mut maxamp,
                    );
                    self.adjust_amp(i, oss::IGAIN, found, minamp, maxamp);
                }
            }
        }
    }

    /// Names and mixers of the sound devices, as attach leaves them.
    pub(crate) fn finish_pcms(&mut self) {
        for pi in 0..self.pcms.len() {
            self.pcms[pi].name = self.pcm_name(pi);
            self.pcms[pi].location = self.pcm_location(pi);
            self.mixer_attach(pi);
        }
    }

    /// The path of `hdaa_pcm_attach` from the mixer's creation to
    /// `hdaa_audio_ctl_set_defaults`.
    fn mixer_attach(&mut self, pi: usize) {
        let mut ms = MixState::new();
        self.ossmixer_init(pi, &mut ms);
        // The mixer core sets each device to its default level, then
        // chooses a default recording source.
        const DEFAULTS: [(u8, u8); 11] = [
            (oss::VOLUME, 75),
            (1, 50),
            (2, 50),
            (3, 75),
            (oss::PCM, 75),
            (oss::SPEAKER, 75),
            (oss::LINE, 75),
            (oss::MIC, 25),
            (oss::CD, 75),
            (oss::IGAIN, 0),
            (oss::LINE1, 75),
        ];
        const MORE: [(u8, u8); 4] = [
            (oss::VIDEO, 75),
            (oss::RECLEV, 75),
            (oss::OGAIN, 50),
            (oss::MONITOR, 75),
        ];
        for dev in 0..oss::COUNT as u8 {
            let v = DEFAULTS
                .iter()
                .chain(MORE.iter())
                .find(|&&(d, _)| d == dev)
                .map_or(0, |&(_, v)| v);
            self.mixer_set(pi, &mut ms, dev, v, v);
        }
        self.mixer_set_recsrc(pi, &mut ms, 0);
        self.set_defaults(pi, &mut ms);
        let pcm = &mut self.pcms[pi];
        pcm.mixer = Mixer {
            devs: ms.devs,
            rec_devs: ms.recdevs,
            rec_src: ms.recsrc_core,
            level: ms.level,
            soft_pcm: ms.soft_pcm,
            master_is_pcm: ms.realdev[usize::from(oss::VOLUME)].is_none(),
        };
        self.mix.push(ms);
    }

    /// A program set mixer control `dev` of sound device `pcm` to `left`, `right` percent
    /// (the mixer core's `mixer_set`): the amplifier values change as the configuration
    /// decides; [`Config::amp_settings`] and [`Config::eapd_settings`] say what to write.
    pub fn set_level(&mut self, pcm: usize, dev: u8, left: u8, right: u8) {
        if pcm >= self.mix.len() {
            return;
        }
        let mut ms = core::mem::replace(&mut self.mix[pcm], MixState::new());
        self.mixer_set(pcm, &mut ms, dev, left, right);
        self.mix[pcm] = ms;
    }

    /// A program chose the recording sources `src` on sound device `pcm`
    /// (`mixer_setrecsrc`); returns the sources now recording. The selectors that change are in
    /// [`Config::selections`].
    pub fn set_recsrc(&mut self, pcm: usize, src: u32) -> u32 {
        if pcm >= self.mix.len() {
            return 0;
        }
        let mut ms = core::mem::replace(&mut self.mix[pcm], MixState::new());
        self.mixer_set_recsrc(pcm, &mut ms, src);
        let now = ms.recsrc_core;
        self.mix[pcm] = ms;
        now
    }

    /// The amplifier settings to write, for every control (`hdaa_audio_ctl_amp_set`).
    #[must_use]
    pub fn amp_settings(&self) -> Vec<AmpSetting> {
        self.ctls
            .iter()
            .map(|c| AmpSetting {
                nid: self.widgets[c.widget].nid,
                register: c.register(),
                // `hdaa_audio_ctl_amp_set`: a forced mute overrides what the mixer wants.
                left: if c.force_mute {
                    0
                } else {
                    c.left.clamp(0, c.step) as u8
                },
                right: if c.force_mute {
                    0
                } else {
                    c.right.clamp(0, c.step) as u8
                },
                mute_left: c.force_mute || c.muted & LEFT != 0,
                mute_right: c.force_mute || c.muted & RIGHT != 0,
            })
            .collect()
    }

    /// The external amplifier enable words to write: `(pin, bits)` for each pin that has one.
    #[must_use]
    pub fn eapd_settings(&self) -> Vec<(Nid, u8)> {
        self.widgets
            .iter()
            .filter(|w| w.enabled)
            .filter_map(|w| w.eapd.map(|e| (w.nid, e as u8)))
            .collect()
    }

    /// `hdaa_audio_ctl_ossmixer_init`.
    fn ossmixer_init(&mut self, pi: usize, ms: &mut MixState) {
        ms.left = [100; oss::COUNT];
        ms.right = [100; oss::COUNT];
        let mut mask = self.pcms[pi].oss_mask;
        let (play, rec) = (self.pcms[pi].play, self.pcms[pi].rec);
        if let Some(pa) = play {
            // EAPD is the output gain control.
            if self.widgets.iter().any(|w| {
                w.enabled
                    && w.kind == WidgetKind::Pin
                    && w.eapd.is_some()
                    && w.bind == Bind::Assoc(pa)
            }) {
                mask |= oss::bit(oss::OGAIN);
            }
            let pcm = &self.pcms[pi];
            let pcm_dev = usize::from(oss::PCM);
            if mask & oss::bit(oss::PCM) == 0
                || self.quirks & super::quirk::SOFT_PCM_VOLUME != 0
                || pcm.min_amp[pcm_dev] == pcm.max_amp[pcm_dev]
            {
                mask |= oss::bit(oss::PCM);
                ms.soft_pcm = true;
            }
            if mask & oss::bit(oss::VOLUME) == 0 {
                mask |= oss::bit(oss::VOLUME);
                ms.child[usize::from(oss::VOLUME)] = oss::bit(oss::PCM);
                ms.parent[pcm_dev] = Some(oss::VOLUME);
                ms.realdev[usize::from(oss::VOLUME)] = None;
            }
        }
        let mut recmask = 0u32;
        if let Some(ra) = rec {
            for i in 0..16 {
                let dac = self.assocs[ra].dacs[0][i];
                let Some(w) = self.widget(dac).filter(|w| dac != 0 && w.enabled) else {
                    continue;
                };
                for c in w.conns.iter().filter(|c| c.enabled) {
                    let Some(cw) = self.widget(c.nid).filter(|cw| cw.enabled) else {
                        continue;
                    };
                    if cw.bind != Bind::Assoc(ra) && cw.bind != Bind::Any {
                        continue;
                    }
                    recmask |= cw.oss_mask;
                }
            }
        }
        let all = (1u32 << oss::COUNT) - 1;
        recmask &= all;
        mask &= all;
        self.pcms[pi].oss_mask = mask;
        ms.recdevs = recmask;
        ms.devs = mask;
    }

    /// The mixer core's `mixer_set`: scales through a parent or children,
    /// and calls the codec's mixer for a real device.
    fn mixer_set(&mut self, pi: usize, ms: &mut MixState, dev: u8, l: u8, r: u8) {
        let d = usize::from(dev);
        if d >= oss::COUNT || ms.devs & oss::bit(dev) == 0 {
            return;
        }
        let (l, r) = (u32::from(l.min(100)), u32::from(r.min(100)));
        let realdev = ms.realdev[d];
        let soft = |ms: &MixState, dev| dev == oss::PCM && ms.soft_pcm;
        if let Some(parent) = ms.parent[d] {
            let (pl, pr) = ms.level[usize::from(parent)];
            let (tl, tr) = (l * u32::from(pl) / 100, r * u32::from(pr) / 100);
            if !soft(ms, dev)
                && let Some(rd) = realdev
            {
                self.ossmixer_set(pi, ms, rd, tl as u8, tr as u8);
            }
        } else if ms.child[d] != 0 {
            for i in 0..oss::COUNT {
                if ms.child[d] & (1 << i) == 0 || ms.parent[i] != Some(dev) {
                    continue;
                }
                let (cl, cr) = ms.level[i];
                let (tl, tr) = (l * u32::from(cl) / 100, r * u32::from(cr) / 100);
                if !(i == usize::from(oss::PCM) && ms.soft_pcm)
                    && let Some(rd) = ms.realdev[i]
                {
                    self.ossmixer_set(pi, ms, rd, tl as u8, tr as u8);
                }
            }
            if let Some(rd) = realdev {
                self.ossmixer_set(pi, ms, rd, l as u8, r as u8);
            }
        } else if !soft(ms, dev)
            && let Some(rd) = realdev
        {
            self.ossmixer_set(pi, ms, rd, l as u8, r as u8);
        }
        ms.level[d] = (l as u8, r as u8);
    }

    /// `hdaa_audio_ctl_ossmixer_set`.
    fn ossmixer_set(&mut self, pi: usize, ms: &mut MixState, dev: u8, left: u8, right: u8) {
        let d = usize::from(dev);
        ms.left[d] = left;
        ms.right[d] = right;
        if dev == oss::OGAIN {
            // The external amplifier enable is the output gain.
            if let Some(w) = self
                .widgets
                .iter_mut()
                .find(|w| w.enabled && w.kind == WidgetKind::Pin && w.eapd.is_some())
                && let Some(e) = w.eapd.as_mut()
            {
                if left == 0 {
                    *e &= !2;
                } else {
                    *e |= 2;
                }
            }
            return;
        }
        self.dev_volume(pi, ms, dev);
    }

    /// `mixer_setrecsrc` and `hdaa_audio_ctl_ossmixer_setrecsrc`.
    fn mixer_set_recsrc(&mut self, pi: usize, ms: &mut MixState, src: u32) {
        let mut src = src & ms.recdevs;
        if src == 0 {
            src = ms.recdevs & oss::bit(oss::MIC);
        }
        if src == 0 {
            src = ms.recdevs & oss::bit(oss::MONITOR);
        }
        if src == 0 {
            src = ms.recdevs & oss::bit(oss::LINE);
        }
        if src == 0 && ms.recdevs != 0 {
            src = 1 << ms.recdevs.trailing_zeros();
        }
        ms.recsrc_core = self.ossmixer_setrecsrc(pi, ms, src);
    }

    fn ossmixer_setrecsrc(&mut self, pi: usize, ms: &mut MixState, src: u32) -> u32 {
        let Some(ra) = self.pcms[pi].rec else {
            return 0;
        };
        // Non-mixed associations always record everything.
        if !self.assocs[ra].mixed {
            return ms.recdevs;
        }
        let mut ret = u32::MAX;
        for j in 0..self.assocs[ra].num_chans.min(2) {
            let ch = self.assocs[ra].chans[j];
            let conv: Vec<Nid> = self
                .chans
                .get(ch)
                .map_or_else(Vec::new, |c| c.converters.clone());
            for nid in conv {
                if self.widget(nid).is_some_and(|w| w.enabled) {
                    ret &= self.recsel_comm(src, nid, 0);
                }
            }
        }
        if ret == u32::MAX {
            ret = 0;
        }
        // Some controls are shared: reset volumes for the previously
        // chosen devices, which may no longer affect the signal.
        let (play, rec, index) = (self.pcms[pi].play, self.pcms[pi].rec, self.pcms[pi].index);
        for ci in 0..self.ctls.len() {
            let c = &self.ctls[ci];
            if !c.enabled || c.oss_mask & ms.recsrc == 0 {
                continue;
            }
            let wb = self.widgets[c.widget].bind;
            let mine = (play.is_some() && wb == Bind::Assoc(play.unwrap_or(0)))
                || (rec.is_some() && wb == Bind::Assoc(rec.unwrap_or(0)))
                || (index == 0 && wb == Bind::Any);
            if !mine {
                continue;
            }
            for j in 0..oss::COUNT {
                if ms.recsrc & (1 << j) != 0 {
                    let c = &mut self.ctls[ci];
                    c.dev_left[j] = 0;
                    c.dev_right[j] = 0;
                    c.dev_mute[j] = 0;
                }
            }
        }
        // Set volumes for controls related to devices selected both before
        // and now.
        for j in 0..oss::COUNT {
            if (ret | ms.recsrc) & (1 << j) != 0 {
                self.dev_volume(pi, ms, j as u8);
            }
        }
        ms.recsrc = ret;
        ret
    }

    /// `hdaa_audio_ctl_recsel_comm`: commutes recording source `src` along
    /// the paths below `nid`.
    fn recsel_comm(&mut self, src: u32, nid: Nid, depth: u32) -> u32 {
        if !self.spend() {
            return 0;
        }
        if depth > MAX_DEPTH {
            return 0;
        }
        let Some(wi) = self.index_of(nid) else {
            return 0;
        };
        if !self.widgets[wi].enabled {
            return 0;
        }
        let mut res = 0;
        for i in 0..self.widgets[wi].conns.len() {
            let c = self.widgets[wi].conns[i];
            if !c.enabled {
                continue;
            }
            let Some(ci) = self.index_of(c.nid) else {
                continue;
            };
            let (cen, cbind, cmask, cdev) = {
                let cw = &self.widgets[ci];
                (cw.enabled, cw.bind, cw.oss_mask, cw.oss_dev)
            };
            if !cen || cbind == Bind::Unbound {
                continue;
            }
            // Trace the signal to its source if needed.
            if src & cmask != 0 {
                if cdev.is_none() {
                    res |= self.recsel_comm(src, c.nid, depth + 1);
                } else {
                    res |= cmask;
                }
            }
            if self.widgets[wi].kind == WidgetKind::Mixer {
                let Some(ctl) = self.ctl_amp_get(nid, Some(Dir::In), i32::try_from(i).unwrap_or(0))
                else {
                    continue;
                };
                // Mute the inputs the requested sources do not include.
                let muted = src & cmask == 0;
                if muted != self.ctls[ctl].force_mute {
                    self.ctls[ctl].force_mute = muted;
                }
            } else {
                if self.widgets[wi].conns.len() == 1 {
                    break;
                }
                if src & cmask == 0 {
                    continue;
                }
                self.widgets[wi].selected = Some(i);
                break;
            }
        }
        res
    }

    /// `hdaa_audio_ctl_dev_set`: records one OSS device's contribution to
    /// a control and sets the control to the sum.
    fn dev_set(&mut self, ci: usize, dev: u8, mute: u32, left: &mut i32, right: &mut i32) {
        let d = usize::from(dev);
        let c = &mut self.ctls[ci];
        c.dev_left[d] = *left;
        c.dev_right[d] = *right;
        c.dev_mute[d] = mute;
        let (mut sl, mut sr, mut sm, mut zl, mut zr) = (0, 0, 0u32, 0, 0);
        for i in 0..oss::COUNT {
            sl += c.dev_left[i];
            sr += c.dev_right[i];
            sm |= c.dev_mute[i];
            if i == d {
                continue;
            }
            zl += c.dev_left[i];
            zr += c.dev_right[i];
        }
        let (lval, rval) = (c.qdb_to_val(sl), c.qdb_to_val(sr));
        *left -= c.val_to_qdb(lval) - c.val_to_qdb(c.qdb_to_val(zl));
        *right -= c.val_to_qdb(rval) - c.val_to_qdb(c.qdb_to_val(zr));
        self.ctl_amp_set(ci, Some(sm), Some(lval), Some(rval));
    }

    /// `hdaa_audio_ctl_source_volume`.
    #[allow(clippy::too_many_arguments, reason = "the C function's signature")]
    fn source_volume(
        &mut self,
        dev: u8,
        nid: Nid,
        index: i32,
        mute: u32,
        left: i32,
        right: i32,
        depth: u32,
    ) {
        if !self.spend() {
            return;
        }
        let (mut left, mut right) = (left, right);
        if depth > MAX_DEPTH {
            return;
        }
        let Some(wi) = self.index_of(nid) else { return };
        if !self.widgets[wi].enabled {
            return;
        }
        let conns = if depth > 0 {
            self.widgets[wi].conns.iter().filter(|c| c.enabled).count()
        } else {
            0
        };
        let kind = self.widgets[wi].kind;
        if depth > 0
            && (conns == 1 || kind != WidgetKind::Pin)
            && let Some(ci) = self.ctl_amp_get(nid, Some(Dir::In), index)
        {
            self.dev_set(ci, dev, mute, &mut left, &mut right);
        }
        if self.widgets[wi].oss_dev.is_some() && depth > 0 {
            return;
        }
        if matches!(kind, WidgetKind::Input | WidgetKind::Pin) && depth > 0 {
            return;
        }
        let idx = usize::try_from(index).ok();
        if conns > 1 && (kind == WidgetKind::Mixer || self.widgets[wi].selected != idx) {
            return;
        }
        if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::Out), -1) {
            self.dev_set(ci, dev, mute, &mut left, &mut right);
        }
        for i in 0..self.widgets.len() {
            if !self.widgets[i].enabled {
                continue;
            }
            for j in 0..self.widgets[i].conns.len() {
                let c = self.widgets[i].conns[j];
                if c.enabled && c.nid == nid {
                    let wn = self.widgets[i].nid;
                    self.source_volume(
                        dev,
                        wn,
                        i32::try_from(j).unwrap_or(0),
                        mute,
                        left,
                        right,
                        depth + 1,
                    );
                }
            }
        }
    }

    /// `hdaa_audio_ctl_dest_volume`.
    #[allow(clippy::too_many_arguments, reason = "the C function's signature")]
    fn dest_volume(
        &mut self,
        dev: u8,
        nid: Nid,
        index: i32,
        mute: u32,
        left: i32,
        right: i32,
        depth: u32,
    ) {
        if !self.spend() {
            return;
        }
        if depth > MAX_DEPTH {
            return;
        }
        let Some(wi) = self.index_of(nid) else { return };
        if !self.widgets[wi].enabled {
            return;
        }
        let (mut left, mut right) = (left, right);
        if depth > 0 {
            let consumers = self.consumers(nid);
            if self.shared_signal(wi, consumers) {
                return;
            }
            if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::Out), -1) {
                self.dev_set(ci, dev, mute, &mut left, &mut right);
            }
        }
        if self.widgets[wi].kind == WidgetKind::Pin && depth > 0 {
            return;
        }
        for i in 0..self.widgets[wi].conns.len() {
            let c = self.widgets[wi].conns[i];
            if !c.enabled {
                continue;
            }
            let ii = i32::try_from(i).unwrap_or(0);
            if index >= 0 && ii != index {
                continue;
            }
            let (mut cl, mut cr) = (left, right);
            if let Some(ci) = self.ctl_amp_get(nid, Some(Dir::In), ii) {
                self.dev_set(ci, dev, mute, &mut cl, &mut cr);
            }
            self.dest_volume(dev, c.nid, -1, mute, cl, cr, depth + 1);
        }
    }

    /// `hdaa_audio_ctl_dev_volume`: all controls of OSS device `dev` of
    /// sound device `pi` follow its level.
    fn dev_volume(&mut self, pi: usize, ms: &MixState, dev: u8) {
        let d = usize::from(dev);
        let pcm = &self.pcms[pi];
        let (min, max) = (pcm.min_amp[d], pcm.max_amp[d]);
        let (play, rec, index) = (pcm.play, pcm.rec, pcm.index);
        let mut mute = 0;
        let level = |v: u8, flag: u32, mute: &mut u32| {
            if v == 0 {
                *mute |= flag;
                -4000
            } else {
                ((max - min) * i32::from(v) + 50) / 100 + min
            }
        };
        let lvol = level(ms.left[d], LEFT, &mut mute);
        let rvol = level(ms.right[d], RIGHT, &mut mute);
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled {
                continue;
            }
            match w.bind {
                Bind::Assoc(a) => {
                    if Some(a) != play && Some(a) != rec {
                        continue;
                    }
                }
                _ => {
                    if index != 0 {
                        continue;
                    }
                }
            }
            let (nid, kind, oss_dev, monitor, imix_dst) =
                (w.nid, w.kind, w.oss_dev, w.adc_monitor, w.imix_as_dst);
            let adir = w.bind.assoc().map(|a| self.assocs[a].dir);
            if dev == oss::RECLEV && kind == WidgetKind::Input {
                self.dest_volume(dev, nid, -1, mute, lvol, rvol, 0);
                continue;
            }
            if dev == oss::VOLUME && kind == WidgetKind::Pin && adir == Some(Dir::Out) {
                self.dest_volume(dev, nid, -1, mute, lvol, rvol, 0);
                continue;
            }
            if dev == oss::IGAIN && monitor {
                for j in 0..self.widgets[i].conns.len() {
                    let c = self.widgets[i].conns[j];
                    if !c.enabled {
                        continue;
                    }
                    let Some(cw) = self.widget(c.nid).filter(|cw| cw.enabled) else {
                        continue;
                    };
                    if cw.bind == Bind::Unbound {
                        continue;
                    }
                    if cw
                        .bind
                        .assoc()
                        .is_some_and(|a| self.assocs[a].dir != Dir::In)
                    {
                        continue;
                    }
                    self.dest_volume(dev, nid, i32::try_from(j).unwrap_or(0), mute, lvol, rvol, 0);
                }
                continue;
            }
            if oss_dev != Some(dev) {
                continue;
            }
            self.source_volume(dev, nid, -1, mute, lvol, rvol, 0);
            if dev == oss::IMIX && imix_dst {
                self.dest_volume(dev, nid, -1, mute, lvol, rvol, 0);
            }
        }
    }

    /// `hdaa_audio_ctl_set_defaults`: 100% for output gain, 0 for input
    /// gain, +20 dB for microphone and monitor, -10 dB for analog volume,
    /// 0 dB for the rest.
    fn set_defaults(&mut self, pi: usize, ms: &mut MixState) {
        for dev in 0..oss::COUNT as u8 {
            if self.pcms[pi].oss_mask & oss::bit(dev) == 0 {
                continue;
            }
            let d = usize::from(dev);
            let (min, max) = (self.pcms[pi].min_amp[d], self.pcms[pi].max_amp[d]);
            let digital = self.pcms[pi].digital != 0;
            let vol: i32 = if dev == oss::OGAIN {
                100
            } else if dev == oss::IGAIN {
                0
            } else {
                let amp = if dev == oss::MIC || dev == oss::MONITOR {
                    20 * 4
                } else if dev == oss::VOLUME && !digital {
                    -10 * 4
                } else {
                    0
                };
                if max - min <= 0 {
                    100
                } else {
                    (((amp - min) * 100 + (max - min) / 2) / (max - min)).clamp(1, 100)
                }
            };
            self.mixer_set(pi, ms, dev, vol as u8, vol as u8);
        }
    }
}

/// The mixer core's and `hdaa`'s per-device state while a mixer is set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MixState {
    devs: u32,
    recdevs: u32,
    level: [(u8, u8); oss::COUNT],
    parent: [Option<u8>; oss::COUNT],
    child: [u32; oss::COUNT],
    realdev: [Option<u8>; oss::COUNT],
    soft_pcm: bool,
    /// `hdaa`'s own per-device levels (`pdevinfo->left`/`right`).
    left: [u8; oss::COUNT],
    right: [u8; oss::COUNT],
    /// `pdevinfo->recsrc`.
    pub(super) recsrc: u32,
    /// The mixer core's recording source.
    recsrc_core: u32,
}

impl MixState {
    pub(crate) fn new() -> Self {
        let mut realdev = [None; oss::COUNT];
        for (i, r) in realdev.iter_mut().enumerate() {
            *r = Some(i as u8);
        }
        Self {
            devs: 0,
            recdevs: 0,
            level: [(0, 0); oss::COUNT],
            parent: [None; oss::COUNT],
            child: [0; oss::COUNT],
            realdev,
            soft_pcm: false,
            left: [100; oss::COUNT],
            right: [100; oss::COUNT],
            recsrc: 0,
            recsrc_core: 0,
        }
    }
}

/// The enabled controls of sound device `pcm` serving OSS device `dev`.
pub(crate) fn controls_for(c: &Config, pcm: usize, dev: u8) -> Vec<usize> {
    let Some(p) = c.pcms.get(pcm) else {
        return Vec::new();
    };
    c.ctls
        .iter()
        .enumerate()
        .filter(|(_, ctl)| {
            ctl.enabled && ctl.oss_mask & oss::bit(dev) != 0 && {
                match c.widgets[ctl.widget].bind {
                    Bind::Assoc(a) => Some(a) == p.play || Some(a) == p.rec,
                    _ => p.index == 0,
                }
            }
        })
        .map(|(i, _)| i)
        .collect()
}
