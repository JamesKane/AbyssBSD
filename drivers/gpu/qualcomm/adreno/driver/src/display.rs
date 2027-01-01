// SPDX-License-Identifier: BSD-2-Clause
//! The display processor beside the graphics processor: the same firmware device has both
//! (its first memory resource is the display subsystem's), and Mesa expects one card that
//! shows what it draws.

//!
//! The display is firmware's, taken over as it runs: one pipeline, in the mode firmware set,
//! given other buffers to read (docs/hardware/radxa-dragon-q8b/gpu-display.md §1). It reads
//! memory by a 32-bit address with no translation (firmware's SMMU stream for it is left as
//! it is) and without looking in the processor's caches, so what it shows is a buffer over
//! one run of write-combined memory below 4 GiB ([`Scanout`]).

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write as _;
use core::sync::atomic::Ordering;

use abi::drm::{
    DRM_MODE_CONNECTOR_HDMIA, DRM_MODE_ENCODER_TMDS, DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_NVSYNC,
    DRM_MODE_FLAG_PHSYNC, DRM_MODE_FLAG_PVSYNC, DRM_MODE_TYPE_DRIVER, DRM_MODE_TYPE_PREFERRED,
};
use abi::errno::Errno;
use bus::MmioGrant;
use drm::gem::Gem;
use drm::kms::{
    Connection, ConnectorHw, CrtcHw, CrtcUpdate, EncoderHw, Fb, Kms, KmsLimits, PlaneHw, PlaneKind,
    PlaneUpdate,
};
use drm::{IoctlCx, KmsBuilder};
use drm_fourcc::format::{ARGB8888, XRGB8888};
use drm_fourcc::{Fourcc, MOD_LINEAR};
use kms_check::{Mode, Visible};
use qcom_dpu::{Io, Pipeline, Timing, regs as at};
use regs::Bytes;
use sched::Sleepable;
use sync::SpinLock;

use crate::Device;

/// Where a scan-out buffer must end: the display's address registers are 32 bits wide.
const REACH: u64 = 1 << 32;
/// The largest scan-out buffer: more than any mode one mixer shows (2560 pixels wide) needs.
const LARGEST: u64 = 64 << 20;
/// How long the display is given to take what was programmed, in milliseconds: three frames
/// of the slowest mode worth having.
const TAKE_MS: u32 = 150;

/// The display subsystem's registers in the device's first memory resource, which goes on
/// into the display clock controller's: nothing past the subsystem's own is reached.
pub(crate) struct Regs<'a>(pub(crate) &'a MmioGrant<Bytes>);

/// Where the subsystem's registers end (README §4.1).
const END: usize = 0xD_0000;

impl Regs<'_> {
    fn place(&self, at: u32) -> Option<usize> {
        let at = usize::try_from(at).ok()?;
        (at % 4 == 0 && at + 4 <= END.min(self.0.len())).then_some(at)
    }
}

impl Io for Regs<'_> {
    fn read(&self, at: u32) -> u32 {
        // A register outside the window is not there.
        self.place(at).map_or(u32::MAX, |at| self.0.read32(at))
    }

    fn write(&self, at: u32, v: u32) {
        if let Some(at) = self.place(at) {
            self.0.write32(at, v);
        }
    }
}

/// What firmware left running, in words, and the registers that say so; nothing is written.
pub(crate) fn describe(io: &dyn Io) -> String {
    let mut out = String::new();
    let row = |out: &mut String, name: &str, base: u32, at: &[u32]| {
        let _ = write!(out, "\n{name}");
        for &a in at {
            let _ = write!(out, " {a:#x}={:#x}", io.read(base + a));
        }
    };
    match qcom_dpu::adopt(io) {
        Ok(p) => {
            let t = p.timing;
            let _ = write!(
                out,
                "{} on control path {}, interface {}: {}x{} ({} {} {} / {} {} {}), buffer {:#x}, {} bytes a line{}",
                p.pipe().name,
                p.ctl,
                p.interface,
                t.hdisplay,
                t.vdisplay,
                t.hsync_start,
                t.hsync_end,
                t.htotal,
                t.vsync_start,
                t.vsync_end,
                t.vtotal,
                p.shown.addr,
                p.shown.stride,
                if p.pending(io) {
                    ", a flush pending"
                } else {
                    ""
                },
            );
        }
        Err(e) => {
            let _ = write!(out, "not taken over: {e}");
        }
    }
    let _ = write!(
        out,
        "\nversion {:#x}, interrupts {:#x}; display processor's raised {:#x}, let through {:#x}",
        io.read(at::MDSS_HW_VERSION),
        io.read(at::MDSS_INTR_STATUS),
        io.read(at::INTR_STATUS),
        io.read(at::INTR_EN),
    );
    // Every control path that drives something, with what it drives.
    for c in 0..at::CTLS {
        let base = at::ctl(c);
        let interfaces = io.read(base + at::CTL_INTF_ACTIVE);
        if interfaces == 0 || interfaces == u32::MAX {
            continue;
        }
        row(
            &mut out,
            &alloc::format!("control path {c}:"),
            base,
            &[0x14, 0x18, 0xE4, 0xE8, 0xF4, 0xFC, 0x130, 0x134],
        );
        // The mixers it has a pipe on.
        let staged = |m: usize| {
            [
                at::ctl_layer(m),
                at::ctl_layer_ext(m),
                at::ctl_layer_ext2(m),
            ]
            .iter()
            .any(|&r| io.read(base + r) != 0)
        };
        for m in (0..at::MIXERS).filter(|&m| staged(m)) {
            row(
                &mut out,
                &alloc::format!("  mixer {m} stages:"),
                base,
                &[
                    at::ctl_layer(m),
                    at::ctl_layer_ext(m),
                    at::ctl_layer_ext2(m),
                ],
            );
            row(
                &mut out,
                &alloc::format!("  mixer {m}:"),
                at::mixer(m),
                &[0x0, 0x4, 0x20, 0x24],
            );
        }
        for (n, &dp) in at::DISPLAYPORT.iter().enumerate() {
            // Only a controller whose interface runs has its registers read.
            let runs = at::INTERFACES.iter().enumerate().any(|(i, f)| {
                interfaces & (1 << i) != 0
                    && io.read(f.base + at::INTF_TIMING_ENGINE_EN) & 1 != 0
                    && matches!((i, n), (0 | 3, 0) | (4 | 8, 1) | (6 | 7, 2) | (5, 3))
            });
            if runs {
                row(
                    &mut out,
                    &alloc::format!("  DisplayPort controller {n}:"),
                    dp,
                    &[
                        // Not the side channel's data register (0x234): a read takes a byte.
                        0x0, 0x20, 0x24, 0x200, 0x204, 0x208, 0x20C, 0x210, 0x214, 0x218, 0x21C,
                        0x220, 0x224, 0x228, 0x22C, 0x230, 0x238, 0x23C, 0x240, 0x244, 0x248,
                        0x400, 0x408, 0x40C, 0x414, 0x418, 0x41C, 0x420, 0x424, 0x428, 0x438,
                        0x44C,
                    ],
                );
            }
        }
        for (i, f) in at::INTERFACES.iter().enumerate() {
            if interfaces & (1 << i) != 0 {
                row(
                    &mut out,
                    &alloc::format!("  interface {i}:"),
                    f.base,
                    &[
                        0x0, 0x4, 0x8, 0xC, 0x14, 0x1C, 0x24, 0x3C, 0x5C, 0x90, 0x170, 0x234,
                        0x238, 0x25C,
                    ],
                );
            }
        }
        let fetching = io.read(base + at::CTL_FETCH_PIPE_ACTIVE);
        for p in &at::PIPES {
            let on = (0..at::MIXERS).any(|m| {
                let r = if p.stage.0 {
                    at::ctl_layer_ext2(m)
                } else {
                    at::ctl_layer(m)
                };
                (io.read(base + r) >> p.stage.1) & 7 != 0
            });
            if on || fetching & p.fetch != 0 {
                row(
                    &mut out,
                    &alloc::format!("  {}:", p.name),
                    p.base,
                    &[
                        0x0, 0x4, 0x8, 0xC, 0x10, 0x14, 0x24, 0x30, 0x34, 0x38, 0x170,
                    ],
                );
            }
        }
    }
    out
}

/// A scan-out buffer's tag.
pub(crate) struct Scanout {
    base: u64,
    /// What the buffer was made with (the render node's flags; 0 for a dumb buffer).
    pub(crate) flags: u32,
}

impl Scanout {
    /// The physical address of its first byte; its frames follow one another.
    pub(crate) fn base(&self) -> u64 {
        self.base
    }
}

/// A buffer of `size` bytes the display can show, with no handle yet.
pub(crate) fn scanout_gem(cx: &IoctlCx<'_>, size: u64, flags: u32) -> Result<Arc<Gem>, Errno> {
    if size > LARGEST {
        return Err(Errno::EINVAL);
    }
    cx.unnamed_run_gem(size, REACH, &|first| {
        Arc::new(Scanout {
            base: first.addr().get(),
            flags,
        })
    })
}

/// The mode the pipeline runs, with the pixel clock that makes a frame last `frame_ns`.
pub(crate) fn mode_of(t: &Timing, frame_ns: u64) -> Mode {
    let pixels = u64::from(t.htotal) * u64::from(t.vtotal);
    // Pixels a millisecond are kilohertz.
    let khz = (pixels * 1_000_000)
        .checked_div(frame_ns)
        .and_then(|k| u32::try_from(k).ok())
        .unwrap_or(0);
    let flag = |low, n, p| if low { n } else { p };
    Mode {
        clock_khz: khz,
        hdisplay: t.hdisplay,
        hsync_start: t.hsync_start,
        hsync_end: t.hsync_end,
        htotal: t.htotal,
        vdisplay: t.vdisplay,
        vsync_start: t.vsync_start,
        vsync_end: t.vsync_end,
        vtotal: t.vtotal,
        flags: flag(t.hsync_low, DRM_MODE_FLAG_NHSYNC, DRM_MODE_FLAG_PHSYNC)
            | flag(t.vsync_low, DRM_MODE_FLAG_NVSYNC, DRM_MODE_FLAG_PVSYNC),
        kind: DRM_MODE_TYPE_PREFERRED | DRM_MODE_TYPE_DRIVER,
        ..Mode::default()
    }
}

/// The screen, shared by the card's objects.
struct Screen {
    dev: Arc<Device>,
    pipeline: Pipeline,
    mode: Mode,
    /// The frame interrupt arrives: frames are counted by it.
    frames: bool,
    /// What is shown, and what was shown before it, twice over: a buffer goes only when three
    /// commits have replaced it, as the display reads one until it has taken the next.
    held: SpinLock<[Option<Arc<Fb>>; 3]>,
}

impl Screen {
    fn io<R>(&self, f: impl FnOnce(&dyn Io) -> R) -> Option<R> {
        self.dev.display.as_ref().map(|w| f(&Regs(w)))
    }

    /// Has the display read firmware's framebuffer again, which the kernel's console draws
    /// on: register writes, no lock, no wait.
    fn show_firmware(&self) {
        let shown = self.pipeline.shown;
        self.io(|io| self.pipeline.show(io, shown.addr, shown.stride));
    }

    /// Whether the display took what was programmed, within [`TAKE_MS`].
    fn taken_soon(&self) -> bool {
        for _ in 0..TAKE_MS {
            if self.io(|io| !self.pipeline.pending(io)).unwrap_or(true) {
                return true;
            }
            bus::manager().delay_us(1000);
        }
        false
    }

    /// Where the display reads `fb` from to show the part `v` of it, and the bytes from a line
    /// to the next: `None` for what it cannot show, which is anything but a whole screen of
    /// one of its own buffers, unscaled.
    fn source(&self, fb: &Fb, v: &Visible) -> Option<(u32, u16)> {
        let (w, h) = (u32::from(self.mode.hdisplay), u32::from(self.mode.vdisplay));
        if fb.modifier != MOD_LINEAR
            || (v.dst.x, v.dst.y, v.dst.w, v.dst.h) != (0, 0, w, h)
            || (v.src.w, v.src.h) != (w << 16, h << 16)
            || (v.src.x | v.src.y) & 0xFFFF != 0
        {
            return None;
        }
        let gem = fb.gems[0].as_ref()?;
        let scanout = gem.tag()?.downcast_ref::<Scanout>()?;
        let pitch = u64::from(fb.pitches[0]);
        let stride = u16::try_from(pitch).ok()?;
        let (x, y) = (u64::from(v.src.x >> 16), u64::from(v.src.y >> 16));
        let first = u64::from(fb.offsets[0])
            .checked_add(y.checked_mul(pitch)?)?
            .checked_add(x * 4)?;
        // The last line read ends inside the buffer.
        let end = first
            .checked_add(u64::from(h - 1).checked_mul(pitch)?)?
            .checked_add(u64::from(w) * 4)?;
        if pitch < u64::from(w) * 4 || end > gem.size() {
            return None;
        }
        let addr = scanout.base().checked_add(first)?;
        (addr.checked_add(end - first)? <= REACH).then_some(())?;
        Some((u32::try_from(addr).ok()?, stride))
    }
}

struct Crtc(Arc<Screen>);

impl CrtcHw for Crtc {
    fn vblank_enable(&self, on: bool) {
        if self.0.frames {
            self.0.io(|io| self.0.pipeline.frame_interrupt(io, on));
        }
    }

    fn vblank_interrupt(&self) -> bool {
        self.0.frames
    }

    fn taken(&self) -> bool {
        self.0.io(|io| !self.0.pipeline.pending(io)).unwrap_or(true)
    }

    fn check(&self, u: &CrtcUpdate<'_>) -> Result<(), Errno> {
        // The one mode firmware set: nothing here changes the timing or the link.
        let (true, Some(m)) = (u.new.active, u.new.mode.as_ref()) else {
            return Ok(());
        };
        let ours = &self.0.mode;
        if (m.hdisplay, m.vdisplay, m.htotal, m.vtotal)
            != (ours.hdisplay, ours.vdisplay, ours.htotal, ours.vtotal)
        {
            return Err(Errno::EINVAL);
        }
        Ok(())
    }
}

struct Plane(Arc<Screen>);

const FORMATS: &[Fourcc] = &[XRGB8888, ARGB8888];

impl PlaneHw for Plane {
    fn release(&self) {
        let gone = core::mem::take(&mut *self.0.held.lock());
        drop(gone);
    }

    // Both as firmware's format reads them: the fourth byte is not looked at.
    fn formats(&self) -> &[Fourcc] {
        FORMATS
    }

    fn check(&self, u: &PlaneUpdate<'_>) -> Result<(), Errno> {
        let (Some(fb), true) = (u.fb, u.visible.shown) else {
            return Ok(());
        };
        self.0
            .source(fb, &u.visible)
            .map(|_| ())
            .ok_or(Errno::EINVAL)
    }

    fn commit(&self, u: &PlaneUpdate<'_>) {
        let screen = &self.0;
        let source = match (u.fb, u.visible.shown, u.crtc) {
            (Some(fb), true, Some(_)) => screen.source(fb, &u.visible).map(|at| (fb, at)),
            _ => None,
        };
        let mut held = screen.held.lock();
        match source {
            Some((fb, (addr, stride))) => {
                screen.io(|io| screen.pipeline.show(io, addr, stride));
                if !held[0].as_ref().is_some_and(|h| Arc::ptr_eq(h, fb)) {
                    held[2] = held[1].take();
                    held[1] = held[0].replace(Arc::clone(fb));
                }
            }
            // The pipeline cannot show nothing as it is: the console's picture, then.
            None => {
                screen.show_firmware();
                held[2] = held[1].take();
                held[1] = held[0].take();
            }
        }
        // What went out of the list is dropped with the lock released.
        let gone = held[2].take();
        drop(held);
        drop(gone);
    }
}

struct Encoder;

impl EncoderHw for Encoder {
    fn kind(&self) -> u32 {
        DRM_MODE_ENCODER_TMDS
    }
}

struct Connector(Arc<Screen>);

impl ConnectorHw for Connector {
    // The board's socket, behind a DisplayPort controller and a converter chip.
    fn kind(&self) -> u32 {
        DRM_MODE_CONNECTOR_HDMIA
    }

    // Firmware found a monitor there; nothing here can ask again yet.
    fn detect(&self) -> Connection {
        Connection::Connected
    }

    fn modes(&self) -> Vec<Mode> {
        alloc::vec![self.0.mode]
    }

    fn edid(&self) -> Option<Vec<u8>> {
        self.0.dev.edid.lock().clone()
    }

    fn size_mm(&self) -> (u32, u32) {
        let edid = self.0.dev.edid.lock();
        // Bytes 21 and 22 of the identification: the picture's size in centimetres.
        match edid.as_deref() {
            Some(e) if e.len() > 22 => (u32::from(e[21]) * 10, u32::from(e[22]) * 10),
            _ => (0, 0),
        }
    }
}

/// The card's display side.
pub(crate) struct Display {
    pub(crate) kms: Kms,
    screen: Arc<Screen>,
}

impl Display {
    /// The display over `pipeline`, which runs `mode`; `frames`: its frame interrupt arrives.
    pub(crate) fn new(
        dev: &Arc<Device>,
        pipeline: Pipeline,
        mode: Mode,
        frames: bool,
    ) -> Result<Self, Errno> {
        let screen = Arc::new(Screen {
            dev: Arc::clone(dev),
            pipeline,
            mode,
            frames,
            held: SpinLock::new([None, None, None]),
        });
        let (w, h) = (u32::from(mode.hdisplay), u32::from(mode.vdisplay));
        let mut b = KmsBuilder::new(KmsLimits {
            min_width: w,
            max_width: w.max(4096),
            min_height: h,
            max_height: h.max(4096),
        });
        let c = b.crtc(Arc::new(Crtc(Arc::clone(&screen))));
        b.plane(
            Arc::new(Plane(Arc::clone(&screen))),
            PlaneKind::Primary,
            1 << c,
        );
        let e = b.encoder(Arc::new(Encoder), 1 << c, 0);
        b.connector(Arc::new(Connector(Arc::clone(&screen))), &[e]);
        Ok(Self {
            kms: b.build()?,
            screen,
        })
    }

    /// A frame began at `now_ns` of the platform's clock: the core counts it, and completes
    /// the commits the display has taken.
    pub(crate) fn frame(&self, s: &Sleepable, now_ns: u64) {
        let taken = CrtcHw::taken(&Crtc(Arc::clone(&self.screen)));
        self.kms.vblank_with(s, 0, now_ns, taken);
    }

    /// The console's picture back at once, as for a panic.
    pub(crate) fn show_firmware(&self) {
        self.screen.show_firmware();
    }

    /// The console's picture back, and whether the display reads it now: none of a program's
    /// buffers any more.
    pub(crate) fn release(&self) -> bool {
        self.screen.show_firmware();
        self.screen.taken_soon()
    }
}

/// Counts a frame seen at `now_ns` while the driver measures how long one lasts.
pub(crate) fn count_frame(dev: &Device, now_ns: u64) {
    if dev.frames[0].fetch_add(1, Ordering::AcqRel) == 0 {
        dev.frames[1].store(now_ns, Ordering::Release);
    }
    dev.frames[2].store(now_ns, Ordering::Release);
}

/// How long a frame lasts, from the frames counted: `None` with fewer than three.
pub(crate) fn frame_ns(dev: &Device) -> Option<u64> {
    let n = dev.frames[0].load(Ordering::Acquire);
    let (first, last) = (
        dev.frames[1].load(Ordering::Acquire),
        dev.frames[2].load(Ordering::Acquire),
    );
    (n >= 3 && last > first).then(|| (last - first) / (n - 1))
}

/// The I2C address of a monitor's identification.
const IDENTIFICATION: u8 = 0x50;

/// Reads the sink's capabilities and the monitor's identification over the side channel of
/// the DisplayPort controller the pipeline feeds, keeps the identification for the connector,
/// and says how it went.
pub(crate) fn identify(dev: &Device) -> String {
    let (Some(window), Some(p)) = (&dev.display, *dev.pipeline.lock()) else {
        return "no display".into();
    };
    let Some(dp) = p.displayport() else {
        return "no DisplayPort controller".into();
    };
    if dev.side_channel_busy.swap(true, Ordering::AcqRel) {
        return "the side channel is in use".into();
    }
    let io = Regs(window);
    let pause = |us: u32| bus::manager().delay_us(u64::from(us));
    let channel = qcom_dpu::aux::Aux {
        io: &io,
        dp,
        pause: &pause,
        last: core::cell::Cell::new(0),
    };
    let aux = displayport::aux::Aux(&channel);
    let mut out = String::new();
    let mut caps = [0u8; 16];
    match aux.read(0, &mut caps) {
        Ok(()) => {
            let _ = writeln!(out, "sink: {caps:02x?}");
        }
        Err(e) => {
            let _ = writeln!(out, "sink: {e:?}");
        }
    }
    let mut data = alloc::vec![0u8; 128];
    let mut result = channel.i2c_read(IDENTIFICATION, 0, &mut data);
    // The block that follows the first, if it says there is one. (Further ones are in
    // another segment, which is not read.)
    if result.is_ok() && data[126] > 0 {
        let mut next = [0u8; 128];
        result = channel.i2c_read(IDENTIFICATION, 128, &mut next);
        data.extend_from_slice(&next);
        if data[126] > 1 {
            // A parser is not to look for blocks that were not read.
            data[127] = data[127].wrapping_add(data[126] - 1);
            data[126] = 1;
        }
    }
    dev.side_channel_busy.store(false, Ordering::Release);
    match result {
        Ok(()) => {
            let good = edid::parse(&data).is_ok();
            let _ = writeln!(
                out,
                "identification: {} bytes, {}",
                data.len(),
                if good {
                    "well formed"
                } else {
                    "not well formed: not kept"
                }
            );
            for row in data.chunks(16) {
                for b in row {
                    let _ = write!(out, "{b:02x}");
                }
                out.push('\n');
            }
            if good {
                *dev.edid.lock() = Some(data);
            }
        }
        Err(e) => {
            let _ = writeln!(
                out,
                "identification: {e:?} (the controller raised {:#x})",
                channel.last.get()
            );
        }
    }
    out
}
