// SPDX-License-Identifier: BSD-2-Clause
//! Amplifier controls (`hdaa_audio_ctl_parse`, `hdaa_audio_ctl_amp_get`,
//! `hdaa_audio_ctl_amp_set`, `hdaa_audio_ctl_commit`).

use alloc::vec::Vec;

use super::Config;
use super::model::{Ctl, Dir, oss};
use crate::graph::WidgetKind;

/// Both channels muted (`HDAA_AMP_MUTE_ALL`).
pub(crate) const MUTE_ALL: u32 = 3;
/// Neither channel muted.
pub(crate) const MUTE_NONE: u32 = 0;

fn new_ctl(
    widget: usize,
    child: Option<usize>,
    index: usize,
    cap: u32,
    dir: Dir,
    ndir: Dir,
) -> Ctl {
    let offset = (cap & 0x7f) as i32;
    Ctl {
        widget,
        child,
        enabled: true,
        index,
        dir,
        ndir,
        mute: cap >> 31 != 0,
        step: ((cap >> 8) & 0x7f) as i32,
        size: ((cap >> 16) & 0x7f) as i32,
        offset,
        left: offset,
        right: offset,
        force_mute: false,
        muted: 0,
        oss_mask: 0,
        dev_left: [0; oss::COUNT],
        dev_right: [0; oss::COUNT],
        dev_mute: [0; oss::COUNT],
    }
}

impl Config {
    /// `hdaa_audio_ctl_parse`: a control for each amplifier of each enabled
    /// widget, and for a mixer or selector one per connected enabled child.
    pub(crate) fn ctl_parse(&mut self) {
        let mut ctls: Vec<Ctl> = Vec::new();
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if !w.enabled {
                continue;
            }
            let (ocap, icap) = (w.out_amp_cap, w.in_amp_cap);
            if ocap != 0 {
                let ndir = if w.is_pin() || w.was_pin {
                    Dir::In
                } else {
                    Dir::Out
                };
                ctls.push(new_ctl(i, None, 0, ocap, Dir::Out, ndir));
            }
            if icap != 0 {
                match w.kind {
                    WidgetKind::Selector | WidgetKind::Mixer => {
                        for j in 0..w.conns.len() {
                            let Some(ci) = self.index_of(w.conns[j].nid) else {
                                continue;
                            };
                            if !self.widgets[ci].enabled {
                                continue;
                            }
                            ctls.push(new_ctl(i, Some(ci), j, icap, Dir::In, Dir::In));
                        }
                    }
                    _ => {
                        let ndir = if w.is_pin() { Dir::Out } else { Dir::In };
                        ctls.push(new_ctl(i, None, 0, icap, Dir::In, ndir));
                    }
                }
            }
        }
        self.ctls = ctls;
    }

    /// `hdaa_audio_ctl_amp_get` with a count of one: the first enabled
    /// control of widget `nid` whose flow direction is `ndir` (any if
    /// `None`), and, for a mixer or selector input, whose index is `index`
    /// (any if negative).
    pub(crate) fn ctl_amp_get(&self, nid: u8, ndir: Option<Dir>, index: i32) -> Option<usize> {
        self.ctls.iter().position(|c| {
            c.enabled
                && self.widgets[c.widget].nid == nid
                && ndir.is_none_or(|d| c.ndir == d)
                && !(index >= 0
                    && c.ndir == Dir::In
                    && c.dir == c.ndir
                    && c.index as i64 != i64::from(index))
        })
    }

    /// Silences a control for good (the pattern the disable passes repeat).
    pub(crate) fn ctl_kill(&mut self, ci: usize) {
        let c = &mut self.ctls[ci];
        c.force_mute = true;
        c.muted = MUTE_ALL;
        c.left = 0;
        c.right = 0;
        c.enabled = false;
    }

    /// `hdaa_audio_ctl_amp_set`: records new values (`None` keeps the old)
    /// for the driver to write.
    pub(crate) fn ctl_amp_set(
        &mut self,
        ci: usize,
        mute: Option<u32>,
        left: Option<i32>,
        right: Option<i32>,
    ) {
        let c = &mut self.ctls[ci];
        if let Some(m) = mute {
            c.muted = m;
        }
        if let Some(l) = left {
            c.left = l;
        }
        if let Some(r) = right {
            c.right = r;
        }
    }

    /// `hdaa_audio_ctl_commit`: mutes disabled and mixer-controlled
    /// controls, and sets fixed ones to 0 dB.
    pub(crate) fn ctl_commit(&mut self) {
        for ci in 0..self.ctls.len() {
            let c = &self.ctls[ci];
            if !c.enabled || c.oss_mask != 0 {
                self.ctl_amp_set(ci, Some(MUTE_ALL), Some(0), Some(0));
                continue;
            }
            let z = c.offset.min(c.step);
            self.ctl_amp_set(ci, Some(MUTE_NONE), Some(z), Some(z));
        }
    }
}
