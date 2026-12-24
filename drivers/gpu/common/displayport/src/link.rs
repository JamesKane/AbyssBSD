// SPDX-License-Identifier: BSD-2-Clause
//! Choosing a link rate and lane count (clean-room specification
//! `sky1-dp-tx` 02 §2.5.1).

use crate::dpcd::{Caps, Rate};

/// What the link is limited to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_rate: Rate,
    pub max_lanes: u8,
}

impl Limits {
    /// The lesser of what the sink, the board and the PHY give.
    #[must_use]
    pub fn of(caps: &Caps, board_rate: Rate, board_lanes: u8, phy_lanes: u8) -> Self {
        Self {
            max_rate: caps.max_rate.min(board_rate),
            max_lanes: caps.max_lanes.min(board_lanes).min(phy_lanes),
        }
    }
}

/// A choice of rate and lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub rate: Rate,
    pub lanes: u8,
}

/// Whether `pixel_khz` at `bpp_x2` (twice the bits per pixel) fits in the
/// link, with `margin_pct` percent to spare.
fn fits(pixel_khz: u32, bpp_x2: u32, l: Link, margin_pct: u64) -> bool {
    // Payload bit rate per lane after 8b/10b: symbol clock times 8.
    let cap = u64::from(l.rate.khz()) * u64::from(l.lanes) * 8 * 2;
    u64::from(pixel_khz) * u64::from(bpp_x2) * 100 <= cap * (100 - margin_pct)
}

/// Rate and lanes for a mode (section 2.5.1 steps 2 and 4): the first
/// rate whose capacity at the most lanes leaves 5 % spare (the maximum
/// rate if none), then the fewest lanes that carry it at that rate.
/// `None` if even the limits do not carry the mode.
#[must_use]
pub fn pick_link(pixel_khz: u32, bpp_x2: u32, lim: Limits) -> Option<Link> {
    let top = Link {
        rate: lim.max_rate,
        lanes: lim.max_lanes,
    };
    if !fits(pixel_khz, bpp_x2, top, 0) {
        return None;
    }
    let rate = Rate::ALL
        .into_iter()
        .filter(|r| *r <= lim.max_rate)
        .find(|r| {
            fits(
                pixel_khz,
                bpp_x2,
                Link {
                    rate: *r,
                    lanes: lim.max_lanes,
                },
                5,
            )
        })
        .unwrap_or(lim.max_rate);
    let lanes = [1u8, 2, 4]
        .into_iter()
        .filter(|n| *n <= lim.max_lanes)
        .find(|n| fits(pixel_khz, bpp_x2, Link { rate, lanes: *n }, 0))
        .unwrap_or(lim.max_lanes);
    Some(Link { rate, lanes })
}

/// The deepest RGB colour (section 2.5.1 step 1) the link can carry: start
/// at what the sink has, within what the user allows, and step down by two
/// to six bits per component.
#[must_use]
pub fn pick_rgb_bpc(pixel_khz: u32, sink_bpc: u32, max_bpc: u32, lim: Limits) -> Option<u32> {
    let top = Link {
        rate: lim.max_rate,
        lanes: lim.max_lanes,
    };
    let mut bpc = sink_bpc.min(max_bpc);
    while bpc >= 6 {
        // 3 components, doubled for the half-bit unit.
        if fits(pixel_khz, 6 * bpc, top, 0) {
            return Some(bpc);
        }
        bpc -= 2;
    }
    None
}
