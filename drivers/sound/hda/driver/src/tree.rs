// SPDX-License-Identifier: BSD-2-Clause
//! `dev.hdaa.N`: what FreeBSD's `hdaa` shows of a function group under its sysctl node: the
//! capabilities of each node and each pin's configuration, the quirks, and the general purpose
//! pins. The text is made by `hda::afg` (and tested there against what FreeBSD printed on the
//! same machine); this adds the registers it reads and the registration, in FreeBSD's order (the
//! tree lists the newest first).
//!
//! Everything here is read-only. FreeBSD lets root write the pin configurations, the quirks, the
//! general purpose pin configurations and `reconfig`, to reprocess the function group; this
//! driver does not reprocess one that has sound devices attached, so a write fails with the
//! error a read-only value gives.
//!
//! Behavior reference: sys/dev/sound/pci/hda/hdaa.c (15.1).

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;

use hda::afg::{
    GpioPins, bits_text, gpio_config_text, gpio_state_text, pin_config_text, quirks_text,
};
use hda::verb;
use sched::Sleepable;

use crate::codec::Group;
use crate::controller::Link;

/// The general purpose pins' registers, as last read.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Gpio {
    inputs: u32,
    outputs: u32,
    both: u32,
    gpi: u32,
    gpo: u32,
    data: u32,
    enable: u32,
    direction: u32,
}

impl Gpio {
    /// Whether the function group has any general purpose pins to read.
    pub(crate) const fn any(&self) -> bool {
        self.inputs + self.outputs + self.both > 0
    }

    /// Reads the counts and, if there are pins, their registers.
    pub(crate) fn read(s: &Sleepable, link: &Link, nid: u8) -> Self {
        let cad = link.cad;
        let mut g = Self::default();
        let Some(count) = link.command(s, verb12_param(cad, nid)) else {
            return g;
        };
        (g.inputs, g.outputs, g.both) = verb::gpio_counts(count);
        let get = |v: u32| link.command(s, v).unwrap_or(0);
        if g.inputs > 0 {
            g.gpi = get(verb::get_gpi_data(cad, nid));
        }
        if g.outputs > 0 {
            g.gpo = get(verb::get_gpo_data(cad, nid));
        }
        if g.both > 0 {
            g.data = get(verb::get_gpio_data(cad, nid));
            g.enable = get(verb::get_gpio_enable_mask(cad, nid));
            g.direction = get(verb::get_gpio_direction(cad, nid));
        }
        g
    }

    /// Has the pins do what `config` says (`hdaa_gpio_commit`), if it says
    /// anything.
    pub(crate) fn commit(s: &Sleepable, link: &Link, nid: u8, config: u32) {
        let now = Self::read(s, link, nid);
        let pins = GpioPins {
            data: now.data,
            enable: now.enable,
            direction: now.direction,
        };
        let Some(pins) = pins.configured(config, now.both) else {
            return;
        };
        let cad = link.cad;
        // There are eight at the most.
        let low = |bits: u32| (bits & 0xff) as u8;
        for command in [
            verb::set_gpio_enable_mask(cad, nid, low(pins.enable)),
            verb::set_gpio_direction(cad, nid, low(pins.direction)),
            verb::set_gpio_data(cad, nid, low(pins.data)),
        ] {
            let _ = link.command(s, command);
        }
    }
}

impl Group {
    /// The general purpose pins as last read. A value is read where no codec command can wait,
    /// so this also has the jack thread read them again, for the next look.
    fn gpio_state(&self) -> Gpio {
        self.gpio_asked
            .store(true, core::sync::atomic::Ordering::Release);
        self.ear.wake.wake_all();
        *self.gpio.lock()
    }
}

const fn verb12_param(cad: u8, nid: u8) -> u32 {
    verb::get_parameter(cad, nid, verb::PARAM_GPIO_COUNT)
}

/// Adds the function group's values under `node`.
pub(crate) fn add(t: &mut sysctl::Tree, node: sysctl::NodeId, group: &Arc<Group>) {
    let text = |t: &mut sysctl::Tree,
                name: &str,
                help: &str,
                f: Box<dyn Fn(&mut String) + Send + Sync>| {
        let _ = t.add_value(
            node,
            sysctl::Number::Auto,
            name,
            help,
            sysctl::Value::Str(f),
        );
    };
    // One value per node, the pins with their two configurations; the numbers ascend as FreeBSD's
    // parse goes.
    let nids: alloc::vec::Vec<(u8, bool)> = group
        .config
        .lock()
        .widgets
        .iter()
        .map(|w| (w.nid, w.pin.is_some()))
        .collect();
    for (nid, pin) in nids {
        let g = Arc::clone(group);
        text(
            t,
            &format!("nid{nid}"),
            "Node capabilities",
            Box::new(move |out| {
                if let Some(s) = g.config.lock().widget_text(nid) {
                    out.push_str(&s);
                }
            }),
        );
        if pin {
            for (suffix, help, original) in [
                ("_config", "Current pin configuration", false),
                ("_original", "Original pin configuration", true),
            ] {
                let g = Arc::clone(group);
                text(
                    t,
                    &format!("nid{nid}{suffix}"),
                    help,
                    Box::new(move |out| {
                        let c = g.config.lock();
                        if let Some(p) = c.widget(nid).and_then(|w| w.pin) {
                            out.push_str(&pin_config_text(if original {
                                p.original
                            } else {
                                p.config
                            }));
                        }
                    }),
                );
            }
        }
    }
    let g = Arc::clone(group);
    text(
        t,
        "config",
        "Configuration options",
        Box::new(move |out| out.push_str(&quirks_text(g.config.lock().quirks))),
    );
    let g = Arc::clone(group);
    text(
        t,
        "gpi_state",
        "GPI state",
        Box::new(move |out| {
            let p = g.gpio_state();
            out.push_str(&bits_text(p.gpi, p.inputs));
        }),
    );
    let g = Arc::clone(group);
    text(
        t,
        "gpio_state",
        "GPIO state",
        Box::new(move |out| {
            let p = g.gpio_state();
            out.push_str(&gpio_state_text(p.data, p.enable, p.direction, p.both));
        }),
    );
    let g = Arc::clone(group);
    text(
        t,
        "gpio_config",
        "GPIO configuration",
        Box::new(move |out| {
            let config = g.config.lock().gpio;
            out.push_str(&gpio_config_text(config, g.gpio.lock().both));
        }),
    );
    let g = Arc::clone(group);
    text(
        t,
        "gpo_state",
        "GPO state",
        Box::new(move |out| {
            let p = g.gpio_state();
            out.push_str(&bits_text(p.gpo, p.outputs));
        }),
    );
    let g = Arc::clone(group);
    text(
        t,
        "gpo_config",
        "GPO configuration",
        Box::new(move |out| out.push_str(&gpio_config_text(0, g.gpio.lock().outputs))),
    );
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "reconfig",
        "Reprocess configuration",
        sysctl::Value::Int(Box::new(|| 0)),
    );
    let _ = t.add_value(
        node,
        sysctl::Number::Auto,
        "init_clear",
        "Clear initial pin widget configuration",
        sysctl::Value::Int(Box::new(|| 0)),
    );
}
