// SPDX-License-Identifier: BSD-2-Clause
//! What a change of a pin's presence does (`hdaa_presence_handler`, `hdaa_hpredir_handler`,
//! `hdaa_autorecsrc_handler`): the headphone pin moves the signal between speakers and
//! headphones, a newly plugged-in input becomes the recording source. The channel matrix
//! (`hdaa_channels_handler`) is not here: FreeBSD 15.1 only reports it.

use super::model::{Bind, Dir, Nid, oss};
use super::parse::{defconf, pincap};
use super::pins::pin_ctrl;
use super::{Config, quirk};
use crate::graph::WidgetKind;

/// What a presence change was, for the driver to carry out and tell about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    /// The pin.
    pub nid: Nid,
    /// Something is plugged in now.
    pub connected: bool,
    /// The pin had not been sensed before (the first look at it).
    pub first: bool,
    /// The pin's association.
    pub assoc: usize,
    /// Whether the association plays or records.
    pub dir: Dir,
    /// The association redirects its output to the headphones, and the pin is the one that
    /// decides.
    pub redirects: bool,
    /// The recording source was chosen: sound device and the OSS device mask now recording.
    pub rec_source: Option<(usize, u32)>,
}

impl Config {
    /// The pin `nid` reads `sensed` (the presence bit of its pin sense). Returns what changed,
    /// or `None` if nothing did (or the pin is not one to sense). The amplifier settings, pin
    /// controls and selectors that follow are read from the configuration afterwards.
    pub fn presence(&mut self, nid: Nid, sensed: bool) -> Option<Presence> {
        let wi = self.index_of(nid)?;
        let w = &self.widgets[wi];
        if !w.enabled || w.kind != WidgetKind::Pin {
            return None;
        }
        let pin = w.pin?;
        if pin.cap & pincap::PRESENCE_DETECT == 0 || defconf::misc(pin.config) & 1 != 0 {
            return None;
        }
        let connected = sensed != (self.quirks & quirk::SENSE_INVERTED != 0);
        let old = pin.connected;
        if old == u8::from(connected) {
            return None;
        }
        self.widgets[wi].pin.as_mut()?.connected = u8::from(connected);
        let Bind::Assoc(a) = self.widgets[wi].bind else {
            return None;
        };
        let redirects = self.assocs[a].hp_redir.is_some() && self.assocs[a].pins[15] == nid;
        if redirects {
            self.hpredir(wi, a, connected);
        }
        let dir = self.assocs[a].dir;
        let rec_source = if dir == Dir::In && old != 2 {
            self.autorecsrc(a, Some(wi))
        } else {
            None
        };
        Some(Presence {
            nid,
            connected,
            first: old == 2,
            assoc: a,
            dir,
            redirects,
            rec_source,
        })
    }

    /// `hdaa_hpredir_handler`: with headphones in, the headphone pin plays and the others of its
    /// association are silent; with none, the other way round. A pin with an input amplifier
    /// that can mute is muted with it, any other has its output enabled or disabled.
    fn hpredir(&mut self, wi: usize, a: usize, connected: bool) {
        let nid = self.widgets[wi].nid;
        match self.ctl_amp_get(nid, Some(Dir::In), -1) {
            Some(ci) if self.ctls[ci].mute => self.ctls[ci].force_mute = !connected,
            _ => self.set_output_enable(wi, connected),
        }
        for j in 0..15 {
            let pj = self.assocs[a].pins[j];
            if pj == 0 {
                continue;
            }
            match self.ctl_amp_get(pj, Some(Dir::In), -1) {
                Some(ci) if self.ctls[ci].mute => self.ctls[ci].force_mute = connected,
                _ => {
                    if let Some(i) = self.index_of(pj) {
                        self.set_output_enable(i, !connected);
                    }
                }
            }
        }
    }

    fn set_output_enable(&mut self, wi: usize, on: bool) {
        if let Some(pin) = self.widgets[wi].pin.as_mut() {
            if on {
                pin.ctrl |= pin_ctrl::OUTPUT;
            } else {
                pin.ctrl &= !pin_ctrl::OUTPUT;
            }
        }
    }

    /// `hdaa_autorecsrc_handler`: with one recording source chosen, a different plugged-in input
    /// takes over: the newest, else the one already chosen, preferring the microphone, then the
    /// monitor, else the first. `w` is the pin that changed (`None` for a first choice).
    fn autorecsrc(&mut self, a: usize, w: Option<usize>) -> Option<(usize, u32)> {
        if !self.assocs[a].mixed {
            return None;
        }
        let pi = self.pcms.iter().position(|p| p.rec == Some(a))?;
        let recsrc = self.mix.get(pi)?.recsrc;
        // Mix and speaker are the program's own choice, and so is a choice of several.
        if recsrc & (oss::bit(oss::IMIX) | oss::bit(oss::SPEAKER)) != 0 || recsrc.count_ones() > 1 {
            return None;
        }
        let (mut mask, mut best) = (0u32, 0u8);
        for i in 0..16 {
            let nid = self.assocs[a].pins[i];
            if nid == 0 {
                continue;
            }
            let Some(w1) = self.widget(nid).filter(|w1| w1.enabled) else {
                continue;
            };
            let Some(connected) = w1.pin.map(|p| p.connected).filter(|&c| c != 0) else {
                continue;
            };
            let prio = if connected == 1 { 2 } else { 1 };
            if prio < best {
                continue;
            }
            if prio > best {
                mask = 0;
                best = prio;
            }
            if let Some(d) = w1.oss_dev {
                mask |= oss::bit(d);
            }
        }
        if mask == 0 {
            return None;
        }
        // The newly connected input first.
        if let Some(d) = w.and_then(|i| self.widgets[i].oss_dev)
            && mask & oss::bit(d) != 0
        {
            mask = oss::bit(d);
        }
        if mask & recsrc != 0 {
            mask &= recsrc;
        }
        if mask & oss::bit(oss::MIC) != 0 {
            mask = oss::bit(oss::MIC);
        }
        if mask & oss::bit(oss::MONITOR) != 0 {
            mask = oss::bit(oss::MONITOR);
        }
        mask = 1 << mask.trailing_zeros();
        Some((pi, self.set_recsrc(pi, mask)))
    }
}
