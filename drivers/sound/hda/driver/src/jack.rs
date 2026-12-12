// SPDX-License-Identifier: BSD-2-Clause
//! Jack detection for an audio function group (`hdaa_sense_init`, `hdaa_presence_handler`,
//! `hdaa_jack_poll_callback`): each pin that can tell whether something is plugged into it is
//! looked at, and a change goes through the configuration, which moves the signal between
//! speakers and headphones or picks the recording source, and tells `devd`.
//!
//! FreeBSD takes the pins' unsolicited responses where they have them and polls only the
//! headphone redirection pin; this driver has no interrupt, so it polls every pin. The same
//! thread reads the general purpose pins' registers for `dev.hdaa.N.gpio_state` and the others,
//! so those values are as old as one round.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdaa.c (15.1).

use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use hda::afg::{Dir, Presence};
use hda::stream;
use sched::Sleepable;

use crate::codec::Group;

/// How often the pins are looked at.
const POLL_NS: u64 = 250_000_000;
/// The first look waits for the sound devices to attach.
const FIRST_NS: u64 = 100_000_000;

fn pause(s: &Sleepable, g: &Group, ns: u64) {
    let _ = bus::manager().wait_timeout(s, &g.wake, &mut || g.quit.load(Ordering::Acquire), ns);
}

pub(crate) fn run(s: &Sleepable, g: &Arc<Group>, unit: u32) {
    let pins = g.config.lock().jack_sense_candidates();
    let gpio = g.gpio.lock().any();
    if pins.is_empty() && !gpio {
        return;
    }
    pause(s, g, FIRST_NS);
    let cad = g.link.cad;
    while !g.quit.load(Ordering::Acquire) {
        // The general purpose pins `sysctl` shows are read here, where a codec command may wait.
        if gpio {
            *g.gpio.lock() = crate::tree::Gpio::read(s, &g.link, g.nid);
        }
        for jack in &pins {
            let Some(sense) = g.link.command(s, stream::get_pin_sense(cad, jack.nid)) else {
                continue;
            };
            let change = g
                .config
                .lock()
                .presence(jack.nid, sense & stream::SENSE_PRESENCE != 0);
            if let Some(p) = change {
                changed(s, g, unit, &p, sense);
            }
        }
        pause(s, g, POLL_NS);
    }
}

/// Carries out and reports one change.
fn changed(s: &Sleepable, g: &Group, unit: u32, p: &Presence, sense: u32) {
    g.flush(s);
    if let Some((index, mask)) = p.rec_source {
        let pcm = g
            .pcms
            .lock()
            .iter()
            .find(|e| e.0 == index)
            .and_then(|e| e.1.upgrade());
        if let Some(pcm) = pcm {
            pcm.set_recsrc_by_driver(mask);
        }
    }
    // FreeBSD says so only when booted verbose (`HDA_BOOTVERBOSE`).
    if bus::bootverbose() {
        bus::manager().log(format_args!(
            "hdaa{unit}: Pin sense: nid={} sense={sense:#010x} ({})",
            p.nid,
            if p.connected {
                "connected"
            } else {
                "disconnected"
            }
        ));
    }
    if !(p.connected || !p.first) {
        return;
    }
    notify(g, p);
}

/// `devd`'s news that the sound has a new place to go (`devctl_notify("SND", "CONN", ...)`),
/// sent only when this codec has the default sound device and no headphone redirection.
fn notify(g: &Group, p: &Presence) {
    let (target, dir) = {
        let c = g.config.lock();
        if c.assocs[p.assoc].hp_redir.is_some() {
            return;
        }
        let units = g.pcms.lock();
        let unit_of = |index: usize| {
            let pcm = units.iter().find(|e| e.0 == index)?.1.upgrade()?;
            Some(pcm.config().unit)
        };
        let mine: alloc::vec::Vec<u32> = (0..c.pcms.len()).filter_map(unit_of).collect();
        let Ok(default) = u32::try_from(sound::registry::default_unit()) else {
            return;
        };
        // Only while this codec is the one in use.
        if !mine.contains(&default) {
            return;
        }
        let Some((i, a)) = c.assocs.iter().enumerate().find(|&(i, a)| {
            a.enabled
                && ((p.connected && a.index == c.assocs[p.assoc].index)
                    || (!p.connected && a.dir == p.dir))
                && c.pcms.iter().any(|d| d.play == Some(i) || d.rec == Some(i))
        }) else {
            return;
        };
        let Some(pi) = c
            .pcms
            .iter()
            .position(|d| d.play == Some(i) || d.rec == Some(i))
        else {
            return;
        };
        let Some(unit) = unit_of(pi) else { return };
        (alloc::format!("cdev=dsp{unit}"), a.dir)
    };
    bus::manager().notify(
        "SND",
        "CONN",
        if dir == Dir::In { "IN" } else { "OUT" },
        Some(&target),
    );
}
