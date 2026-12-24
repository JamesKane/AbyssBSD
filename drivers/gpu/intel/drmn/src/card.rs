// SPDX-License-Identifier: BSD-2-Clause
//! The display as a graphics card: the pipe firmware left running, in the
//! mode it runs, with its first plane and its cursor. Buffers are shown where
//! they are, through the global address space.
//!
//! The display takes what is programmed at the next vertical blanking, and
//! reads a replaced buffer until then. Each pipe counts its frames, so a
//! buffer goes when that count says it is no longer read, and a commit is
//! complete when a frame has begun since it.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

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
use drm::{DriverInfo, DrmDriver, DumbLimits, KmsBuilder};
use drm_fourcc::{Fourcc, format};
use i915::display::{self, Active, Pipe};
use i915::plane::{self, Colour, Cursor, CursorSize, Format, Picture};
use i915::watermark::{self, Latency, Load, Shares, Timing};
use kms_check::Mode;
use sched::Sleepable;
use sync::SpinLock;

use crate::global::{Global, Mapping};
use crate::irq::Irq;
use crate::machine::Io;

/// The largest picture a plane shows.
const MAX_WIDTH: u32 = 5120;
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
fn mode_of(a: &Active) -> Option<Mode> {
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

/// What the display engine and its planes share.
#[derive(Debug)]
struct Head {
    io: Io,
    global: Arc<Global>,
    irq: Arc<Irq>,
    pipe: Pipe,
    mode: Mode,
    timing: Timing,
    latency: Latency,
    /// Firmware's surface, which the console draws on, and its share of the
    /// buffer: kept ready, for a panic can neither compute nor wait.
    console: Picture,
    console_shares: Shares,
    /// The frame count when something was last programmed.
    programmed: AtomicU32,
}

impl Head {
    fn frames(&self) -> u32 {
        // A GPU that is gone reads nothing any more.
        plane::frames(&self.io, self.pipe).unwrap_or(0)
    }

    /// The shares with these on the pipe. The first plane's is always that of
    /// a whole picture of the deepest pixels, so that it does not change
    /// while the cursor reads its own.
    fn shares(&self, cursor: Option<Load>) -> Option<Shares> {
        shares(&self.mode, &self.timing, &self.latency, cursor)
    }

    /// Shows the console: register writes, and nothing that waits.
    fn show_console(&self) {
        plane::hide_cursor(&self.io, self.pipe, &self.console_shares.cursor);
        if let Some(share) = self.console_shares.planes.first() {
            plane::show(&self.io, self.pipe, 0, &self.console, share);
        }
        self.touched();
    }

    /// Notes that something was programmed.
    fn touched(&self) {
        // Release: whoever sees this count has the writes behind it.
        self.programmed.store(self.frames(), Ordering::Release);
    }

    /// Whether the display has taken what was programmed.
    fn taken(&self) -> bool {
        self.frames() != self.programmed.load(Ordering::Acquire)
    }
}

fn shares(mode: &Mode, timing: &Timing, latency: &Latency, cursor: Option<Load>) -> Option<Shares> {
    let whole = Load {
        width: u32::from(mode.hdisplay),
        height: u32::from(mode.vdisplay),
        bytes_per_pixel: 4,
        tiling: Picture::TILING,
    };
    let all = 0..watermark::BLOCKS;
    watermark::share(all, true, timing, latency, &[Some(whole)], cursor)
}

/// A framebuffer the display reads, or did.
#[derive(Debug)]
struct Held {
    fb: Arc<Fb>,
    map: Arc<Mapping>,
    /// The frame count when another took its place.
    replaced: Option<u32>,
}

/// The framebuffers of a plane: at most one shown, and those it may still
/// read.
#[derive(Debug)]
struct Shown(SpinLock<Vec<Held>>);

impl Shown {
    fn new() -> Self {
        Self(SpinLock::new(Vec::new()))
    }

    /// The mapping of `fb`, if it is among them.
    fn find(&self, fb: &Arc<Fb>) -> Option<Arc<Mapping>> {
        let held = self.0.lock();
        let h = held.iter().find(|h| Arc::ptr_eq(&h.fb, fb))?;
        Some(Arc::clone(&h.map))
    }

    /// Notes that `new` is shown from the next frame on, instead of what was;
    /// `frame` is the count now. Buffers replaced long enough ago go.
    fn replace(&self, new: Option<(Arc<Fb>, Arc<Mapping>)>, frame: u32) {
        /// What was replaced during a frame is read to its end; one more, for
        /// a count read just before it changed.
        const FRAMES: u32 = 2;
        // Room made before the lock is taken; what goes, goes after it.
        let mut keep = Vec::with_capacity(8);
        let mut all;
        {
            let mut held = self.0.lock();
            all = core::mem::take(&mut *held);
            for h in &mut all {
                h.replaced.get_or_insert(frame);
            }
            let again = |h: &Held| new.as_ref().is_some_and(|(fb, _)| Arc::ptr_eq(&h.fb, fb));
            let read = |h: &Held| h.replaced.is_none_or(|at| frame.wrapping_sub(at) < FRAMES);
            keep.extend(all.extract_if(.., |h| read(h) && !again(h)));
            keep.extend(new.map(|(fb, map)| Held {
                fb,
                map,
                replaced: None,
            }));
            *held = keep;
        }
        drop(all);
    }

    /// Lets go of all: the display reads none.
    fn clear(&self) {
        let gone = core::mem::take(&mut *self.0.lock());
        drop(gone);
    }
}

#[derive(Debug)]
struct Crtc(Arc<Head>);

impl CrtcHw for Crtc {
    fn vblank_enable(&self, on: bool) {
        self.0.irq.vblank(self.0.pipe, on);
    }

    fn vblank_interrupt(&self) -> bool {
        self.0.irq.active()
    }

    fn taken(&self) -> bool {
        self.0.taken()
    }

    fn check(&self, u: &CrtcUpdate<'_>) -> Result<(), Errno> {
        // Firmware's mode only, until the driver sets modes itself.
        match (u.new.active, u.new.mode.as_ref()) {
            (true, Some(m)) if !same_mode(m, &self.0.mode) => Err(Errno::EINVAL),
            _ => Ok(()),
        }
    }

    fn commit(&self, _: &CrtcUpdate<'_>) {
        // The planes took effect by themselves; this is the last of a commit.
        // A pipe that is off is black: the link stays up.
        self.0.irq.errors(self.0.pipe, true);
        self.0.touched();
    }
}

#[derive(Debug)]
struct Primary {
    head: Arc<Head>,
    shown: Arc<Shown>,
}

impl PlaneHw for Primary {
    fn release(&self) {
        self.shown.clear();
    }

    fn formats(&self) -> &[Fourcc] {
        &FORMATS
    }

    fn check(&self, u: &PlaneUpdate<'_>) -> Result<(), Errno> {
        let (Some(fb), true) = (u.fb, u.visible.shown) else {
            return Ok(());
        };
        let format = pixel(fb.format).ok_or(Errno::EINVAL)?;
        let (pitch, bytes) = (fb.pitches[0], format.bytes_per_pixel());
        let v = u.visible;
        let fits = pitch.is_multiple_of(plane::PITCH_ALIGN)
            && pitch <= plane::MAX_PITCH.min(plane::MAX_PITCH_PIXELS * bytes)
            && fb.offsets[0].is_multiple_of(bytes)
            // Whole pixels, and no scaling.
            && (v.src.x | v.src.y | v.src.w | v.src.h) & 0xffff == 0
            && (v.src.w >> 16, v.src.h >> 16) == (v.dst.w, v.dst.h)
            && v.dst.w <= MAX_WIDTH
            && v.dst.h <= MAX_HEIGHT;
        fits.then_some(()).ok_or(Errno::EINVAL)
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let h = &self.head;
        let shown =
            u.fb.filter(|_| u.visible.shown && u.crtc.is_some())
                .and_then(|fb| self.show(fb, u));
        if shown.is_none() {
            plane::hide(&h.io, h.pipe, 0);
        }
        self.shown.replace(shown, h.frames());
    }
}

impl Primary {
    /// Shows it, or `None` if it cannot be mapped.
    fn show(&self, fb: &Arc<Fb>, u: &PlaneUpdate<'_>) -> Option<(Arc<Fb>, Arc<Mapping>)> {
        let h = &self.head;
        let format = pixel(fb.format)?;
        let map = map(&self.shown, &h.global, fb)?;
        let (src, dst) = (u.visible.src, u.visible.dst);
        let line = (src.y >> 16).checked_mul(fb.pitches[0])?;
        let picture = Picture {
            format,
            address: map.address,
            pitch: fb.pitches[0],
            offset: line
                .checked_add((src.x >> 16) * format.bytes_per_pixel())?
                .checked_add(fb.offsets[0])?,
            width: dst.w,
            height: dst.h,
            x: u32::try_from(dst.x).ok()?,
            y: u32::try_from(dst.y).ok()?,
        };
        plane::show(&h.io, h.pipe, 0, &picture, h.console_shares.planes.first()?);
        Some((Arc::clone(fb), map))
    }
}

/// `fb`'s mapping: the one it has, or a new one.
fn map(shown: &Shown, global: &Arc<Global>, fb: &Arc<Fb>) -> Option<Arc<Mapping>> {
    if let Some(m) = shown.find(fb) {
        return Some(m);
    }
    global.map(fb.gems[0].as_ref()?).ok().map(Arc::new)
}

#[derive(Debug)]
struct CursorPlane {
    head: Arc<Head>,
    shown: Arc<Shown>,
}

/// The cursor's load on the buffer.
fn cursor_load(size: CursorSize, height: u32) -> Load {
    Load {
        width: size.width(),
        height,
        bytes_per_pixel: 4,
        tiling: Picture::TILING,
    }
}

impl PlaneHw for CursorPlane {
    fn release(&self) {
        self.shown.clear();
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
        if !fits || self.head.shares(Some(cursor_load(size, dst.h))).is_none() {
            return Err(Errno::EINVAL);
        }
        Ok(())
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let h = &self.head;
        let shown =
            u.fb.filter(|_| u.visible.shown && u.crtc.is_some())
                .and_then(|fb| self.show(fb, u));
        if shown.is_none() {
            plane::hide_cursor(&h.io, h.pipe, &h.console_shares.cursor);
        }
        self.shown.replace(shown, h.frames());
    }
}

impl CursorPlane {
    fn show(&self, fb: &Arc<Fb>, u: &PlaneUpdate<'_>) -> Option<(Arc<Fb>, Arc<Mapping>)> {
        let h = &self.head;
        let dst = u.new.dst;
        let size = CursorSize::from_width(dst.w)?;
        let shares = h.shares(Some(cursor_load(size, dst.h)))?;
        let map = map(&self.shown, &h.global, fb)?;
        let cursor = Cursor {
            address: map.address,
            size,
            height: dst.h,
            // Not clipped: the hardware does that.
            x: dst.x,
            y: dst.y,
        };
        plane::show_cursor(&h.io, h.pipe, &cursor, &shares.cursor);
        Some((Arc::clone(fb), map))
    }
}

/// The link firmware set up, left as it is.
#[derive(Debug)]
struct Link {
    connector: u32,
    mode: Mode,
}

impl EncoderHw for Link {
    fn kind(&self) -> u32 {
        DRM_MODE_ENCODER_TMDS
    }
}

impl ConnectorHw for Link {
    fn kind(&self) -> u32 {
        self.connector
    }

    fn detect(&self) -> Connection {
        Connection::Connected
    }

    fn modes(&self) -> Vec<Mode> {
        alloc::vec![self.mode]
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
    timing: Timing,
    console: Picture,
    connector: u32,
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
        timing: Timing {
            pixel_khz: mode.clock_khz,
            htotal: a.horizontal.total,
            vblank: a.vertical.total - a.vertical.active,
        },
        console: Picture {
            format: Format {
                colour: Colour::Rgb888,
                red_first: false,
                alpha: false,
            },
            address: p.surface,
            pitch: p.pitch,
            offset: 0,
            width: p.width,
            height: p.height,
            x: 0,
            y: 0,
        },
        connector: match a.mode {
            display::Mode::DisplayPort | display::Mode::DisplayPortMultiStream => {
                DRM_MODE_CONNECTOR_DISPLAYPORT
            }
            _ => DRM_MODE_CONNECTOR_HDMIA,
        },
    })
}

/// The card.
pub(crate) struct Card {
    kms: Kms,
    head: Arc<Head>,
    shown: [Arc<Shown>; 2],
}

impl core::fmt::Debug for Card {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Card")
            .field("head", &self.head)
            .finish_non_exhaustive()
    }
}

/// Makes the card over what firmware left, and gives its picture the whole
/// display buffer.
pub(crate) fn create(
    io: Io,
    global: Arc<Global>,
    irq: Arc<Irq>,
    fw: &Firmware,
    latency: Latency,
) -> Result<Arc<Card>, Refused> {
    let console_shares = shares(&fw.mode, &fw.timing, &latency, None).ok_or(Refused::Watermarks)?;
    let head = Arc::new(Head {
        io,
        global,
        irq,
        pipe: fw.pipe,
        mode: fw.mode,
        timing: fw.timing,
        latency,
        console: fw.console,
        console_shares,
        programmed: AtomicU32::new(0),
    });
    let shown = [(); 2].map(|()| Arc::new(Shown::new()));
    let mut b = KmsBuilder::new(KmsLimits {
        min_width: 1,
        max_width: plane::MAX_PITCH_PIXELS,
        min_height: 1,
        max_height: plane::MAX_PITCH_PIXELS,
    });
    let c = b.crtc(Arc::new(Crtc(Arc::clone(&head))));
    let primary = Primary {
        head: Arc::clone(&head),
        shown: Arc::clone(&shown[0]),
    };
    b.plane(Arc::new(primary), PlaneKind::Primary, 1 << c);
    let cursor = CursorPlane {
        head: Arc::clone(&head),
        shown: Arc::clone(&shown[1]),
    };
    b.plane(Arc::new(cursor), PlaneKind::Cursor, 1 << c);
    let link = Arc::new(Link {
        connector: fw.connector,
        mode: fw.mode,
    });
    let e = b.encoder(Arc::clone(&link) as _, 1 << c, 0);
    b.connector(link, &[e]);
    let kms = b.build().map_err(Refused::Core)?;
    head.show_console();
    head.irq.errors(head.pipe, true);
    plane::checksums(&head.io, head.pipe, true);
    Ok(Arc::new(Card { kms, head, shown }))
}

impl Card {
    /// A frame began on `pipe` at `now_ns`.
    pub(crate) fn frame(&self, s: &Sleepable, pipe: Pipe, now_ns: u64) {
        if pipe == self.head.pipe {
            self.kms.vblank(s, 0, now_ns);
        }
    }

    /// Lets the display go, as firmware would have it.
    pub(crate) fn let_go(&self) {
        plane::checksums(&self.head.io, self.head.pipe, false);
    }

    /// Waits for the display to take what was programmed; whether it did.
    fn settle(&self, s: &Sleepable) -> bool {
        const LIMIT_MS: u32 = 100;
        for _ in 0..LIMIT_MS {
            if self.head.taken() {
                return true;
            }
            self.head.io.0.sleep_ms(s, 1);
        }
        false
    }
}

impl DrmDriver for Card {
    fn info(&self) -> DriverInfo {
        // Not yet the reference's name, by which Mesa looks for engines.
        DriverInfo {
            name: "intel-display",
            desc: "Intel display",
            date: "20261223",
            major: 1,
            minor: 0,
            patch: 0,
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

    fn dumb_placement(&self) -> Placement {
        // The display does not look in the processor's caches.
        Placement::SYSTEM_NONCOHERENT
    }

    fn sync_for_device(&self, gem: &Gem, range: core::ops::Range<u64>) {
        let Ok(pages) = gem.phys_pages() else { return };
        let page = i915::gtt::PAGE;
        for (n, pa) in (0u64..).zip(pages) {
            if n * page < range.end && (n + 1) * page > range.start {
                self.head.io.0.clean_page(pa);
            }
        }
    }

    fn last_close(&self) {
        // The console is shown again. What the client showed is held until
        // the display is seen to have left it.
        self.head.show_console();
        for s in &self.shown {
            s.replace(None, self.head.frames());
        }
    }

    fn release_display(&self, s: &Sleepable) -> bool {
        self.head.show_console();
        self.settle(s)
    }

    fn panic_restore(&self) {
        self.head.show_console();
    }
}

#[cfg(test)]
#[path = "card_tests.rs"]
mod tests;
