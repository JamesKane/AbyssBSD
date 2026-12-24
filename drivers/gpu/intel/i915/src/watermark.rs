// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Watermarks: how the display's one buffer is shared out, and how full each
//! plane keeps its share (`skl_watermark.c`).
//!
//! The planes read memory through a buffer of [`BLOCKS`] blocks. Each has a
//! part of it, and eight watermarks, one for each depth of sleep memory may be
//! in: with the mark for a level met, memory may take that level's latency
//! to answer and the plane still does not run dry. Wrong values flicker or
//! black out under load, so all of this is a function of plain numbers.

use alloc::vec::Vec;
use core::ops::Range;

use crate::{Registers, Write, mailbox};

/// The buffer's size, in blocks of 512 bytes.
pub const BLOCKS: u32 = 892;
const BLOCK_BYTES: u64 = 512;
/// The levels of a plane.
pub const LEVELS: usize = 8;
/// The most lines a watermark can say.
const MAX_LINES: u32 = 31;
/// How long memory may be blocked while its voltage and clock change, in
/// microseconds, on this generation.
const CLOCK_CHANGE_US: u32 = 30;

/// How a surface is laid out in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tiling {
    Linear,
    X,
    /// Y tiles, compressed or not.
    Y {
        compressed: bool,
    },
}

impl Tiling {
    /// All there are, by [`Tiling::index`].
    pub const ALL: [Self; 4] = [
        Self::Linear,
        Self::X,
        Self::Y { compressed: false },
        Self::Y { compressed: true },
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Linear => 0,
            Self::X => 1,
            Self::Y { compressed } => 2 + compressed as usize,
        }
    }
}

/// What a plane reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    pub width: u32,
    pub height: u32,
    pub bytes_per_pixel: u32,
    pub tiling: Tiling,
}

/// The timing a pipe runs at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub pixel_khz: u32,
    pub htotal: u32,
    /// Lines of vertical blanking.
    pub vblank: u32,
}

/// Memory's latency at each level, in microseconds; 0 for a level that is not
/// to be used.
pub type Latency = [u32; LEVELS];

/// Asks the power controller for the latencies. `large_dimms`: a memory
/// module is of 16 Gbit chips, or that is not known.
///
/// # Errors
///
/// The mailbox's.
pub fn latency(
    w: &(impl Registers + Write),
    pause_us: &dyn Fn(u32),
    large_dimms: bool,
) -> Result<Latency, mailbox::Error> {
    const READ_LATENCY_US: u32 = 2;
    let mut us = [0; LEVELS];
    for half in 0..2 {
        let v = mailbox::read(w, mailbox::MEMORY_LATENCY, half, pause_us)?;
        for (n, byte) in v.to_le_bytes().into_iter().enumerate() {
            us[half as usize * 4 + n] = u32::from(byte);
        }
    }
    // A level with no latency ends the list.
    let used = (1..LEVELS).find(|&n| us[n] == 0).unwrap_or(LEVELS);
    us[used..].fill(0);
    // The controller's numbers are without the time of the read itself,
    // which shows by the first being zero.
    if us[0] == 0 {
        for v in &mut us[..used] {
            *v += READ_LATENCY_US;
        }
    }
    us[0] += u32::from(large_dimms);
    Ok(us)
}

/// Whether a memory module is of 16 Gbit chips, from the memory controller's
/// description of its two channels; `true` if they describe none.
#[must_use]
pub fn large_dimms(channels: [u32; 2]) -> bool {
    let mut any = false;
    for module in channels.into_iter().flat_map(|c| [c & 0xffff, c >> 16]) {
        let gigabits = (module & 0x3f) * 8;
        if gigabits == 0 {
            continue;
        }
        any = true;
        let ranks = ((module >> 10) & 1) + 1;
        let width = 8 << ((module >> 8) & 3);
        if gigabits / (ranks * 64 / width).max(1) == 16 {
            return true;
        }
    }
    !any
}

/// One watermark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    pub enabled: bool,
    pub blocks: u32,
    pub lines: u32,
}

impl Level {
    /// Its register's value.
    #[must_use]
    pub const fn register(self) -> u32 {
        (self.enabled as u32) << 31 | self.lines << 14 | self.blocks
    }
}

/// A plane's share and its watermarks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub blocks: Range<u32>,
    pub levels: [Level; LEVELS],
}

impl Share {
    /// The register that gives the share: its first and last block.
    #[must_use]
    pub const fn register(&self) -> u32 {
        if self.blocks.start >= self.blocks.end {
            0
        } else {
            (self.blocks.end - 1) << 16 | self.blocks.start
        }
    }
}

/// A pipe's shares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shares {
    /// One for each plane asked for, in order; an empty one for `None`.
    pub planes: Vec<Share>,
    pub cursor: Share,
    /// Whether the planes ride out a change of memory's clock.
    pub memory_clock_may_change: bool,
}

/// 16.16 fixed point.
const ONE: u64 = 1 << 16;

/// A level before the buffer is shared out: what it needs, or `None` where
/// it cannot be used.
#[derive(Clone, Copy, Debug, Default)]
struct Wanted {
    blocks: u32,
    lines: u32,
    /// Blocks the plane's share must have.
    needs: Option<u32>,
}

/// `skl_wm_latency`: the latency to plan for.
fn planned(us: u32, tiling: Tiling) -> u32 {
    match (us, tiling) {
        (0, _) => 0,
        // The memory bandwidth workaround.
        (us, Tiling::X) => us + 15,
        (us, _) => us,
    }
}

/// `skl_compute_wm_levels` for generation 9.
fn wanted(load: &Load, timing: &Timing, latency: &Latency) -> [Wanted; LEVELS] {
    // Four lines of a tile, twice over for the memory bandwidth workaround.
    const Y_LINES: u64 = 8;
    let rate = u64::from(timing.pixel_khz);
    let htotal = u64::from(timing.htotal.max(1));
    let cpp = u64::from(load.bytes_per_pixel);
    let line_bytes = u64::from(load.width) * cpp;
    let y_tiled = matches!(load.tiling, Tiling::Y { .. });
    let line_blocks = match load.tiling {
        Tiling::Y { .. } => ((line_bytes * Y_LINES).div_ceil(BLOCK_BYTES) * ONE).div_ceil(Y_LINES),
        Tiling::X => line_bytes.div_ceil(BLOCK_BYTES) * ONE,
        Tiling::Linear => (line_bytes.div_ceil(BLOCK_BYTES) + 1) * ONE,
    }
    .max(1);
    let y_minimum = Y_LINES * line_blocks;
    let line_us = (htotal * 1000).div_ceil(rate.max(1));

    let mut out = [Wanted::default(); LEVELS];
    let mut below = 0;
    for (n, (out, us)) in out.iter_mut().zip(latency).enumerate() {
        let us = u64::from(planned(*us, load.tiling));
        if us == 0 {
            continue;
        }
        // What the plane reads in that time; and whole lines of it.
        let read = (us * rate * cpp * ONE).div_ceil(1000 * BLOCK_BYTES);
        let lines_read = (us * rate).div_ceil(htotal * 1000) * line_blocks;
        let chosen = if y_tiled {
            lines_read.max(y_minimum)
        } else if cpp * htotal < BLOCK_BYTES && line_bytes < BLOCK_BYTES {
            lines_read
        } else if us >= line_us {
            read.min(lines_read)
        } else {
            read
        };
        let mut blocks = chosen.div_ceil(ONE) + 1;
        let mut lines = chosen.div_ceil(line_blocks);
        if n == 0 {
            if load.tiling == (Tiling::Y { compressed: true }) {
                blocks += y_minimum.div_ceil(ONE);
            }
            // Level 0 ignores lines.
            lines = 0;
        } else {
            blocks = blocks.max(line_blocks.div_ceil(ONE));
            if y_tiled {
                blocks += y_minimum.div_ceil(ONE);
                lines += Y_LINES;
            } else {
                blocks += 1;
            }
            blocks = blocks.max(below);
        }
        below = blocks;
        let (Ok(blocks), Ok(lines)) = (u32::try_from(blocks), u32::try_from(lines)) else {
            continue;
        };
        *out = Wanted {
            blocks,
            lines,
            needs: (lines <= MAX_LINES).then_some(blocks + 1),
        };
    }
    out
}

/// The part of the buffer each pipe gets: by the width of its picture,
/// `None` for a pipe that is off (`skl_crtc_allocate_ddb`).
#[must_use]
pub fn split<const N: usize>(widths: [Option<u32>; N]) -> [Range<u32>; N] {
    let total: u32 = widths.iter().flatten().sum();
    let mut before = 0;
    widths.map(|w| {
        let Some(w) = w.filter(|_| total > 0) else {
            return 0..0;
        };
        let start = BLOCKS * before / total;
        before += w;
        start..BLOCKS * before / total
    })
}

/// Shares a pipe's `part` of the buffer among its planes and its cursor.
/// `alone`: no other pipe is on. `None` when it is not enough, or the
/// vertical blanking is too short to fill it.
#[must_use]
pub fn share(
    part: Range<u32>,
    alone: bool,
    timing: &Timing,
    latency: &Latency,
    planes: &[Option<Load>],
    cursor: Option<Load>,
) -> Option<Shares> {
    let level_wanted = |l: &Option<Load>| l.as_ref().map(|l| wanted(l, timing, latency));
    let plans: Vec<_> = planes.iter().map(level_wanted).collect();

    // The cursor's share is fixed by the largest cursor there may be, so it
    // stays as it is when the cursor changes.
    let largest = Load {
        width: 256,
        height: 256,
        bytes_per_pixel: 4,
        tiling: Tiling::Linear,
    };
    let cursor_needs = wanted(&largest, timing, latency)
        .iter()
        .map_while(|w| w.needs)
        .last()
        .unwrap_or(0);
    let cursor_blocks = cursor_needs.max(if alone { 32 } else { 8 });
    let size = part.end.checked_sub(part.start)?;
    let mut left = size.checked_sub(cursor_blocks)?;
    let cursor_share = part.end - cursor_blocks..part.end;
    let cursor_plan = level_wanted(&cursor);

    // Levels whose refill does not fit in the vertical blanking are off.
    // The first is without latency here.
    let usable = (0..LEVELS).rev().find(|&n| {
        let lines = (u64::from(latency[n]) * u64::from(timing.pixel_khz))
            .div_ceil(1000 * u64::from(timing.htotal.max(1)));
        let lines = if n == 0 { 0 } else { lines };
        latency[n] != 0 && lines < u64::from(timing.vblank)
    })?;

    // The deepest level all planes can have, and the rest by data rate.
    let (deepest, needed) = (0..LEVELS).rev().find_map(|n| {
        if let Some(c) = &cursor_plan {
            c[n].needs.filter(|b| *b <= cursor_blocks)?;
        }
        let mut sum = 0;
        for p in plans.iter().flatten() {
            sum += p[n].needs?;
        }
        (sum <= left).then_some((n, sum))
    })?;
    left -= needed;
    let rate = |l: &Load| u64::from(l.width) * u64::from(l.height) * u64::from(l.bytes_per_pixel);
    let mut rates: u64 = planes.iter().flatten().map(rate).sum();
    let mut start = part.start;
    let mut out = Vec::new();
    for (load, plan) in planes.iter().zip(&plans) {
        let (Some(load), Some(plan)) = (load, plan) else {
            out.push(Share::default());
            continue;
        };
        let extra = (u64::from(left) * rate(load)).div_ceil(rates.max(1));
        let extra = u32::try_from(extra).unwrap_or(left).min(left);
        left -= extra;
        rates -= rate(load);
        let end = start + plan[deepest].needs? + extra;
        out.push(Share {
            blocks: start..end,
            levels: levels(plan, end - start, usable),
        });
        start = end;
    }
    let cursor_levels =
        cursor_plan.map_or_else(Default::default, |p| levels(&p, cursor_blocks, usable));

    // Memory's clock may change if the deepest level all have is deep enough.
    let deepest_of = |l: &[Level; LEVELS]| l.iter().rposition(|l| l.enabled);
    let on = planes
        .iter()
        .zip(&out)
        .filter_map(|(l, s)| Some((l.as_ref()?.tiling, deepest_of(&s.levels)?)))
        .chain(cursor.and_then(|c| Some((c.tiling, deepest_of(&cursor_levels)?))));
    let on: Vec<_> = on.collect();
    let common = on.iter().map(|(_, n)| *n).min();
    let memory_clock_may_change = common.is_none_or(|n| {
        on.iter()
            .all(|(tiling, _)| planned(latency[n], *tiling) >= CLOCK_CHANGE_US)
    });
    Some(Shares {
        planes: out,
        cursor: Share {
            blocks: cursor_share,
            levels: cursor_levels,
        },
        memory_clock_may_change,
    })
}

/// The levels that a share of `size` blocks holds, up to `usable`. One that
/// is off repeats the one before it, for the parts of the chip that look
/// regardless.
fn levels(plan: &[Wanted; LEVELS], size: u32, usable: usize) -> [Level; LEVELS] {
    let mut out = [Level::default(); LEVELS];
    for n in 0..LEVELS {
        let enabled = n <= usable && plan[n].needs.is_some_and(|b| b <= size);
        out[n] = if enabled || n == 0 {
            Level {
                enabled,
                blocks: plan[n].blocks,
                lines: plan[n].lines,
            }
        } else {
            Level {
                enabled: false,
                ..out[n - 1]
            }
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    /// What the `OptiPlex` 3060's power controller answers, with the read
    /// time added.
    const LATENCY: Latency = [2, 19, 28, 32, 63, 77, 83, 99];

    const FULL_HD: Timing = Timing {
        pixel_khz: 148_500,
        htotal: 2200,
        vblank: 45,
    };

    const fn load(width: u32, height: u32, tiling: Tiling) -> Load {
        Load {
            width,
            height,
            bytes_per_pixel: 4,
            tiling,
        }
    }

    /// What `drm-kmod` programmed on the `OptiPlex` 3060 for one monitor.
    #[test]
    fn one_full_hd_monitor_as_the_reference() {
        let planes = [Some(load(1920, 1080, Tiling::Linear)), None];
        let s = share(0..BLOCKS, true, &FULL_HD, &LATENCY, &planes, None).unwrap();
        assert_eq!(s.planes[0].blocks, 0..860);
        assert_eq!(s.planes[1], Share::default());
        assert_eq!(s.cursor.blocks, 860..892);
        let l = &s.planes[0].levels;
        assert!(l.iter().all(|l| l.enabled));
        assert_eq!(l.map(|l| l.blocks), [4, 25, 34, 40, 76, 92, 98, 114]);
        assert_eq!(l.map(|l| l.lines), [0, 2, 2, 3, 5, 6, 6, 7]);
        assert!(s.memory_clock_may_change);
        assert_eq!(s.planes[0].register(), 859 << 16);
        assert_eq!(s.planes[1].register(), 0);
        assert_eq!(l[1].register(), 1 << 31 | 2 << 14 | 25);
    }

    #[test]
    fn shares_do_not_overlap_and_hold_their_levels() {
        let four_k = Timing {
            pixel_khz: 594_000,
            htotal: 4400,
            vblank: 90,
        };
        let y = Tiling::Y { compressed: true };
        for (t, w, h) in [(FULL_HD, 1920, 1080), (four_k, 3840, 2160)] {
            for tiling in [Tiling::Linear, Tiling::X, y] {
                for n in 1..=3 {
                    let widths = [Some(w), (n > 1).then_some(w), (n > 2).then_some(1280)];
                    let parts = split(widths);
                    let mut last = 0;
                    for (part, w) in parts.into_iter().zip(widths) {
                        let Some(w) = w else {
                            assert!(part.is_empty());
                            continue;
                        };
                        assert_eq!(part.start, last);
                        last = part.end;
                        let planes = [Some(load(w, h, tiling)), Some(load(640, 480, tiling))];
                        let cursor = Some(load(64, 64, Tiling::Linear));
                        let Some(s) = share(part.clone(), n == 1, &t, &LATENCY, &planes, cursor)
                        else {
                            // Only compressed surfaces on several monitors are too much.
                            assert!(n > 1 && tiling == y, "{tiling:?} {w} {n}");
                            continue;
                        };
                        assert_eq!(s.planes[0].blocks.start, part.start);
                        assert_eq!(s.planes[0].blocks.end, s.planes[1].blocks.start);
                        assert_eq!(s.planes[1].blocks.end, s.cursor.blocks.start);
                        assert_eq!(s.cursor.blocks.end, part.end);
                        for s in s.planes.iter().chain([&s.cursor]) {
                            assert!(s.levels[0].enabled);
                            for l in s.levels.iter().filter(|l| l.enabled) {
                                assert!(l.blocks < s.blocks.end - s.blocks.start);
                            }
                        }
                    }
                    assert_eq!(last, BLOCKS);
                }
            }
        }
    }

    #[test]
    fn too_little_buffer_or_blanking_is_refused() {
        let planes = [Some(load(1920, 1080, Tiling::Linear))];
        let ask = |part, t: &Timing| share(part, true, t, &LATENCY, &planes, None);
        assert_eq!(ask(0..20, &FULL_HD), None);
        assert_eq!(ask(0..34, &FULL_HD), None);
        let none = Timing {
            vblank: 0,
            ..FULL_HD
        };
        assert_eq!(ask(0..BLOCKS, &none), None);
        // Two lines hold 19 microseconds (level 1) less one, not 28.
        let short = Timing {
            vblank: 2,
            ..FULL_HD
        };
        let s = ask(0..BLOCKS, &short).unwrap();
        let on = s.planes[0].levels.map(|l| l.enabled);
        assert_eq!(on.iter().filter(|on| **on).count(), 1);
        assert_eq!(s.planes[0].levels[7].blocks, s.planes[0].levels[0].blocks);
        assert!(!s.memory_clock_may_change);
    }

    #[test]
    fn latencies_from_the_power_controller() {
        let m = Model::default();
        m.answer(mailbox::MEMORY_LATENCY, 0, 0x1e1a_1100);
        m.answer(mailbox::MEMORY_LATENCY, 1, 0x6151_4b3d);
        assert_eq!(latency(&m, &|_| (), false), Ok(LATENCY));
        assert_eq!(latency(&m, &|_| (), true).unwrap()[0], 3);
        // A zero in the middle ends it.
        m.answer(mailbox::MEMORY_LATENCY, 0, 0x1e00_1102);
        assert_eq!(latency(&m, &|_| (), false), Ok([2, 17, 0, 0, 0, 0, 0, 0]));
        m.refuse(mailbox::MEMORY_LATENCY);
        assert!(latency(&m, &|_| (), false).is_err());
    }

    #[test]
    fn modules_of_large_chips() {
        // Nothing known: assumed.
        assert!(large_dimms([0, 0]));
        // 8 GiB, one rank of eight chips: 8 Gbit each.
        assert!(!large_dimms([8, 0]));
        // 16 GiB in one rank of eight, or 8 GiB in one of four.
        assert!(large_dimms([16, 0]));
        assert!(large_dimms([8, (8 | 1 << 8) << 16]));
        // 16 GiB in two ranks.
        assert!(!large_dimms([16 | 1 << 10, 0]));
        assert_eq!(split([None, Some(5), None]), [0..0, 0..892, 0..0]);
    }
}
