// SPDX-License-Identifier: BSD-2-Clause
//! Reading the pipeline firmware left running (README §3; chapter 01 §5, §6, §10; chapter 02
//! §2.3).
//!
//! Nothing is written. A pipeline is taken only if it is the plain kind the driver can go on
//! with: one source pipe showing an uncompressed four-byte buffer, unscaled, as the whole
//! picture of one interface that is running and feeds a DisplayPort controller, whose
//! registers say what the mode is.

use crate::Io;
use crate::regs::{self, Interface, Pipe};

/// A display mode's counts, in pixels and lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub hdisplay: u16,
    pub hsync_start: u16,
    pub hsync_end: u16,
    pub htotal: u16,
    pub vdisplay: u16,
    pub vsync_start: u16,
    pub vsync_end: u16,
    pub vtotal: u16,
    /// The synchronisation pulses are low.
    pub hsync_low: bool,
    pub vsync_low: bool,
}

/// What a source pipe reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub addr: u32,
    /// Bytes from a line to the next.
    pub stride: u16,
}

/// A running pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pipeline {
    pub ctl: usize,
    /// Its place in [`regs::PIPES`].
    pub pipe: usize,
    /// Its place in [`regs::INTERFACES`].
    pub interface: usize,
    pub timing: Timing,
    /// What firmware had it show.
    pub shown: Shown,
}

/// Why no pipeline was taken over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The subsystem's version register did not say 8.
    Version(u32),
    /// No control path has a running interface.
    Dark,
    /// The control path drives more than one interface, or compresses, or its interface
    /// feeds no DisplayPort controller.
    Shape(usize),
    /// Not exactly one source pipe reads a buffer for it: so many do.
    Pipes(u32),
    /// The DisplayPort controller's counts are no mode, or not the interface's.
    Timing,
    /// The buffer is not an uncompressed one of four bytes a pixel.
    Format(u32),
    /// The pipe does not show the whole buffer over the whole mixer.
    Geometry,
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Version(v) => write!(f, "version {v:#x} is not 8"),
            Self::Dark => f.write_str("firmware left no display running"),
            Self::Shape(c) => write!(f, "control path {c} is not one plain DisplayPort output"),
            Self::Pipes(n) => write!(f, "{n} source pipes read for it"),
            Self::Timing => f.write_str("the DisplayPort controller's counts are no mode"),
            Self::Format(v) => write!(f, "source format {v:#x}"),
            Self::Geometry => f.write_str("the buffer is scaled or placed"),
        }
    }
}

impl Pipeline {
    /// Its source pipe.
    #[must_use]
    pub fn pipe(&self) -> &'static Pipe {
        &regs::PIPES[self.pipe % regs::PIPES.len()]
    }

    /// Its interface.
    #[must_use]
    pub fn interface(&self) -> &'static Interface {
        &regs::INTERFACES[self.interface % regs::INTERFACES.len()]
    }

    /// Its control path's registers.
    #[must_use]
    pub fn ctl_base(&self) -> u32 {
        regs::ctl(self.ctl % regs::CTLS)
    }

    /// The DisplayPort controller its interface feeds, if it is one's (chapter 01 §3.1).
    #[must_use]
    pub fn displayport(&self) -> Option<usize> {
        match self.interface {
            0 | 3 => Some(0),
            4 | 8 => Some(1),
            6 | 7 => Some(2),
            5 => Some(3),
            _ => None,
        }
    }
}

/// The one set bit of `v`, if it has exactly one, below `limit`.
fn only(v: u32, limit: usize) -> Option<usize> {
    let n = v.trailing_zeros() as usize;
    (v.count_ones() == 1 && n < limit).then_some(n)
}

/// The mode DisplayPort controller `dp` announces, if `interface` runs it.
fn timing(io: &dyn Io, dp: usize, interface: &Interface) -> Option<Timing> {
    let r = |at| io.read(regs::DISPLAYPORT[dp % regs::DISPLAYPORT.len()] + at);
    let halves = |v: u32| (v & 0xFFFF, v >> 16);
    let (htotal, vtotal) = halves(r(regs::DP_TOTAL_HOR_VER));
    let (hbefore, vbefore) = halves(r(regs::DP_START_HOR_VER_FROM_SYNC));
    let (hdisplay, vdisplay) = halves(r(regs::DP_ACTIVE_HOR_VER));
    let (hpulse, vpulse) = halves(r(regs::DP_HSYNC_VSYNC_WIDTH_POLARITY));
    let (hsync, vsync) = (hpulse & 0x7FFF, vpulse & 0x7FFF);
    // The pulse, the back porch, the picture and the front porch make the total.
    let hfront = htotal.checked_sub(hdisplay)?.checked_sub(hbefore)?;
    let vfront = vtotal.checked_sub(vdisplay)?.checked_sub(vbefore)?;
    if hdisplay == 0
        || vdisplay == 0
        || hsync == 0
        || vsync == 0
        || hsync > hbefore
        || vsync > vbefore
    {
        return None;
    }
    // The interface counts the same frame, in clocks of one pixel or of two.
    let line = io.read(interface.base + regs::INTF_HSYNC_CTL) >> 16;
    let frame = io.read(interface.base + regs::INTF_VSYNC_PERIOD_F0);
    if (line != htotal && line * 2 != htotal)
        || u64::from(frame) != u64::from(line) * u64::from(vtotal)
    {
        return None;
    }
    let n = |v: u32| u16::try_from(v).ok();
    Some(Timing {
        hdisplay: n(hdisplay)?,
        hsync_start: n(hdisplay + hfront)?,
        hsync_end: n(hdisplay + hfront + hsync)?,
        htotal: n(htotal)?,
        vdisplay: n(vdisplay)?,
        vsync_start: n(vdisplay + vfront)?,
        vsync_end: n(vdisplay + vfront + vsync)?,
        vtotal: n(vtotal)?,
        hsync_low: hpulse & 0x8000 != 0,
        vsync_low: vpulse & 0x8000 != 0,
    })
}

/// The pipeline firmware left running.
///
/// # Errors
///
/// Why there is none the driver can go on with.
pub fn adopt(io: &dyn Io) -> Result<Pipeline, Refusal> {
    let version = io.read(regs::MDSS_HW_VERSION);
    if version >> 28 != 8 {
        return Err(Refusal::Version(version));
    }
    // The first control path whose interface runs.
    let (ctl, interface) = (0..regs::CTLS)
        .find_map(|c| {
            let active = io.read(regs::ctl(c) + regs::CTL_INTF_ACTIVE);
            if active == 0 || active == u32::MAX {
                return None;
            }
            let i = only(active, regs::INTERFACES.len());
            let runs = i.is_some_and(|i| {
                io.read(regs::INTERFACES[i].base + regs::INTF_TIMING_ENGINE_EN) & 1 != 0
            });
            // One that drives two interfaces is found, and refused below.
            (runs || i.is_none()).then_some((c, i))
        })
        .ok_or(Refusal::Dark)?;
    let base = regs::ctl(ctl);
    let (Some(interface), 0) = (interface, io.read(base + regs::CTL_DSC_ACTIVE)) else {
        return Err(Refusal::Shape(ctl));
    };
    // The pipes that read for it. (Firmware names no mixer in the control path's list of
    // those, and the driver needs none.)
    let fetching = io.read(base + regs::CTL_FETCH_PIPE_ACTIVE);
    let Some(pipe) = regs::PIPES.iter().position(|p| p.fetch == fetching) else {
        return Err(Refusal::Pipes(fetching.count_ones()));
    };
    let mut p = Pipeline {
        ctl,
        pipe,
        interface,
        timing: Timing::default(),
        shown: Shown { addr: 0, stride: 0 },
    };
    let dp = p.displayport().ok_or(Refusal::Shape(ctl))?;
    p.timing = timing(io, dp, &regs::INTERFACES[interface]).ok_or(Refusal::Timing)?;
    let r = |at| io.read(regs::PIPES[pipe].base + at);
    let format = r(regs::SSPP_SRC_FORMAT);
    if format & !regs::FORMAT_FOURTH != regs::FORMAT_BGRX
        || r(regs::SSPP_SRC_UNPACK_PATTERN) != regs::UNPACK_BGRX
        // Not mirrored. (A compressed buffer's format differs.)
        || r(regs::SSPP_SRC_OP_MODE) & 3 != 0
    {
        return Err(Refusal::Format(format));
    }
    let size = u32::from(p.timing.vdisplay) << 16 | u32::from(p.timing.hdisplay);
    if r(regs::SSPP_SRC_SIZE) != size
        || r(regs::SSPP_OUT_SIZE) != size
        || r(regs::SSPP_SRC_XY) != 0
        || r(regs::SSPP_OUT_XY) != 0
    {
        return Err(Refusal::Geometry);
    }
    let stride = u16::try_from(r(regs::SSPP_SRC_YSTRIDE0) & 0xFFFF).unwrap_or(0);
    if u32::from(stride) < u32::from(p.timing.hdisplay) * 4 {
        return Err(Refusal::Geometry);
    }
    p.shown = Shown {
        addr: r(regs::SSPP_SRC0_ADDR),
        stride,
    };
    Ok(p)
}
