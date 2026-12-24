// SPDX-License-Identifier: BSD-2-Clause
//! The monitors on the ports: what they say of themselves over their I2C
//! wires or DisplayPort's side channel, and what a mode has to be sent to them as.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write;

use abi::drm::{
    DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC,
};
use displayport::aux::Aux;
use displayport::dpcd::{self, Caps};
use displayport::link::pick_link;
use displayport::train;
use i915::display::{self, Span};
use i915::dp::{Side, Sink};
use i915::gmbus;
use i915::modeset::{self, Setup, Transmitter};
use i915::packet::{Packet, Shape};
use i915::sound::Sound;
use i915::vbt::{Output, Port};
use kms_check::Mode;
use sched::Sleepable;
use sync::SpinLock;

use crate::machine::Io;

/// The fastest clock through a plain adaptor in a DisplayPort connector.
const ADAPTOR_KHZ: u32 = 165_000;

/// The two ways a port sends a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wires {
    /// HDMI, or DVI.
    Hdmi,
    DisplayPort,
}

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
    /// The fastest clock through what is between, if something is.
    adaptor_khz: Option<u32>,
    /// The DisplayPort sink it is, or is behind.
    sink: Option<Sink>,
    /// What the codec is told of it, if it takes sound.
    sound: Option<Sound>,
}

impl Monitor {
    fn new(id: Vec<u8>, sink: Option<Sink>, adaptor_khz: Option<u32>) -> Option<Self> {
        let e = edid::parse(&id).ok()?;
        let mut modes = e.modes.clone();
        modes.extend(e.modes.iter().filter_map(edid::other_rate));
        modes.extend(edid::listed(&id, &e));
        Some(Self {
            size_mm: e.size_mm,
            hdmi: edid::hdmi(&id),
            sound: edid::eld(&id, sink.is_some()).and_then(|d| Sound::new(&d)),
            modes,
            name: e.name,
            id,
            adaptor_khz,
            sink,
        })
    }

    pub(crate) fn wires(&self) -> Wires {
        match self.sink {
            Some(_) => Wires::DisplayPort,
            None => Wires::Hdmi,
        }
    }
}

/// Asks the sink on `output`'s side channel for its monitor.
fn over_side_channel(io: &Io, output: &Output, pause_us: &dyn Fn(u32)) -> Option<Monitor> {
    /// Its first sixteen bytes say what it is. In the sixth, that there are
    /// other connectors behind it; those are described from here on.
    const BEHIND: usize = 5;
    const BEHIND_AT: u32 = 0x80;
    let side = Side {
        registers: io,
        channel: output.aux?,
        pause_us,
    };
    let aux = Aux(&side);
    let mut b = [0; 16];
    aux.read(dpcd::REV, &mut b).ok()?;
    let sink = Sink {
        channel: output.aux?,
        caps: Caps::parse(&b).ok()?,
        fastest: output.dp_rate,
    };
    // It may sleep, and its monitor with it.
    let _ = train::wake(&aux, true);
    let mut adaptor_khz = None;
    if b[BEHIND] & 1 != 0 {
        let mut port = [0; 4];
        if b[BEHIND] & 1 << 4 != 0 && aux.read(BEHIND_AT, &mut port).is_ok() {
            // Of VGA by 8 MHz, of DVI and HDMI by 2.5 (`drm_dp_downstream_max_dotclock`,
            // `drm_dp_downstream_max_tmds_clock`).
            adaptor_khz = match port[0] & 7 {
                1 => Some(u32::from(port[1]) * 8000),
                2 | 3 => Some(u32::from(port[1]) * 2500),
                _ => None,
            }
            .filter(|khz| *khz != 0);
        }
    }
    let id = gmbus::identification(displayport::aux::Error::NoAnswer, |d, segment, at, into| {
        aux.i2c_read(d, segment, at, into)
    });
    Monitor::new(id.ok()?, Some(sink), adaptor_khz)
}

/// Asks the monitor on `output`'s I2C wires.
fn over_i2c(io: &Io, output: &Output, pause_us: &dyn Fn(u32)) -> Option<Monitor> {
    let bus = gmbus::Bus {
        registers: io,
        pins: output.ddc_pin?,
        pause_us,
    };
    let id = bus.identification().ok()?;
    // On a connector that is DisplayPort's too something is between, whether
    // it says so or not.
    let adaptor = output
        .display_port
        .then(|| bus.adaptor().unwrap_or(ADAPTOR_KHZ));
    Monitor::new(id, None, adaptor)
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
    pub(crate) fn read(&self, io: &Io, s: &Sleepable, output: &Output) -> bool {
        let pause = |us: u32| {
            if us >= 1000 {
                io.0.sleep_ms(s, us.div_ceil(1000));
            } else {
                io.0.delay_us(us);
            }
        };
        let monitor = over_side_channel(io, output, &pause)
            .or_else(|| over_i2c(io, output, &pause).filter(|_| output.hdmi));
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
                match (&m.sink, &m.hdmi) {
                    (Some(_), _) => "DisplayPort",
                    (None, Some(_)) => "HDMI",
                    (None, None) => "DVI",
                }
            );
            if let Some(k) = &m.sink {
                let _ = writeln!(
                    out,
                    "  sink {}.{}: {} lanes at {} kHz",
                    k.caps.revision >> 4,
                    k.caps.revision & 0xf,
                    k.caps.max_lanes,
                    k.caps.max_rate.khz()
                );
            }
            if let Some(khz) = m.adaptor_khz {
                let _ = writeln!(out, "  through an adaptor for {khz} kHz");
            }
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

/// A port, one of its ways to send, and what is on it.
#[derive(Clone, Debug)]
pub(crate) struct Way {
    pub(crate) output: Output,
    pub(crate) wires: Wires,
    pub(crate) monitors: Arc<Monitors>,
}

impl Way {
    pub(crate) fn port(&self) -> Port {
        self.output.port
    }

    /// The monitor that is reached this way.
    pub(crate) fn monitor(&self) -> Option<Arc<Monitor>> {
        self.monitors
            .get(self.port())
            .filter(|m| m.wires() == self.wires)
    }

    /// Whether something is plugged in, by the hot-plug line.
    pub(crate) fn line(&self, io: &Io) -> bool {
        display::plugged(io, self.port()).unwrap_or(false)
    }

    /// How `mode` is sent, or `None` if this port or its monitor cannot take
    /// it (`intel_hdmi_mode_valid`, `intel_hdmi_compute_config`,
    /// `intel_dp_mode_valid`).
    pub(crate) fn setup(&self, mode: &Mode) -> Option<Setup> {
        let monitor = self.monitor();
        let hdmi = monitor.as_ref().and_then(|m| m.hdmi);
        // Nobody to ask: the least that every monitor understands.
        let own = match (self.wires, hdmi) {
            (Wires::DisplayPort, _) => modeset::DP_FASTEST_KHZ,
            (Wires::Hdmi, Some(h)) => h.max_khz.unwrap_or(modeset::FASTEST_KHZ),
            (Wires::Hdmi, None) => ADAPTOR_KHZ,
        };
        let between = monitor.and_then(|m| m.adaptor_khz).unwrap_or(u32::MAX);
        let setup = self.setup_anyway(mode)?;
        (mode.clock_khz <= own.min(between)).then_some(setup)
    }

    /// How `mode` is sent to a monitor that did not list it: whoever sets it
    /// knows better.
    pub(crate) fn setup_anyway(&self, mode: &Mode) -> Option<Setup> {
        let monitor = self.monitor();
        match self.wires {
            Wires::Hdmi => {
                let hdmi = monitor.as_ref().is_some_and(|m| m.hdmi.is_some());
                self.with_sound(setup(self.transmitter(), mode, hdmi)?)
            }
            Wires::DisplayPort => {
                let sink = monitor.as_ref()?.sink?;
                pick_link(mode.clock_khz, 48, sink.limits(self.port()))?;
                self.with_sound(setup_dp(self.transmitter(), mode, sink)?)
            }
        }
    }

    /// `setup` with sound, if it is not DVI and the monitor takes some.
    #[expect(clippy::unnecessary_wraps, reason = "the end of what may fail")]
    fn with_sound(&self, setup: Setup) -> Option<Setup> {
        let can = setup.sink.is_some() || setup.picture.is_some();
        let sound = self.monitor().and_then(|m| m.sound);
        Some(Setup {
            sound: sound.filter(|_| can),
            ..setup
        })
    }

    fn transmitter(&self) -> Transmitter {
        Transmitter {
            port: self.output.port,
            level: self.output.hdmi_level,
            boost: match self.wires {
                Wires::Hdmi => self.output.hdmi_boost,
                Wires::DisplayPort => self.output.dp_boost,
            },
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
        let s = match self.wires {
            Wires::Hdmi => self.with_sound(setup(self.transmitter(), mode, hdmi)?)?,
            Wires::DisplayPort => self.setup_anyway(mode)?,
        };
        let picture = s.picture.map(|_| Packet::picture(0, Shape::Unknown, false));
        Some(Setup {
            limited: false,
            picture,
            vendor: None,
            ..s
        })
    }
}

/// How `mode` is sent to the DisplayPort `sink`.
fn setup_dp(to: Transmitter, mode: &Mode, sink: Sink) -> Option<Setup> {
    if !(modeset::DP_SLOWEST_KHZ..=modeset::DP_FASTEST_KHZ).contains(&mode.clock_khz) {
        return None;
    }
    // A television's modes have a television's colours here too.
    let s = timings(to, mode)?;
    Some(Setup {
        limited: edid::vic_of(mode).is_some_and(|(c, _)| c > 1),
        sink: Some(sink),
        ..s
    })
}

/// How `mode` is sent to a monitor that takes HDMI, or only DVI. `None` if
/// the hardware cannot make it.
pub(crate) fn setup(to: Transmitter, mode: &Mode, hdmi: bool) -> Option<Setup> {
    if !(modeset::SLOWEST_KHZ..=modeset::FASTEST_KHZ).contains(&mode.clock_khz)
        || i915::pll::hdmi(mode.clock_khz).is_none()
    {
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
    let s = timings(to, mode)?;
    Some(Setup {
        limited,
        picture: hdmi.then(|| Packet::picture(number, shape, limited)),
        vendor: own_code.filter(|_| hdmi).map(Packet::vendor),
        ..s
    })
}

/// `mode`'s timings with nothing said of the colours, if a pipe can make them
/// (`intel_cpu_transcoder_mode_valid`).
fn timings(to: Transmitter, mode: &Mode) -> Option<Setup> {
    const KNOWN: u32 =
        DRM_MODE_FLAG_PHSYNC | DRM_MODE_FLAG_NHSYNC | DRM_MODE_FLAG_PVSYNC | DRM_MODE_FLAG_NVSYNC;
    mode.validate().ok()?;
    let n = u32::from;
    let fits = mode.flags & !KNOWN == 0
        && mode.hdisplay >= 64
        && mode.htotal - mode.hdisplay >= 32
        && mode.vtotal - mode.vdisplay >= 5
        && mode.hsync_start != mode.hdisplay;
    fits.then(|| Setup {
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
        limited: false,
        picture: None,
        vendor: None,
        sink: None,
        sound: None,
    })
}
