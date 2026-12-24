// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! Planes and cursors: the pictures a pipe composes
//! (`skl_universal_plane.c`, `intel_cursor.c`).
//!
//! A plane's registers are held back until its surface address is written,
//! and then taken together at the next vertical blanking. So the address
//! comes last, and is written even when only something else changed.

use crate::display::Pipe;
use crate::regs::{pipe, plane};
use crate::watermark::{Share, Tiling};
use crate::{Registers, Write};

const ENABLE: u32 = 1 << 31;
/// The plane's own colour curve is not used.
const GAMMA_OFF: u32 = 1 << 13;
const ORDER_RGBX: u32 = 1 << 20;
const PREMULTIPLIED_ALPHA: u32 = 2 << 4;

/// The most bytes and pixels from a line to the next.
pub const MAX_PITCH: u32 = 32 << 10;
pub const MAX_PITCH_PIXELS: u32 = 8192;
/// Pitches are in units of this.
pub const PITCH_ALIGN: u32 = 64;
/// Surfaces start at a multiple of this, and Y-tiled ones at one of
/// [`Y_ALIGN`].
pub const SURFACE_ALIGN: u32 = 256 << 10;
pub const Y_ALIGN: u32 = 1 << 20;

/// Bytes to a line of a Y tile.
const Y_TILE: u32 = 128;

/// The colours of a pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// 5, 6 and 5 bits.
    Rgb565,
    /// 8 bits each.
    Rgb888,
    /// 10 bits each.
    Rgb101010,
}

/// A pixel's layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub colour: Colour,
    /// Red in the lowest bits, rather than blue.
    pub red_first: bool,
    /// It has alpha, by which its colours are already multiplied.
    pub alpha: bool,
}

impl Format {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> u32 {
        match self.colour {
            Colour::Rgb565 => 2,
            Colour::Rgb888 | Colour::Rgb101010 => 4,
        }
    }

    const fn control(self) -> u32 {
        let colour = match self.colour {
            Colour::Rgb101010 => 2 << 24,
            Colour::Rgb888 => 4 << 24,
            Colour::Rgb565 => 14 << 24,
        };
        colour
            | if self.red_first { ORDER_RGBX } else { 0 }
            | if self.alpha { PREMULTIPLIED_ALPHA } else { 0 }
    }
}

/// A part of a surface in the global address space, and where it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture {
    pub format: Format,
    pub tiling: Tiling,
    /// The address of the surface's first byte, aligned as its tiling asks.
    pub address: u32,
    pub pitch: u32,
    /// The first pixel shown.
    pub from: (u32, u32),
    /// Of a compressed surface, the bytes from its address to the plane that
    /// tells what is compressed, whole pages, and that plane's pitch.
    pub aux: (u32, u32),
    pub width: u32,
    pub height: u32,
    /// Where it goes in the pipe's picture.
    pub x: u32,
    pub y: u32,
    /// Through the pipe's matrix, as [`crate::modeset::Setup::limited`] says.
    pub limited: bool,
}

impl Picture {
    /// The surface register, and the pixels from there to the first shown.
    fn start(&self) -> (u32, u32) {
        let (x, y) = self.from;
        if self.tiling != Tiling::Linear {
            // The hardware counts pixels as far as a surface may go.
            return (self.address, y << 16 | x);
        }
        let offset = y * self.pitch + x * self.format.bytes_per_pixel();
        let down = offset / SURFACE_ALIGN * SURFACE_ALIGN;
        let rest = offset - down;
        let pitch = self.pitch.max(1);
        let x = rest % pitch / self.format.bytes_per_pixel();
        (self.address + down, (rest / pitch) << 16 | x)
    }

    /// Bits of the control register, and what the pitch is counted in.
    const fn layout(&self) -> (u32, u32) {
        const DECOMPRESS: u32 = 1 << 15;
        match self.tiling {
            Tiling::Linear => (0, PITCH_ALIGN),
            Tiling::X => (1 << 10, 512),
            Tiling::Y { compressed: false } => (4 << 10, Y_TILE),
            Tiling::Y { compressed: true } => (DECOMPRESS | (4 << 10), Y_TILE),
        }
    }
}

const fn at(pipe: Pipe, index: u8, register: u32) -> u32 {
    register + pipe.offset() + index as u32 * plane::STRIDE_PLANE
}

fn write_share(w: &impl Write, share: &Share, marks: u32, transition: u32, blocks: u32) {
    for (n, l) in (0u32..).zip(&share.levels) {
        w.write(marks + n * 4, l.register());
    }
    // Not to be used on this generation.
    w.write(transition, 0);
    w.write(blocks, share.register());
}

/// Shows `picture` on plane `index` of `pipe` from the next vertical blanking.
pub fn show(w: &impl Write, pipe: Pipe, index: u8, picture: &Picture, share: &Share) {
    let at = |register| at(pipe, index, register);
    let (surface, offset) = picture.start();
    let (tiled, unit) = picture.layout();
    w.write(at(plane::STRIDE), picture.pitch / unit);
    w.write(at(plane::POS), picture.y << 16 | picture.x);
    w.write(
        at(plane::SIZE),
        (picture.height - 1) << 16 | (picture.width - 1),
    );
    write_share(
        w,
        share,
        at(plane::WM),
        at(plane::WM_TRANS),
        at(plane::BUF_CFG),
    );
    for register in [plane::KEY_VALUE, plane::KEY_MASK, plane::KEY_MAX] {
        w.write(at(register), 0);
    }
    let (aux, aux_offset) = if picture.tiling == (Tiling::Y { compressed: true }) {
        (picture.aux.0 | (picture.aux.1 / Y_TILE), offset)
    } else {
        (0, 0)
    };
    w.write(at(plane::AUX_DISTANCE), aux);
    w.write(at(plane::AUX_OFFSET), aux_offset);
    w.write(at(plane::OFFSET), offset);
    let matrix = if picture.limited { 1 << 23 } else { 0 };
    // On a plane that was off, this takes effect by itself.
    w.write(
        at(plane::CTL),
        ENABLE | GAMMA_OFF | matrix | tiled | picture.format.control(),
    );
    w.write(at(plane::SURF), surface);
}

/// Takes plane `index` of `pipe` off, and its part of the buffer from it.
pub fn hide(w: &impl Write, pipe: Pipe, index: u8) {
    let at = |register| at(pipe, index, register);
    write_share(
        w,
        &Share::default(),
        at(plane::WM),
        at(plane::WM_TRANS),
        at(plane::BUF_CFG),
    );
    w.write(at(plane::CTL), 0);
    w.write(at(plane::SURF), 0);
}

/// A cursor: a square, or the top of one, of pixels with alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Its address in the global address space, a page's.
    pub address: u32,
    pub size: CursorSize,
    pub height: u32,
    /// Its corner, which may be outside the picture.
    pub x: i32,
    pub y: i32,
    /// As [`Picture::limited`].
    pub limited: bool,
}

/// The widths a cursor may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorSize {
    Px64,
    Px128,
    Px256,
}

impl CursorSize {
    #[must_use]
    pub const fn from_width(width: u32) -> Option<Self> {
        match width {
            64 => Some(Self::Px64),
            128 => Some(Self::Px128),
            256 => Some(Self::Px256),
            _ => None,
        }
    }

    #[must_use]
    pub const fn width(self) -> u32 {
        match self {
            Self::Px64 => 64,
            Self::Px128 => 128,
            Self::Px256 => 256,
        }
    }

    const fn control(self) -> u32 {
        match self {
            Self::Px64 => 0x27,
            Self::Px128 => 0x22,
            Self::Px256 => 0x23,
        }
    }
}

/// Sign and magnitude, 15 bits of it.
fn coordinate(v: i32) -> u32 {
    u32::from(v < 0) << 15 | v.unsigned_abs().min(0x7fff)
}

/// Shows `cursor` on `pipe`.
pub fn show_cursor(w: &impl Write, pipe: Pipe, cursor: &Cursor, share: &Share) {
    let at = |register| register + pipe.offset();
    write_share(
        w,
        share,
        at(pipe::CURSOR_WM),
        at(pipe::CURSOR_WM_TRANS),
        at(pipe::CURSOR_BUF_CFG),
    );
    let part = if cursor.height == cursor.size.width() {
        0
    } else {
        ENABLE | (cursor.height - 1)
    };
    w.write(at(pipe::CURSOR_PART), part);
    let matrix = if cursor.limited { 1 << 24 } else { 0 };
    w.write(at(pipe::CURSOR_CTL), matrix | cursor.size.control());
    w.write(
        at(pipe::CURSOR_POS),
        coordinate(cursor.y) << 16 | coordinate(cursor.x),
    );
    w.write(at(pipe::CURSOR_BASE), cursor.address);
}

/// Takes `pipe`'s cursor off. It keeps its part of the buffer.
pub fn hide_cursor(w: &impl Write, pipe: Pipe, share: &Share) {
    let at = |register| register + pipe.offset();
    let off = Share {
        blocks: share.blocks.clone(),
        ..Share::default()
    };
    write_share(
        w,
        &off,
        at(pipe::CURSOR_WM),
        at(pipe::CURSOR_WM_TRANS),
        at(pipe::CURSOR_BUF_CFG),
    );
    w.write(at(pipe::CURSOR_PART), 0);
    w.write(at(pipe::CURSOR_CTL), 0);
    w.write(at(pipe::CURSOR_POS), 0);
    w.write(at(pipe::CURSOR_BASE), 0);
}

/// The frames `pipe` has begun, counted at the start of vertical blanking.
#[must_use]
pub fn frames(r: &impl Registers, pipe: Pipe) -> Option<u32> {
    r.read(pipe::FRAME_COUNT + pipe.offset())
}

/// Has `pipe` sum up each frame it composes, or no more
/// (`intel_pipe_crc.c`). It costs nothing to leave on.
pub fn checksums(w: &impl Write, pipe: Pipe, on: bool) {
    // Of the composed picture, as it goes to the port.
    const COMPOSED: u32 = 4 << 28;
    let control = if on { ENABLE | COMPOSED } else { 0 };
    w.write(pipe::CHECKSUM_CTL + pipe.offset(), control);
}

/// The checksum of the last whole frame, and the count of frames when it was
/// read: equal pictures have equal ones. `None` when frames go by faster than
/// it can be read, or the GPU is gone.
pub fn checksum(r: &impl Registers, pipe: Pipe) -> Option<(u32, [u32; 5])> {
    (0..4).find_map(|_| {
        let before = frames(r, pipe)?;
        let mut sum = [0; 5];
        for (at, s) in (pipe::CHECKSUM + pipe.offset()..).step_by(4).zip(&mut sum) {
            *s = r.read(at)?;
        }
        (frames(r, pipe)? == before).then_some((before, sum))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display;
    use crate::model::Model;

    const RGB: Format = Format {
        colour: Colour::Rgb888,
        red_first: false,
        alpha: false,
    };
    const PICTURE: Picture = Picture {
        format: RGB,
        tiling: Tiling::Linear,
        address: 0x100_0000,
        pitch: 7680,
        from: (0, 0),
        aux: (0, 0),
        width: 1920,
        height: 1080,
        x: 0,
        y: 0,
        limited: false,
    };

    #[test]
    fn a_shown_plane_reads_back_and_is_armed_last() {
        let m = Model::from_capture(include_str!(
            "../../../../../tests/corpus/opt3060/abyssbsd/i915-registers.txt"
        ));
        let share = Share {
            blocks: 0..860,
            ..Share::default()
        };
        show(&m, Pipe::A, 0, &PICTURE, &share);
        let log = m.take_log();
        assert_eq!(log.last(), Some(&(0x7_019c, 0x100_0000)));
        assert_eq!(log[log.len() - 2], (0x7_0180, 0x8400_2000));
        let state = display::read(&m).unwrap();
        let p = state.active[0].planes[0];
        assert_eq!((p.width, p.height, p.pitch), (1920, 1080, 7680));
        assert_eq!((p.surface, p.buffer), (0x100_0000, (0, 860)));
        hide(&m, Pipe::A, 0);
        assert_eq!(m.take_log().last(), Some(&(0x7_019c, 0)));
        assert!(display::read(&m).unwrap().active[0].planes.is_empty());
    }

    #[test]
    fn a_part_of_a_surface() {
        // Line 100 and pixel 10, which is past the first 256 KiB.
        let p = Picture {
            from: (10, 100),
            ..PICTURE
        };
        let (surface, offset) = p.start();
        assert_eq!(surface, 0x100_0000 + 2 * SURFACE_ALIGN);
        let (y, x) = (offset >> 16, offset & 0xffff);
        assert_eq!(2 * SURFACE_ALIGN + y * 7680 + x * 4, 100 * 7680 + 40);
    }

    #[test]
    fn tiles() {
        let m = Model::default();
        let mut p = Picture {
            tiling: Tiling::X,
            from: (3, 500),
            aux: (0x7f_8000, 256),
            ..PICTURE
        };
        let share = Share::default();
        let control = |p: &Picture| {
            show(&m, Pipe::A, 0, p, &share);
            let get = |r| m.get(r);
            assert_eq!(get(plane::SURF), 0x100_0000);
            assert_eq!(get(plane::OFFSET), 500 << 16 | 3);
            let aux = (get(plane::AUX_DISTANCE), get(plane::AUX_OFFSET));
            (get(plane::CTL) & 0x9c00, get(plane::STRIDE), aux)
        };
        assert_eq!(control(&p), (0x400, 15, (0, 0)));
        p.tiling = Tiling::Y { compressed: false };
        assert_eq!(control(&p), (0x1000, 60, (0, 0)));
        p.tiling = Tiling::Y { compressed: true };
        assert_eq!(control(&p), (0x9000, 60, (0x7f_8002, 500 << 16 | 3)));
        for (n, t) in Tiling::ALL.into_iter().enumerate() {
            assert_eq!(t.index(), n);
        }
    }

    #[test]
    fn a_checksum_is_of_one_frame() {
        let m = Model::default();
        checksums(&m, Pipe::B, true);
        assert_eq!(m.get(0x6_1050), 0xc000_0000);
        for n in 0..5 {
            m.set(0x6_1060 + n * 4, 10 + n);
        }
        m.set(0x7_1040, 77);
        assert_eq!(checksum(&m, Pipe::B), Some((77, [10, 11, 12, 13, 14])));
    }

    #[test]
    fn formats() {
        let f = |colour, red_first, alpha| {
            Format {
                colour,
                red_first,
                alpha,
            }
            .control()
        };
        assert_eq!(f(Colour::Rgb888, true, true), 0x0410_0020);
        assert_eq!(f(Colour::Rgb101010, false, false), 0x0200_0000);
        assert_eq!(f(Colour::Rgb565, false, false), 0x0e00_0000);
    }

    #[test]
    fn cursors() {
        let m = Model::default();
        let share = Share {
            blocks: 860..892,
            ..Share::default()
        };
        let mut c = Cursor {
            address: 0x20_0000,
            size: CursorSize::Px64,
            height: 64,
            x: -5,
            y: 7,
            limited: false,
        };
        show_cursor(&m, Pipe::B, &c, &share);
        assert_eq!(m.get(0x7_1080), 0x27);
        assert_eq!(m.get(0x7_1088), 7 << 16 | 1 << 15 | 5);
        assert_eq!(m.get(0x7_10a0), 0);
        assert_eq!(m.get(0x7_117c), 891 << 16 | 860);
        assert_eq!(m.take_log().last(), Some(&(0x7_1084, 0x20_0000)));
        c.height = 32;
        show_cursor(&m, Pipe::B, &c, &share);
        assert_eq!(m.get(0x7_10a0), 1 << 31 | 31);
        hide_cursor(&m, Pipe::B, &share);
        assert_eq!((m.get(0x7_1080), m.get(0x7_10a0)), (0, 0));
        assert_eq!(m.get(0x7_117c), 891 << 16 | 860);
        assert_eq!(CursorSize::from_width(100), None);
    }
}
