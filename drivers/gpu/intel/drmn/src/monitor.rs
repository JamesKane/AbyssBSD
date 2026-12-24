// SPDX-License-Identifier: BSD-2-Clause
//! The monitors on the ports: what they say of themselves over their I2C
//! wires, and what a mode has to be sent to them as.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write;

use abi::drm::{
    DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC,
};
use i915::display::{self, Span};
use i915::gmbus;
use i915::modeset::{self, Setup, Transmitter};
use i915::packet::{Packet, Shape};
use i915::vbt::{Output, Port};
use kms_check::Mode;
use sched::Sleepable;
use sync::SpinLock;

use crate::machine::Io;

/// The fastest clock through a plain adaptor in a DisplayPort connector.
const ADAPTOR_KHZ: u32 = 165_000;

/// A monitor that has said what it is.
#[derive(Debug)]
pub(crate) struct Monitor {
    /// Its identification, as sent.
    pub(crate) id: Vec<u8>,
    pub(crate) size_mm: (u32, u32),
    name: Option<String>,
    /// All it lists, its preferred one first.
    modes: Vec<Mode>,
    hdmi: Option<edid::Hdmi>,
}

impl Monitor {
    fn new(id: Vec<u8>) -> Option<Self> {
        let e = edid::parse(&id).ok()?;
        let mut modes = e.modes.clone();
        modes.extend(e.modes.iter().filter_map(edid::other_rate));
        modes.extend(edid::listed(&id, &e));
        Some(Self {
            size_mm: e.size_mm,
            hdmi: edid::hdmi(&id),
            modes,
            name: e.name,
            id,
        })
    }
}

/// What is on each port. The hot-plug lines are asked anew each time, the
/// monitors only when a line has changed.
#[derive(Debug)]
pub(crate) struct Monitors(SpinLock<Vec<(Port, Arc<Monitor>)>>);

impl Default for Monitors {
    fn default() -> Self {
        Self(SpinLock::new(Vec::new()))
    }
}

impl Monitors {
    pub(crate) fn get(&self, port: Port) -> Option<Arc<Monitor>> {
        let all = self.0.lock();
        all.iter().find(|m| m.0 == port).map(|m| Arc::clone(&m.1))
    }

    fn set(&self, port: Port, monitor: Option<Monitor>) {
        // What goes, goes after the lock.
        let new = monitor.map(Arc::new);
        let mut room = Vec::with_capacity(8);
        let mut all = self.0.lock();
        room.extend(all.iter().filter(|m| m.0 != port).cloned());
        room.extend(new.map(|m| (port, m)));
        let old = core::mem::replace(&mut *all, room);
        drop(all);
        drop(old);
    }

    /// Asks the monitor on `output`'s port what it is; whether one said so.
    /// One on DisplayPort does not: it has no such wires.
    pub(crate) fn read(&self, io: &Io, s: &Sleepable, output: &Output) -> bool {
        let id = output.ddc_pin.and_then(|pins| {
            let bus = gmbus::Bus {
                registers: io,
                pins,
                pause_us: &|us| io.0.sleep_ms(s, us.div_ceil(1000)),
            };
            bus.identification().ok()
        });
        let monitor = id.and_then(Monitor::new);
        let there = monitor.is_some();
        self.set(output.port, monitor);
        there
    }

    pub(crate) fn forget(&self, port: Port) {
        self.set(port, None);
    }

    pub(crate) fn describe(&self) -> String {
        let all = self.0.lock().clone();
        let mut out = String::new();
        for (port, m) in all {
            let name = m.name.as_deref().unwrap_or("no name");
            let _ = writeln!(
                out,
                "port {}: {name}, {}x{} mm, {}",
                port.letter(),
                m.size_mm.0,
                m.size_mm.1,
                if m.hdmi.is_some() { "HDMI" } else { "DVI" }
            );
            for m in &m.modes {
                let _ = writeln!(
                    out,
                    "  {}x{} at {}.{:03} Hz, {} kHz",
                    m.hdisplay,
                    m.vdisplay,
                    m.refresh_mhz() / 1000,
                    m.refresh_mhz() % 1000,
                    m.clock_khz
                );
            }
            for line in m.id.chunks(32) {
                out.push_str("  ");
                for b in line {
                    let _ = write!(out, "{b:02x}");
                }
                out.push('\n');
            }
        }
        out
    }
}

/// A port that sends HDMI, and what is on it.
#[derive(Clone, Debug)]
pub(crate) struct HdmiPort {
    pub(crate) output: Output,
    pub(crate) monitors: Arc<Monitors>,
}

impl HdmiPort {
    pub(crate) fn port(&self) -> Port {
        self.output.port
    }

    pub(crate) fn monitor(&self) -> Option<Arc<Monitor>> {
        self.monitors.get(self.port())
    }

    /// Whether something is plugged in, by the hot-plug line.
    pub(crate) fn line(&self, io: &Io) -> bool {
        display::plugged(io, self.port()).unwrap_or(false)
    }

    /// How `mode` is sent, or `None` if this port or its monitor cannot take
    /// it (`intel_hdmi_mode_valid`, `intel_hdmi_compute_config`).
    pub(crate) fn setup(&self, mode: &Mode) -> Option<Setup> {
        let monitor = self.monitor();
        let hdmi = match &monitor {
            Some(m) => m.hdmi,
            // Nobody to ask: the least that every monitor understands.
            None => None,
        };
        let limit = hdmi
            .and_then(|h| h.max_khz)
            .unwrap_or(modeset::FASTEST_KHZ)
            .min(if self.output.display_port || hdmi.is_none() {
                ADAPTOR_KHZ
            } else {
                modeset::FASTEST_KHZ
            });
        if mode.clock_khz > limit {
            return None;
        }
        setup(self.transmitter(), mode, hdmi.is_some())
    }

    /// How `mode` is sent to a monitor that did not list it: whoever sets it
    /// knows better.
    pub(crate) fn setup_anyway(&self, mode: &Mode) -> Option<Setup> {
        let hdmi = self.monitor().is_some_and(|m| m.hdmi.is_some());
        setup(self.transmitter(), mode, hdmi)
    }

    fn transmitter(&self) -> Transmitter {
        Transmitter {
            port: self.output.port,
            level: self.output.hdmi_level,
            boost: self.output.hdmi_boost,
        }
    }

    /// The modes to offer, the preferred one first.
    pub(crate) fn modes(&self) -> Vec<Mode> {
        let monitor = self.monitor();
        let all = monitor.iter().flat_map(|m| &m.modes);
        all.filter(|m| self.setup(m).is_some()).copied().collect()
    }

    /// As firmware set the port up: with these timings, and no more known.
    pub(crate) fn firmwares(&self, mode: &Mode, hdmi: bool) -> Option<Setup> {
        let s = setup(self.transmitter(), mode, hdmi)?;
        let picture = s.picture.map(|_| Packet::picture(0, Shape::Unknown, false));
        Some(Setup {
            limited: false,
            picture,
            vendor: None,
            ..s
        })
    }
}

/// How `mode` is sent to a monitor that takes HDMI, or only DVI. `None` if
/// the hardware cannot make it.
pub(crate) fn setup(to: Transmitter, mode: &Mode, hdmi: bool) -> Option<Setup> {
    const KNOWN: u32 =
        DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_NHSYNC | DRM_MODE_FLAG_PVSYNC | DRM_MODE_FLAG_NVSYNC;
    mode.validate().ok()?;
    let n = u32::from;
    // `intel_cpu_transcoder_mode_valid`.
    let fits = mode.flags & !KNOWN == 0
        && (modeset::SLOWEST_KHZ..=modeset::FASTEST_KHZ).contains(&mode.clock_khz)
        && mode.hdisplay >= 64
        && mode.htotal - mode.hdisplay >= 32
        && mode.vtotal - mode.vdisplay >= 5
        && mode.hsync_start != mode.hdisplay
        && i915::pll::hdmi(mode.clock_khz).is_some();
    if !fits {
        return None;
    }
    let code = edid::vic_of(mode);
    // Those HDMI had its own codes for, before CTA-861 had any.
    let own_code = code.and_then(|(c, _)| match c {
        95 => Some(1),
        94 => Some(2),
        93 => Some(3),
        _ => None,
    });
    let shape = match code {
        None => Shape::Unknown,
        Some((_, true)) => Shape::Wide,
        Some((_, false)) => Shape::Classic,
    };
    let number = code
        .filter(|_| own_code.is_none())
        .map_or(0, |(code, _)| code);
    // A television's modes have a television's colours, all but 640x480.
    let limited = hdmi && code.is_some_and(|(c, _)| c > 1);
    Some(Setup {
        to,
        pixel_khz: mode.clock_khz,
        horizontal: Span {
            active: n(mode.hdisplay),
            total: n(mode.htotal),
            sync_start: n(mode.hsync_start),
            sync_end: n(mode.hsync_end),
        },
        vertical: Span {
            active: n(mode.vdisplay),
            total: n(mode.vtotal),
            sync_start: n(mode.vsync_start),
            sync_end: n(mode.vsync_end),
        },
        sync_high: (
            mode.flags & DRM_MODE_FLAG_PHSYNC != 0,
            mode.flags & DRM_MODE_FLAG_PVSYNC != 0,
        ),
        limited,
        picture: hdmi.then(|| Packet::picture(number, shape, limited)),
        vendor: own_code.filter(|_| hdmi).map(Packet::vendor),
    })
}
