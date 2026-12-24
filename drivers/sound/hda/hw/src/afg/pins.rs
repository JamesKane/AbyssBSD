// SPDX-License-Identifier: BSD-2-Clause
//! Pin controls and the commit (`hdaa_audio_prepare_pin_ctrl`,
//! `hdaa_audio_widget_commit`) and jack sensing (`hdaa_sense_init`).

use alloc::vec::Vec;

use super::model::{Bind, Dir, Nid};
use super::parse::{defconf, pincap};
use super::{Config, quirk};
use crate::graph::WidgetKind;

/// Pin widget control bits.
pub mod pin_ctrl {
    /// Headphone amplifier enable.
    pub const HEADPHONE: u32 = 0x80;
    /// Output enable.
    pub const OUTPUT: u32 = 0x40;
    /// Input enable.
    pub const INPUT: u32 = 0x20;
    /// Reference voltage field.
    pub const VREF_MASK: u32 = 0x07;
    /// Reference voltage 50%.
    pub const VREF_50: u32 = 1;
    /// Reference voltage 80%.
    pub const VREF_80: u32 = 4;
    /// Reference voltage 100%.
    pub const VREF_100: u32 = 5;
}

/// A pin to watch for presence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JackSense {
    /// The pin.
    pub nid: Nid,
    /// Its association.
    pub assoc: usize,
    /// It can report changes unsolicited.
    pub unsolicited: bool,
    /// It is the headphone redirection pin of its association, so a
    /// change moves the signal between speakers and headphones.
    pub redirects: bool,
}

impl Config {
    /// The HDMI or DisplayPort pin that `converter` feeds in association
    /// `assoc`, if it does feed one (`hdaa_audio_setup`).
    #[must_use]
    pub fn monitor_pin(&self, assoc: usize, converter: Nid) -> Option<Nid> {
        let a = self.assocs.get(assoc)?;
        let fed = |&(n, _): &(usize, &Nid)| a.dacs.iter().any(|d| d[n] == converter);
        let digital = |nid: Nid| {
            let w = self.widgets.iter().find(|w| w.nid == nid)?;
            Some(w.pin?.cap & (pincap::HDMI | pincap::DISPLAY_PORT) != 0)
        };
        let mut pins = a.pins.iter().enumerate().filter(fed).map(|p| *p.1);
        pins.find(|nid| digital(*nid) == Some(true))
    }

    /// `hdaa_audio_prepare_pin_ctrl`: input pins listen (with a reference
    /// voltage if a quirk says so), output pins drive (headphone pins with
    /// the headphone amplifier), the beep input listens, the rest stay as
    /// found.
    pub(crate) fn prepare_pin_ctrl(&mut self) {
        let quirks = self.quirks;
        for i in 0..self.widgets.len() {
            let w = &self.widgets[i];
            if w.kind != WidgetKind::Pin && !w.was_pin {
                continue;
            }
            let Some(mut pin) = w.pin else { continue };
            let cap = pin.cap;
            let assoc = w.bind.assoc().filter(|&a| self.assocs[a].enabled);
            if !w.enabled {
                continue;
            } else if w.was_pin {
                pin.ctrl |= pin_ctrl::INPUT;
            } else if let Some(a) = assoc {
                if self.assocs[a].dir == Dir::In {
                    if cap & pincap::INPUT != 0 {
                        pin.ctrl |= pin_ctrl::INPUT;
                    }
                    pin.ctrl |= if quirks & quirk::IVREF100 != 0 && cap & pincap::VREF_100 != 0 {
                        pin_ctrl::VREF_100
                    } else if quirks & quirk::IVREF80 != 0 && cap & pincap::VREF_80 != 0 {
                        pin_ctrl::VREF_80
                    } else if quirks & quirk::IVREF50 != 0 && cap & pincap::VREF_50 != 0 {
                        pin_ctrl::VREF_50
                    } else {
                        0
                    };
                } else {
                    if cap & pincap::OUTPUT != 0 {
                        pin.ctrl |= pin_ctrl::OUTPUT;
                    }
                    if cap & pincap::HEADPHONE != 0
                        && defconf::device(pin.config) == defconf::DEV_HP_OUT
                    {
                        pin.ctrl |= pin_ctrl::HEADPHONE;
                    }
                    pin.ctrl |= if quirks & quirk::OVREF100 != 0 && cap & pincap::VREF_100 != 0 {
                        pin_ctrl::VREF_100
                    } else if quirks & quirk::OVREF80 != 0 && cap & pincap::VREF_80 != 0 {
                        pin_ctrl::VREF_80
                    } else if quirks & quirk::OVREF50 != 0 && cap & pincap::VREF_50 != 0 {
                        pin_ctrl::VREF_50
                    } else {
                        0
                    };
                }
            } else {
                continue;
            }
            self.widgets[i].pin = Some(pin);
        }
    }

    /// The commit: controls (`hdaa_audio_ctl_commit`) and the selector part
    /// of `hdaa_audio_widget_commit`, which turns "no choice" into
    /// connection 0.
    pub(crate) fn commit(&mut self) {
        self.ctl_commit();
        for w in &mut self.widgets {
            if w.selected.is_none() {
                w.selected = Some(0);
            }
        }
    }
}

/// The pins `hdaa_sense_init` would watch.
pub(crate) fn jack_sense(c: &Config) -> Vec<JackSense> {
    let mut out = Vec::new();
    for w in &c.widgets {
        if !w.enabled || w.kind != WidgetKind::Pin {
            continue;
        }
        let Some(pin) = w.pin else { continue };
        // hdaa_presence_handler: needs the capability and no override.
        if pin.cap & pincap::PRESENCE_DETECT == 0 || defconf::misc(pin.config) & 1 != 0 {
            continue;
        }
        let Bind::Assoc(a) = w.bind else { continue };
        let assoc = &c.assocs[a];
        out.push(JackSense {
            nid: w.nid,
            assoc: a,
            unsolicited: w.caps & (1 << 7) != 0,
            redirects: assoc.hp_redir.is_some() && assoc.pins[15] == w.nid,
        });
    }
    out
}
