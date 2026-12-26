// SPDX-License-Identifier: BSD-2-Clause
//! Sending a function group's configuration to its codec (`hdaa_audio_commit` and, later,
//! `hdaa_audio_ctl_amp_set`): power, selectors, amplifiers, pin controls, external amplifiers,
//! general purpose pins. The configuration is [`hda::afg::Config`]; the first flush writes all of
//! it and each later one only what the mixer changed since.

use alloc::vec::Vec;

use hda::afg::AmpSetting;
use hda::stream;
use hda::verb;
use sched::Sleepable;

use crate::codec::Group;

/// What has been written to the codec so far.
#[derive(Debug, Default)]
pub(crate) struct Sent {
    powered: bool,
    gpio: bool,
    amps: Vec<AmpSetting>,
    selections: Vec<(u8, usize)>,
    eapd: Vec<(u8, u8)>,
    pins: Vec<(u8, u32)>,
}

/// `new[i]` where it differs from what was sent, or all of `new` if the lists differ in length.
fn changed<'a, T: PartialEq>(old: &[T], new: &'a [T]) -> impl Iterator<Item = &'a T> {
    let same_shape = old.len() == new.len();
    new.iter()
        .enumerate()
        .filter(move |&(i, v)| !same_shape || old[i] != *v)
        .map(|(_, v)| v)
}

impl Group {
    /// Writes what the configuration now says that the codec does not yet have.
    pub(crate) fn flush(&self, s: &Sleepable) {
        let mut sent = self.sent.lock(s);
        let link = &self.link;
        let cad = link.cad;
        let (powered_nids, amps, selections, eapd, pins) = {
            let c = self.config.lock();
            let nids: Vec<u8> = if sent.powered {
                Vec::new()
            } else {
                c.widgets
                    .iter()
                    .filter(|w| w.enabled)
                    .map(|w| w.nid)
                    .collect()
            };
            (
                nids,
                c.amp_settings(),
                c.selections(),
                c.eapd_settings(),
                c.pin_controls(),
            )
        };
        if !sent.powered {
            // `hdaa_powerup`: the function group and every widget to D0.
            let _ = link.command(s, verb::set_power_state(cad, self.nid, verb::POWER_D0));
            for nid in powered_nids {
                let _ = link.command(s, verb::set_power_state(cad, nid, verb::POWER_D0));
            }
            sent.powered = true;
        }
        for &(nid, index) in changed(&sent.selections, &selections) {
            let _ = link.command(
                s,
                stream::set_connection_select(cad, nid, u8::try_from(index).unwrap_or(0)),
            );
        }
        for a in changed(&sent.amps, &amps) {
            let side = |left: bool, step: u8, mute: bool| {
                let _ = link.command(
                    s,
                    stream::set_amp(
                        cad,
                        a.nid,
                        !a.register.input,
                        u8::try_from(a.register.index).unwrap_or(0),
                        (left, !left),
                        step,
                        mute,
                    ),
                );
            };
            side(true, a.left, a.mute_left);
            side(false, a.right, a.mute_right);
        }
        for &(nid, control) in changed(&sent.pins, &pins) {
            let _ = link.command(s, stream::set_pin_control(cad, nid, (control & 0xff) as u8));
        }
        for &(nid, bits) in changed(&sent.eapd, &eapd) {
            let _ = link.command(s, stream::set_eapd(cad, nid, bits));
        }
        if !sent.gpio {
            // Last: an amplifier that a pin switches on would have the rest
            // heard.
            let config = self.config.lock().gpio;
            crate::tree::Gpio::commit(s, link, self.nid, config);
            sent.gpio = true;
        }
        sent.amps = amps;
        sent.selections = selections;
        sent.eapd = eapd;
        sent.pins = pins;
    }
}
