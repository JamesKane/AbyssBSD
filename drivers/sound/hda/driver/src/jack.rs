// SPDX-License-Identifier: BSD-2-Clause
//! Jack detection for an audio function group (`hdaa_sense_init`, `hdaa_presence_handler`,
//! `hdaa_jack_poll_callback`): each pin that can tell whether something is plugged into it is
//! looked at, and a change goes through the configuration, which moves the signal between
//! speakers and headphones or picks the recording source, and tells `devd`.
//!
//! A pin says so itself where it can, by an unsolicited response; the headphone redirection pin
//! is polled where it cannot. On a controller that is polled every pin is. The same thread reads
//! the general purpose pins' registers for `dev.hdaa.N.gpio_state` and the others: each look at
//! one of those has them read again for the next.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdaa.c (15.1).

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use hda::afg::{Dir, JackSense, Presence};
use hda::stream;
use sched::Sleepable;

use crate::codec::Group;

/// How often the pins that are polled are looked at.
const POLL_NS: u64 = 250_000_000;
/// The first look waits for the sound devices to attach.
const FIRST_NS: u64 = 100_000_000;

/// A pin that is watched, and the tag it reports changes with.
struct Watched {
    jack: JackSense,
    tag: Option<u8>,
}

impl Watched {
    /// Has the pin report its changes, if it can and the controller would hear of them.
    fn start(s: &Sleepable, g: &Group, jack: JackSense, heard: bool) -> Self {
        let tag = if heard && jack.unsolicited {
            g.link.take_tag(jack.nid)
        } else {
            None
        };
        if tag.is_some() {
            let _ = g
                .link
                .command(s, stream::set_unsolicited(g.link.cad, jack.nid, tag));
        }
        Self { jack, tag }
    }

    fn stop(&self, s: &Sleepable, g: &Group) {
        if let Some(tag) = self.tag {
            let _ = g
                .link
                .command(s, stream::set_unsolicited(g.link.cad, self.jack.nid, None));
            g.link.return_tag(tag);
        }
    }

    /// Its change matters, and only looking finds it.
    const fn silent(&self) -> bool {
        self.tag.is_none() && self.jack.redirects
    }
}

pub(crate) fn run(s: &Sleepable, g: &Arc<Group>, unit: u32) {
    let jacks = g.config.lock().jack_sense_candidates();
    let gpio = g.gpio.lock().any();
    let Some(ctlr) = g.link.controller() else {
        return;
    };
    if jacks.is_empty() && !gpio {
        return;
    }
    let ear = &g.ear;
    let quit = || g.quit.load(Ordering::Acquire);
    if bus::manager().wait_timeout(s, &ear.wake, &mut || quit(), FIRST_NS) {
        return;
    }
    ctlr.listen(ear);
    let heard = ctlr.interrupts();
    let pins: Vec<Watched> = jacks
        .into_iter()
        .map(|jack| Watched::start(s, g, jack, heard))
        .collect();
    // The first look is at every pin; later ones at those that spoke, and by the clock at those
    // that are polled.
    let (mut first, mut due) = (true, true);
    while !quit() {
        if ear.arrived.swap(false, Ordering::AcqRel) {
            ctlr.flush(s);
        }
        let news = ear.heard.swap(0, Ordering::AcqRel);
        let polling = ctlr.polling();
        // The general purpose pins `sysctl` shows are read here, where a codec command may wait.
        // Taken on a codec without any too: left set, it would end every wait below at once.
        let asked = g.gpio_asked.swap(false, Ordering::AcqRel);
        if gpio && (asked || due && polling) {
            *g.gpio.lock() = crate::tree::Gpio::read(s, &g.link, g.nid);
        }
        for pin in &pins {
            let spoke = pin.tag.is_some_and(|t| news & (1 << t) != 0);
            if first || spoke || due && (polling || pin.silent()) {
                look(s, g, unit, pin.jack.nid);
            }
        }
        first = false;
        let mut news = || quit() || ear.news() || g.gpio_asked.load(Ordering::Acquire);
        due = if polling || pins.iter().any(Watched::silent) {
            !bus::manager().wait_timeout(s, &ear.wake, &mut news, POLL_NS)
        } else {
            ear.wake.wait_until(s, news);
            false
        };
    }
    ctlr.unlisten(ear);
    for pin in &pins {
        pin.stop(s, g);
    }
}

/// Looks at pin `nid`, and carries out what has changed.
fn look(s: &Sleepable, g: &Group, unit: u32, nid: u8) {
    let Some(sense) = g.link.command(s, stream::get_pin_sense(g.link.cad, nid)) else {
        return;
    };
    let change = g
        .config
        .lock()
        .presence(nid, sense & stream::SENSE_PRESENCE != 0);
    if let Some(p) = change {
        changed(s, g, unit, &p, sense);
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
