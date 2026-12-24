// SPDX-License-Identifier: BSD-2-Clause
//! The display as a graphics card: the pipes, each with its first plane and its
//! cursor, and the ports. Buffers are shown where they are, through the global
//! address space.
//!
//! The display takes what is programmed at the next vertical blanking, and
//! reads a replaced buffer until then. Each pipe counts its frames, so a
//! buffer goes when that count says it is no longer read, and a commit is
//! complete when a frame has begun since it.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use abi::drm::{
    DRM_MODE_CONNECTOR_DISPLAYPORT, DRM_MODE_CONNECTOR_HDMIA, DRM_MODE_ENCODER_TMDS,
    DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC,
    DRM_MODE_TYPE_DRIVER, DRM_MODE_TYPE_PREFERRED,
};
use abi::errno::Errno;
use drm::gem::{Gem, Placement};
use drm::kms::{
    Connection, ConnectorHw, CrtcHw, CrtcUpdate, EncoderHw, Fb, Kms, KmsLimits, PlaneHw, PlaneKind,
    PlaneUpdate,
};
use drm::{DriverInfo, DrmDriver, DumbLimits, IoctlCx, KmsBuilder};
use drm_fourcc::{
    Fourcc, MOD_INTEL_X, MOD_INTEL_Y, MOD_INTEL_Y_COMPRESSED, MOD_LINEAR, Modifier, format,
};
use i915::display::{self, Pipe};
use i915::modeset::{self, Setup};
use i915::plane::{self, Colour, Cursor, CursorSize, Format, Picture};
use i915::vbt::{Output, Port};
use i915::watermark::{Latency, Tiling};
use kms_check::Mode;
use sched::Sleepable;
use sync::Once;

use crate::global::{Global, Mapping};
use crate::head::{Console, Display, Head, Part, Running, Shown, cursor_load};
use crate::irq::Irq;
use crate::machine::Io;
use crate::monitor::{Monitors, Way, Wires};
use crate::render::{Buffer, Render};
use crate::worker::Bell;

/// The largest picture a plane shows.
const MAX_WIDTH: u32 = 5120;
/// And of Y tiles.
const MAX_WIDTH_Y: u32 = 4096;
const MAX_HEIGHT: u32 = 4096;

const FORMATS: [Fourcc; 7] = [
    format::XRGB8888,
    format::ARGB8888,
    format::XBGR8888,
    format::ABGR8888,
    format::XRGB2101010,
    format::XBGR2101010,
    format::RGB565,
];

/// The best first; programs may take the first one they know.
const MODIFIERS: [Modifier; 4] = [MOD_INTEL_Y_COMPRESSED, MOD_INTEL_Y, MOD_INTEL_X, MOD_LINEAR];

fn tiling(m: Modifier) -> Option<Tiling> {
    Some(match m {
        MOD_LINEAR => Tiling::Linear,
        MOD_INTEL_X => Tiling::X,
        MOD_INTEL_Y => Tiling::Y { compressed: false },
        MOD_INTEL_Y_COMPRESSED => Tiling::Y { compressed: true },
        _ => return None,
    })
}

fn pixel(f: Fourcc) -> Option<Format> {
    let (colour, red_first, alpha) = match f {
        format::XRGB8888 => (Colour::Rgb888, false, false),
        format::ARGB8888 => (Colour::Rgb888, false, true),
        format::XBGR8888 => (Colour::Rgb888, true, false),
        format::ABGR8888 => (Colour::Rgb888, true, true),
        format::XRGB2101010 => (Colour::Rgb101010, false, false),
        format::XBGR2101010 => (Colour::Rgb101010, true, false),
        format::RGB565 => (Colour::Rgb565, false, false),
        _ => return None,
    };
    Some(Format {
        colour,
        red_first,
        alpha,
    })
}

/// The mode a pipe runs, as the interface has it.
fn mode_of(a: &display::Active) -> Option<Mode> {
    let n = |v: u32| u16::try_from(v).ok();
    let (h, v) = (a.horizontal, a.vertical);
    let flags = if a.sync_high.0 {
        DRM_MODE_FLAG_PHSYNC
    } else {
        DRM_MODE_FLAG_NHSYNC
    } | if a.sync_high.1 {
        DRM_MODE_FLAG_PVSYNC
    } else {
        DRM_MODE_FLAG_NVSYNC
    };
    let m = Mode {
        clock_khz: a.clock_khz?,
        hdisplay: n(h.active)?,
        hsync_start: n(h.sync_start)?,
        hsync_end: n(h.sync_end)?,
        htotal: n(h.total)?,
        vdisplay: n(v.active)?,
        vsync_start: n(v.sync_start)?,
        vsync_end: n(v.sync_end)?,
        vtotal: n(v.total)?,
        flags,
        kind: DRM_MODE_TYPE_PREFERRED | DRM_MODE_TYPE_DRIVER,
        ..Mode::default()
    };
    m.validate().is_ok().then_some(m)
}

/// Whether two modes are the same picture at the same rate.
fn same_mode(a: &Mode, b: &Mode) -> bool {
    let plain = |m: &Mode| Mode {
        clock_khz: 0,
        kind: 0,
        ..*m
    };
    plain(a) == plain(b) && a.clock_khz.abs_diff(b.clock_khz) <= b.clock_khz / 200
}

#[derive(Debug)]
struct Crtc {
    display: Arc<Display>,
    head: Arc<Head>,
}

impl CrtcHw for Crtc {
    fn vblank_enable(&self, on: bool) {
        self.head.wait_for_frames(on);
    }

    fn vblank_interrupt(&self) -> bool {
        self.head.irq.active()
    }

    fn taken(&self) -> bool {
        self.head.taken()
    }

    fn check(&self, u: &CrtcUpdate<'_>) -> Result<(), Errno> {
        let (true, Some(m)) = (u.new.active, u.new.mode.as_ref()) else {
            return Ok(());
        };
        let console = &self.display.console.running;
        let can = match &console.setup {
            // What the link must carry is the connector's to say; it lists.
            Some(_) => self.display.takes(m),
            None => same_mode(m, &console.mode),
        };
        can.then_some(()).ok_or(Errno::EINVAL)
    }

    fn commit(&self, u: &CrtcUpdate<'_>) {
        // The planes took effect by themselves; this is the last of a commit,
        // but for a mode set, which the encoder does. The core knows nothing
        // of the console's turns: after one, the client's mode is set anew.
        if let (true, false, Some(s)) = (u.new.active, u.modeset, u.s)
            && !self.head.is_clients()
            && let Err(e) = self.display.run_client(s, &self.head, None)
        {
            self.head
                .io
                .0
                .log(format_args!("the mode does not run: {e:?}"));
        }
        self.head.irq.errors(self.head.pipe, true);
        self.head.touched();
    }
}

#[derive(Debug)]
struct Primary(Arc<Head>);

impl PlaneHw for Primary {
    fn release(&self) {
        self.0.shown[0].clear();
    }

    fn formats(&self) -> &[Fourcc] {
        &FORMATS
    }

    fn modifiers(&self) -> &[Modifier] {
        // Pipe C cannot decompress.
        &MODIFIERS[usize::from(self.0.pipe == Pipe::C)..]
    }

    fn shows(&self, format: Fourcc, modifier: Modifier) -> bool {
        let compressed = modifier == MOD_INTEL_Y_COMPRESSED;
        !compressed || pixel(format).is_some_and(|f| f.colour == Colour::Rgb888)
    }

    fn check(&self, u: &PlaneUpdate<'_>) -> Result<(), Errno> {
        let (Some(fb), true) = (u.fb, u.visible.shown) else {
            return Ok(());
        };
        let format = pixel(fb.format).ok_or(Errno::EINVAL)?;
        let (pitch, bytes) = (fb.pitches[0], format.bytes_per_pixel());
        let v = u.visible;
        let tiling = tiling(fb.modifier).ok_or(Errno::EINVAL)?;
        let max_width = match tiling {
            Tiling::Y { .. } => MAX_WIDTH_Y,
            _ => MAX_WIDTH,
        };
        // Tiles go from where the surface starts. Decompressing past 3840
        // pixels, the hardware wants four at a time.
        let laid_out = match tiling {
            Tiling::Linear => true,
            Tiling::Y { compressed: true } if fb.width > 3840 => {
                fb.offsets[0] == 0 && pitch.is_multiple_of(512)
            }
            _ => fb.offsets[0] == 0,
        } && (tiling == Tiling::Linear || self.0.takes(tiling))
            // Both planes are of one buffer.
            && fb.gems[1].as_ref().is_none_or(|second| {
                let first = fb.gems[0].as_ref();
                first.is_some_and(|first| Arc::ptr_eq(first, second))
            });
        let fits = pitch.is_multiple_of(plane::PITCH_ALIGN)
            && pitch <= plane::MAX_PITCH.min(plane::MAX_PITCH_PIXELS * bytes)
            && fb.offsets[0].is_multiple_of(bytes)
            && laid_out
            // Whole pixels, and no scaling.
            && (v.src.x | v.src.y | v.src.w | v.src.h) & 0xffff == 0
            && (v.src.w >> 16, v.src.h >> 16) == (v.dst.w, v.dst.h)
            && v.dst.w <= max_width
            && v.dst.h <= MAX_HEIGHT;
        fits.then_some(()).ok_or(Errno::EINVAL)
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let wanted =
            u.fb.filter(|_| u.visible.shown && u.crtc.is_some())
                .and_then(|fb| self.picture(fb, u));
        let (picture, held) = wanted.unzip();
        self.0.set_picture(picture);
        self.0.shown[0].replace(held, self.0.frames());
    }
}

impl Primary {
    /// The picture and what holds it, or `None` if it cannot be mapped.
    fn picture(&self, fb: &Arc<Fb>, u: &PlaneUpdate<'_>) -> Option<(Picture, Hold)> {
        let format = pixel(fb.format)?;
        let map = map(&self.0.shown[0], &self.0.global, fb)?;
        let (src, dst) = (u.visible.src, u.visible.dst);
        // A linear surface may start anywhere in its buffer.
        let offset = (fb.offsets[0] / fb.pitches[0], fb.offsets[0] % fb.pitches[0]);
        let picture = Picture {
            format,
            tiling: tiling(fb.modifier)?,
            address: map.address,
            pitch: fb.pitches[0],
            from: (
                (src.x >> 16) + offset.1 / format.bytes_per_pixel(),
                (src.y >> 16).checked_add(offset.0)?,
            ),
            aux: (fb.offsets[1], fb.pitches[1]),
            width: dst.w,
            height: dst.h,
            x: u32::try_from(dst.x).ok()?,
            y: u32::try_from(dst.y).ok()?,
            limited: false,
        };
        Some((picture, (Arc::clone(fb), map)))
    }
}

/// A framebuffer that is shown, and where.
type Hold = (Arc<Fb>, Arc<Mapping>);

/// `fb`'s mapping: the one it has, or a new one.
fn map(shown: &Shown, global: &Arc<Global>, fb: &Arc<Fb>) -> Option<Arc<Mapping>> {
    if let Some(m) = shown.find(fb) {
        return Some(m);
    }
    global.map(fb.gems[0].as_ref()?).ok().map(Arc::new)
}

#[derive(Debug)]
struct CursorPlane(Arc<Head>);

impl PlaneHw for CursorPlane {
    fn release(&self) {
        self.0.shown[1].clear();
    }

    fn formats(&self) -> &[Fourcc] {
        &[format::ARGB8888]
    }

    /// Its registers wait for the frame by themselves, and [`Shown`] keeps
    /// what the display may still read.
    fn immediate(&self) -> bool {
        true
    }

    fn check(&self, u: &PlaneUpdate<'_>) -> Result<(), Errno> {
        let Some(fb) = u.fb else {
            return Ok(());
        };
        // The whole of a buffer that is as wide as the cursor.
        let (src, dst) = (u.new.src, u.new.dst);
        let size = CursorSize::from_width(dst.w).ok_or(Errno::EINVAL)?;
        let fits = fb.pitches[0] == size.width() * 4
            && fb.offsets[0] == 0
            && (src.x, src.y) == (0, 0)
            && (src.w, src.h) == (dst.w << 16, dst.h << 16)
            && (8..=dst.w).contains(&dst.h);
        if !fits || !self.0.takes_cursor(cursor_load(size, dst.h)) {
            return Err(Errno::EINVAL);
        }
        Ok(())
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let wanted =
            u.fb.filter(|_| u.visible.shown && u.crtc.is_some())
                .and_then(|fb| self.cursor(fb, u));
        let (cursor, held) = wanted.unzip();
        self.0.set_cursor(cursor);
        self.0.shown[1].replace(held, self.0.frames());
    }
}

impl CursorPlane {
    fn cursor(&self, fb: &Arc<Fb>, u: &PlaneUpdate<'_>) -> Option<(Cursor, Hold)> {
        let dst = u.new.dst;
        let map = map(&self.0.shown[1], &self.0.global, fb)?;
        let cursor = Cursor {
            address: map.address,
            size: CursorSize::from_width(dst.w)?,
            height: dst.h,
            // Not clipped: the hardware does that.
            x: dst.x,
            y: dst.y,
            limited: false,
        };
        Some((cursor, (Arc::clone(fb), map)))
    }
}

/// A connector and the port behind it.
#[derive(Debug)]
struct Link {
    display: Arc<Display>,
    /// The pipe it was last given, by number.
    head: AtomicUsize,
    connector: u32,
    /// `None` for firmware's link when only firmware can set it up.
    port: Option<Way>,
}

impl Link {
    /// Whether firmware showed its picture here.
    fn is_firmwares(&self) -> bool {
        let setup = &self.display.console.running.setup;
        let wires = |s: Setup| match s.sink {
            Some(_) => Wires::DisplayPort,
            None => Wires::Hdmi,
        };
        self.port.as_ref().map(|p| (p.port(), p.wires)) == setup.map(|s| (s.to.port, wires(s)))
    }
}

impl EncoderHw for Link {
    fn kind(&self) -> u32 {
        DRM_MODE_ENCODER_TMDS
    }

    fn check(&self, mode: &Mode) -> Result<(), Errno> {
        let can = self
            .port
            .as_ref()
            .is_none_or(|p| p.setup_anyway(mode).is_some());
        can.then_some(()).ok_or(Errno::EINVAL)
    }

    fn enable(&self, s: &Sleepable, crtc: usize, mode: &Mode) {
        let wanted = match &self.port {
            Some(p) => Running {
                mode: *mode,
                setup: p.setup_anyway(mode),
            },
            None => self.display.console.running,
        };
        let Some(head) = self.display.heads.get(crtc) else {
            return;
        };
        // Relaxed: the core has one commit at a time.
        self.head.store(crtc, Ordering::Relaxed);
        if let Err(e) = self.display.run_client(s, head, Some(wanted)) {
            self.display.io.0.log(format_args!(
                "{}x{} at {} kHz does not run: {e:?}",
                mode.hdisplay, mode.vdisplay, mode.clock_khz
            ));
        }
    }

    fn disable(&self, s: &Sleepable) {
        let head = self.head.load(Ordering::Relaxed);
        if let Some(head) = self.display.heads.get(head) {
            self.display.stop_client(s, head);
        }
    }
}

impl ConnectorHw for Link {
    fn kind(&self) -> u32 {
        self.connector
    }

    fn detect(&self) -> Connection {
        // A line that is up is not yet a monitor: some machines have one up
        // with nothing there. Firmware saw one on its own.
        let there = self.port.as_ref().is_none_or(|p| {
            p.line(&self.display.io) && (p.monitor().is_some() || self.is_firmwares())
        });
        if there {
            Connection::Connected
        } else {
            Connection::Disconnected
        }
    }

    fn modes(&self) -> Vec<Mode> {
        let mut modes = self.port.as_ref().map_or_else(Vec::new, Way::modes);
        modes.retain(|m| self.display.takes(m));
        if modes.is_empty() && self.is_firmwares() {
            modes.push(self.display.console.running.mode);
        }
        modes
    }

    fn edid(&self) -> Option<Vec<u8>> {
        Some(self.port.as_ref()?.monitor()?.id.clone())
    }

    fn size_mm(&self) -> (u32, u32) {
        let monitor = self.port.as_ref().and_then(Way::monitor);
        monitor.map_or((0, 0), |m| m.size_mm)
    }
}

/// Why there is no card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// Firmware shows a picture on no pipe, or on several.
    NotOnePicture,
    /// The picture is not a plain one that fills the pipe.
    NotPlain,
    /// The timings make no sense.
    Mode,
    /// Memory is too slow for the mode, by the numbers it gives.
    Watermarks,
    Core(Errno),
}

/// What the picture on a running pipe is, for the console to go back to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Firmware {
    pipe: Pipe,
    mode: Mode,
    console: Picture,
    connector: u32,
    /// The port, how it sends, and whether HDMI's packets are sent too.
    port: Option<(Port, Wires, bool)>,
}

impl Firmware {
    /// Its address in the global address space.
    pub(crate) fn surface(&self) -> u64 {
        u64::from(self.console.address)
    }
}

/// Looks at what firmware left running, without changing it.
pub(crate) fn firmware(state: &display::State) -> Result<Firmware, Refused> {
    const LINEAR_XRGB8888: u32 = 4 << 24;
    let [a] = &state.active[..] else {
        return Err(Refused::NotOnePicture);
    };
    let [p] = &a.planes[..] else {
        return Err(Refused::NotOnePicture);
    };
    let whole = (p.width, p.height) == (a.horizontal.active, a.vertical.active);
    // The format, the order of its colours, the tiling and the rotation.
    if p.index != 0 || !whole || p.control & 0x0f1f_1c03 != LINEAR_XRGB8888 {
        return Err(Refused::NotPlain);
    }
    let mode = mode_of(a).ok_or(Refused::Mode)?;
    Ok(Firmware {
        pipe: a.pipe,
        mode,
        console: Picture {
            format: Format {
                colour: Colour::Rgb888,
                red_first: false,
                alpha: false,
            },
            address: p.surface,
            tiling: Tiling::Linear,
            pitch: p.pitch,
            from: (0, 0),
            aux: (0, 0),
            width: p.width,
            height: p.height,
            x: 0,
            y: 0,
            limited: false,
        },
        connector: match a.mode {
            display::Mode::DisplayPort | display::Mode::DisplayPortMultiStream => {
                DRM_MODE_CONNECTOR_DISPLAYPORT
            }
            _ => DRM_MODE_CONNECTOR_HDMIA,
        },
        port: match a.mode {
            display::Mode::Hdmi => a.port.map(|p| (p, Wires::Hdmi, true)),
            display::Mode::Dvi => a.port.map(|p| (p, Wires::Hdmi, false)),
            display::Mode::DisplayPort => a.port.map(|p| (p, Wires::DisplayPort, false)),
            _ => None,
        },
    })
}

/// The card.
pub(crate) struct Card {
    kms: Kms,
    display: Arc<Display>,
    /// The connectors, in the core's order, but for a link that is firmware's.
    ways: Vec<Way>,
    /// Its number, once it has one.
    unit: AtomicU32,
    /// What draws, set before the card is registered.
    pub(crate) render: Once<Render>,
}

/// What the worker knows of a port.
#[derive(Debug)]
pub(crate) struct Watched {
    line: bool,
    /// How often a monitor that does not answer is still asked.
    tries: u8,
}

impl core::fmt::Debug for Card {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Card")
            .field("display", &self.display)
            .finish_non_exhaustive()
    }
}

/// Makes the card over what firmware left, and gives its picture the whole
/// display buffer. `outputs` are the ports the board has, with what is known
/// of their monitors.
pub(crate) fn create(
    io: Io,
    global: Arc<Global>,
    irq: Arc<Irq>,
    fw: &Firmware,
    latency: Latency,
    outputs: &[Output],
    monitors: &Arc<Monitors>,
) -> Result<Arc<Card>, Refused> {
    let shares = Part::WHOLE
        .shares(&fw.mode, &latency, None)
        .ok_or(Refused::Watermarks)?;
    let mut ways: Vec<_> = outputs
        .iter()
        .filter(|o| !o.internal)
        .flat_map(|o| {
            // In the order `drm-kmod` has them.
            [
                (o.display_port && o.aux.is_some(), Wires::DisplayPort),
                (o.hdmi, Wires::Hdmi),
            ]
            .into_iter()
            .filter(|&(has, _wires)| has)
            .map(|(_has, wires)| Way {
                output: *o,
                wires,
                monitors: Arc::clone(monitors),
            })
        })
        .collect();
    // Its mode can be set again only if this driver would set it the same.
    let setup = fw.port.and_then(|(port, wires, hdmi)| {
        let w = ways.iter().find(|w| (w.port(), w.wires) == (port, wires))?;
        w.firmwares(&fw.mode, hdmi)
            .filter(|s| modeset::runs(&io, fw.pipe, s))
    });
    if setup.is_none() {
        ways.clear();
        io.0.log(format_args!(
            "firmware's link is not one to set anew: its mode only"
        ));
    }
    let console = Console {
        running: Running {
            mode: fw.mode,
            setup,
        },
        picture: fw.console,
        shares,
    };
    let display = Arc::new(Display::new(io, &global, &irq, fw.pipe, latency, console));

    let mut b = KmsBuilder::new(KmsLimits {
        min_width: 1,
        max_width: plane::MAX_PITCH_PIXELS,
        min_height: 1,
        max_height: plane::MAX_PITCH_PIXELS,
    });
    let mut crtcs = 0;
    for head in &display.heads {
        let c = b.crtc(Arc::new(Crtc {
            display: Arc::clone(&display),
            head: Arc::clone(head),
        }));
        crtcs |= 1 << c;
        b.plane(
            Arc::new(Primary(Arc::clone(head))),
            PlaneKind::Primary,
            1 << c,
        );
        let cursor = Arc::new(CursorPlane(Arc::clone(head)));
        b.plane(cursor, PlaneKind::Cursor, 1 << c);
    }
    let mut links: Vec<_> = ways
        .iter()
        .map(|w| {
            let connector = match w.wires {
                Wires::Hdmi => DRM_MODE_CONNECTOR_HDMIA,
                Wires::DisplayPort => DRM_MODE_CONNECTOR_DISPLAYPORT,
            };
            (connector, Some(w.clone()))
        })
        .collect();
    if links.is_empty() {
        links.push((fw.connector, None));
    }
    for (connector, port) in links {
        let link = Arc::new(Link {
            display: Arc::clone(&display),
            head: AtomicUsize::new(0),
            connector,
            port,
        });
        let e = b.encoder(Arc::clone(&link) as _, crtcs, 0);
        b.connector(link, &[e]);
    }
    let kms = b.build().map_err(Refused::Core)?;
    display.take_over();
    Ok(Arc::new(Card {
        kms,
        display,
        ways,
        unit: AtomicU32::new(0),
        render: Once::new(),
    }))
}

impl Card {
    pub(crate) fn bell(&self) -> &Arc<Bell> {
        &self.display.bell
    }

    /// Lets sound through the link firmware left up. Whether there is any.
    pub(crate) fn start_sound(&self, s: &Sleepable) -> bool {
        self.display.start_sound(s)
    }

    pub(crate) fn set_unit(&self, unit: u32) {
        self.unit.store(unit, Ordering::Release);
    }

    /// A frame began on `pipe` at `now_ns`.
    pub(crate) fn frame(&self, s: &Sleepable, pipe: Pipe, now_ns: u64) {
        if let Some(n) = self.display.heads.iter().position(|h| h.pipe == pipe) {
            self.kms.vblank(s, n, now_ns);
        }
    }

    /// A way for each port.
    fn ports(&self) -> impl Iterator<Item = &Way> {
        self.ways
            .chunk_by(|a, b| a.port() == b.port())
            .filter_map(<[Way]>::first)
    }

    /// The ports as they are now, for [`Card::round`].
    pub(crate) fn watch(&self) -> Vec<Watched> {
        let watched = |p: &Way| Watched {
            line: p.line(&self.display.io),
            tries: 2,
        };
        self.ports().map(watched).collect()
    }

    /// The worker's round: a frame for whoever waits for one of a pipe that
    /// is off, the console's mode, the monitors that came or went, and a link
    /// that did. Whether to look again soon.
    pub(crate) fn round(&self, s: &Sleepable, watch: &mut [Watched]) -> bool {
        for (n, head) in self.display.heads.iter().enumerate() {
            if head.take_starved() {
                self.kms.vblank(s, n, self.display.io.0.now_ns());
            }
        }
        self.display.restore_console(s);
        let irq = &self.display.main().irq;
        let plugged = irq.plugged();
        let mut soon = !irq.active();
        for (port, seen) in self.ports().zip(watch) {
            let again = plugged & 1 << port.port() as u32 != 0;
            let change = self.look(s, port, seen, again);
            soon |= seen.tries != 0 && seen.line && port.monitors.get(port.port()).is_none();
            let Some(wires) = change else {
                continue;
            };
            let changed = |w: &Way| w.port() == port.port() && w.wires == wires;
            let ids = self.kms.connector_ids();
            let id = self.ways.iter().position(changed).and_then(|n| ids.get(n));
            let (unit, id) = (self.unit.load(Ordering::Acquire), id.copied().unwrap_or(0));
            self.display
                .io
                .0
                .notify_hotplug(&alloc::format!("cdev=dri/card{unit} connector={id}"));
        }
        self.display.mend_links(s);
        soon
    }

    /// The connector whose monitor came or went. `again`: something was plugged
    /// in or out, even if the line is as before.
    fn look(&self, s: &Sleepable, port: &Way, seen: &mut Watched, again: bool) -> Option<Wires> {
        /// A line that is down for less is a monitor that asks for notice, or
        /// a plug being pushed in.
        const SETTLE_MS: u32 = 300;
        /// Some take seconds to answer after they are plugged in.
        const TRIES: u8 = 8;
        let io = &self.display.io;
        let letter = port.port().letter();
        let line = port.line(io);
        let moved = again || line != seen.line;
        if moved {
            io.0.sleep_ms(s, SETTLE_MS);
            if port.line(io) != line {
                return None;
            }
            *seen = Watched { line, tries: TRIES };
        }
        let had = port.monitors.get(port.port());
        if !line {
            let had = had?;
            port.monitors.forget(port.port());
            io.0.log(format_args!("port {letter}: the monitor is gone"));
            return Some(had.wires());
        }
        if seen.tries == 0 || (had.is_some() && !moved) {
            return None;
        }
        seen.tries -= 1;
        let read = || port.monitors.read(io, s, &port.output);
        self.display.between_modes(s, read);
        match (had, port.monitors.get(port.port())) {
            (Some(a), Some(b)) if a.id == b.id && a.wires() == b.wires() => None,
            (_, Some(now)) => {
                io.0.log(format_args!("port {letter}: a monitor"));
                Some(now.wires())
            }
            (Some(had), None) => {
                io.0.log(format_args!("port {letter}: the monitor is gone"));
                Some(had.wires())
            }
            (None, None) => None,
        }
    }

    /// Lets the display go, as firmware would have it.
    pub(crate) fn let_go(&self) {
        for head in &self.display.heads {
            plane::checksums(&self.display.io, head.pipe, false);
        }
    }
}

impl DrmDriver for Card {
    fn info(&self) -> DriverInfo {
        // By the reference's name Mesa looks for engines.
        if self.render.get().is_none() {
            return DriverInfo {
                name: "intel-display",
                desc: "Intel display",
                date: "20261223",
                major: 1,
                minor: 0,
                patch: 0,
            };
        }
        DriverInfo {
            name: "i915",
            desc: "Intel Graphics",
            date: "20230929",
            major: 1,
            minor: 6,
            patch: 0,
        }
    }

    fn render(&self) -> bool {
        self.render.get().is_some()
    }

    fn ioctl_cx(&self, cx: &IoctlCx<'_>, nr: u8, arg: &mut [u8]) -> Result<usize, Errno> {
        let render = self.render.get().ok_or(Errno::ENODEV)?;
        render.ioctl(cx, nr, arg)
    }

    fn handle_closed(&self, file: u64, gem: &Arc<Gem>) {
        if let Some(r) = self.render.get() {
            r.handle_closed(file, gem);
        }
    }

    fn file_closed(&self, file: u64) {
        if let Some(r) = self.render.get() {
            r.file_closed(file);
        }
    }

    fn kms(&self) -> Option<&Kms> {
        Some(&self.kms)
    }

    fn dumb(&self) -> Option<DumbLimits> {
        Some(DumbLimits {
            pitch_align: plane::PITCH_ALIGN,
            ..DumbLimits::default()
        })
    }

    fn layout(&self, gem: &Gem, pitch: u32) -> Result<Modifier, Errno> {
        match Buffer::tiling(gem) {
            (0, _) => Ok(MOD_LINEAR),
            (1, stride) if stride == pitch => Ok(MOD_INTEL_X),
            _ => Err(Errno::EINVAL),
        }
    }

    fn dumb_placement(&self) -> Placement {
        // The display does not look in the processor's caches.
        Placement::SYSTEM_NONCOHERENT
    }

    fn sync_for_device(&self, gem: &Gem, range: core::ops::Range<u64>) {
        if !Buffer::show(gem) {
            return;
        }
        let Ok(pages) = gem.phys_pages() else { return };
        let page = i915::gtt::PAGE;
        for (n, pa) in (0u64..).zip(pages) {
            if n * page < range.end && (n + 1) * page > range.start {
                self.display.io.0.clean_page(pa);
            }
        }
    }

    fn last_close(&self) {
        // The console is shown again, by the worker if it takes a mode set.
        // What the client showed is held until the display is seen to have
        // left it.
        self.display.return_console();
        for head in &self.display.heads {
            for shown in &head.shown {
                shown.replace(None, head.frames());
            }
        }
    }

    fn release_display(&self, s: &Sleepable) -> bool {
        self.display.return_console();
        self.display.restore_console(s);
        // Each is waited for, whatever the first says.
        let late = self.display.heads.iter().filter(|h| !h.settle(s)).count();
        late == 0
    }

    fn panic_restore(&self) {
        self.display.panic();
    }
}

#[cfg(test)]
#[path = "card_tests.rs"]
mod tests;
