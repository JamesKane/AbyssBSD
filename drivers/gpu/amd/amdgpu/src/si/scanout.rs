// SPDX-License-Identifier: MIT
// Copyright 2015 Advanced Micro Devices, Inc.
// Copyright 2014 Advanced Micro Devices, Inc.
// Copyright (c) 2026 The AbyssBSD Project
//! The surface a display controller shows (`dce_v6_0.c`): the one the
//! firmware left is taken over, and others are shown in its place. Clocks,
//! timing and the link are [`super::modeset`]'s.

use super::display::{self, Silent};
use super::memory_hub::Map;
use super::survey::DISPLAY_OFFSETS;
use crate::regs::Window;

/// Dword indices in the first controller; the others are at
/// [`DISPLAY_OFFSETS`] from these.
mod reg {
    pub(super) const ENABLE: u32 = 0x1a00;
    pub(super) const CONTROL: u32 = 0x1a01;
    /// `GRPH_LUT_10BIT_BYPASS`.
    pub(super) const PAST_TABLE: u32 = 0x1a02;
    pub(super) const SWAP: u32 = 0x1a03;
    pub(super) const ADDRESS: u32 = 0x1a04;
    pub(super) const PITCH: u32 = 0x1a06;
    pub(super) const ADDRESS_HIGH: u32 = 0x1a07;
    pub(super) const OFFSET_X: u32 = 0x1a09;
    pub(super) const OFFSET_Y: u32 = 0x1a0a;
    pub(super) const X_START: u32 = 0x1a0b;
    pub(super) const Y_START: u32 = 0x1a0c;
    pub(super) const X_END: u32 = 0x1a0d;
    pub(super) const Y_END: u32 = 0x1a0e;
    pub(super) const UPDATE: u32 = 0x1a11;
    pub(super) const FLIP_CONTROL: u32 = 0x1a12;
    pub(super) const DESKTOP_HEIGHT: u32 = 0x1ac1;
    pub(super) const VIEWPORT_START: u32 = 0x1b5c;
    pub(super) const VIEWPORT_SIZE: u32 = 0x1b5d;
    /// `MASTER_UPDATE_MODE`: when in the blank a new surface is taken.
    pub(super) const UPDATE_MODE: u32 = 0x1bbe;
    /// `D1VGA_CONTROL` to `D6VGA_CONTROL`, which are not at the offsets.
    pub(super) const VGA_CONTROL: [u32; 6] = [0xcc, 0xce, 0xf8, 0xf9, 0xfa, 0xfb];
}

/// Everything [`adopt`] reads of a controller, for the log.
const READ: [u32; 16] = [
    reg::ENABLE,
    reg::CONTROL,
    reg::SWAP,
    reg::ADDRESS,
    reg::ADDRESS_HIGH,
    reg::PITCH,
    reg::OFFSET_X,
    reg::OFFSET_Y,
    reg::X_START,
    reg::Y_START,
    reg::X_END,
    reg::Y_END,
    reg::UPDATE,
    reg::FLIP_CONTROL,
    reg::VIEWPORT_START,
    reg::VIEWPORT_SIZE,
];

const ENABLED: u32 = 1;
const VGA_ENABLED: u32 = 1;
/// `GRPH_CONTROL`: the pixel's depth and format, the way its rows are laid
/// out, and whether its address is translated.
const DEPTH: u32 = 0x3;
const DEPTH_32: u32 = 2;
const FORMAT: u32 = 0x700;
const ARRAY_MODE: u32 = 0x00f0_0000;
const ARRAY_LINEAR_ALIGNED: u32 = 1 << 20;
const TRANSLATED: u32 = 1 << 16;
/// `GRPH_SWAP_CNTL`: bytes swapped or colours crossed.
const SWAPPED: u32 = 0xff3;
/// `GRPH_UPDATE`: a new address waits for the vertical blank.
const PENDING: u32 = 1 << 2;
const PITCH: u32 = 0x7fff;
/// An address is a multiple of 256 bytes, in 40 bits.
const ADDRESS_LOW: u32 = 0xffff_ff00;
const ADDRESS_HIGH: u32 = 0xff;

/// The picture the firmware left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adopted {
    /// The controller showing it.
    pub controller: usize,
    /// Where it starts in video memory.
    pub offset: u64,
    pub width: u32,
    pub height: u32,
    pub pitch_pixels: u32,
    /// `GRPH_CONTROL` as it was, which [`Scanout::restore`] puts back.
    control: u32,
}

/// Why the picture is left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAdoptable {
    /// The GPU does not answer.
    Silent,
    /// No controller is on, or more than one (a bit for each).
    Controllers(u32),
    /// The controller shows VGA memory, or no surface.
    NoSurface,
    /// Not rows of 32-bit pixels, blue first: the control and swap registers.
    Format(u32, u32),
    /// It does not start at the surface's corner, is scaled, or its lines are
    /// shorter than the picture.
    Shape,
    /// The surface is not wholly in video memory.
    Address(u64),
}

impl From<Silent> for NotAdoptable {
    fn from(_: Silent) -> Self {
        Self::Silent
    }
}

fn read(registers: &dyn Window, controller: usize, register: u32) -> u32 {
    registers.read32((register + DISPLAY_OFFSETS[controller]) as usize * 4)
}

/// The registers of controller `controller` that describe its surface, as
/// (dword index, value). Reads only.
pub fn describe(
    registers: &dyn Window,
    controller: usize,
) -> impl Iterator<Item = (u32, u32)> + '_ {
    let offset = DISPLAY_OFFSETS[controller % DISPLAY_OFFSETS.len()];
    READ.into_iter()
        .map(move |r| r + offset)
        .chain([reg::VGA_CONTROL[controller % reg::VGA_CONTROL.len()]])
        .map(|r| (r, registers.read32(r as usize * 4)))
}

/// How the display's reads of memory compete with the engines': the line
/// buffer's split, the two priority marks, and the watermarks' selection and
/// values (`dce_v6_0_program_watermarks`), then the buffers it was given.
/// They stay as the firmware set them, for the clocks it set.
const COMPETING: [u32; 5] = [0x1ac3, 0x1ac6, 0x1ac7, 0x1b32, 0x1b33];
const BUFFERS_GIVEN: u32 = 0x328;

/// Those registers of controller `controller`, as (dword index, value).
/// Reads only.
pub fn competing(
    registers: &dyn Window,
    controller: usize,
) -> impl Iterator<Item = (u32, u32)> + '_ {
    let pipe = controller % DISPLAY_OFFSETS.len();
    let given = (0..).step_by(8).nth(pipe).map(|at| BUFFERS_GIVEN + at);
    COMPETING
        .into_iter()
        .map(move |r| r + DISPLAY_OFFSETS[pipe])
        .chain(given)
        .map(|r| (r, registers.read32(r as usize * 4)))
}

/// What the one controller that is on shows, if it can be taken over. Reads
/// only.
///
/// # Errors
///
/// [`NotAdoptable`].
pub fn adopt(registers: &dyn Window, map: &Map) -> Result<Adopted, NotAdoptable> {
    let on = display::controllers(registers)?;
    if on.count_ones() != 1 {
        return Err(NotAdoptable::Controllers(on));
    }
    let controller = on.trailing_zeros() as usize;
    if describe(registers, controller).any(|(_, value)| value == u32::MAX) {
        return Err(NotAdoptable::Silent);
    }
    let get = |register| read(registers, controller, register);
    let vga = registers.read32(reg::VGA_CONTROL[controller] as usize * 4);
    if get(reg::ENABLE) & ENABLED == 0 || vga & VGA_ENABLED != 0 {
        return Err(NotAdoptable::NoSurface);
    }
    let (control, swap) = (get(reg::CONTROL), get(reg::SWAP));
    let rows = control & ARRAY_MODE <= ARRAY_LINEAR_ALIGNED;
    if control & DEPTH != DEPTH_32
        || control & (FORMAT | TRANSLATED) != 0
        || !rows
        || swap & SWAPPED != 0
    {
        return Err(NotAdoptable::Format(control, swap));
    }
    let size = get(reg::VIEWPORT_SIZE);
    let (width, height) = (size >> 16, size & 0xffff);
    let pitch = get(reg::PITCH) & PITCH;
    let corner = [
        reg::OFFSET_X,
        reg::OFFSET_Y,
        reg::X_START,
        reg::Y_START,
        reg::VIEWPORT_START,
    ];
    if corner.into_iter().any(|r| get(r) != 0)
        || width == 0
        || height == 0
        || (get(reg::X_END), get(reg::Y_END)) != (width, height)
        || pitch < width
    {
        return Err(NotAdoptable::Shape);
    }
    let address = u64::from(get(reg::ADDRESS_HIGH) & ADDRESS_HIGH) << 32
        | u64::from(get(reg::ADDRESS) & ADDRESS_LOW);
    let bytes = u64::from(pitch) * u64::from(height) * 4;
    let offset = address
        .checked_sub(map.vram)
        .filter(|offset| offset + bytes <= map.vram_bytes)
        .ok_or(NotAdoptable::Address(address))?;
    Ok(Adopted {
        controller,
        offset,
        width,
        height,
        pitch_pixels: pitch,
        control,
    })
}

/// How a surface's pixels are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Row after row.
    Rows,
    /// In tiles, as the program that drew it said when it shared it.
    Tiles(Tiling),
}

/// A tiled layout this display can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tiling(u32);

impl Tiling {
    const ONE_LEVEL: u64 = 2;
    const TWO_LEVEL: u64 = 4;

    /// From a buffer's tiling flags (`AMDGPU_TILING_*`), as the interface
    /// carries them. `Ok(None)` for rows.
    ///
    /// # Errors
    ///
    /// The array mode, if it is none the reference shows.
    pub fn from_flags(flags: u64) -> Result<Option<Self>, u64> {
        // Each field: where it is in the flags, its mask there, and where it
        // goes in `GRPH_CONTROL`.
        const PIPES: (u32, u64, u32) = (4, 0x1f, 24);
        const TWO_LEVEL_FIELDS: [(u32, u64, u32); 5] = [
            (9, 0x7, 13),  // where a tile is split
            (15, 0x3, 6),  // a bank's width
            (17, 0x3, 11), // and height
            (19, 0x3, 18), // the big tile's aspect
            (21, 0x3, 2),  // the number of banks
        ];
        #[allow(clippy::cast_possible_truncation, reason = "at most five bits")]
        let field = |(from, mask, to): (u32, u64, u32)| ((flags >> from & mask) as u32) << to;
        let mode = flags & 0xf;
        match mode {
            0 | 1 => Ok(None),
            Self::ONE_LEVEL => Ok(Some(Self(2 << 20 | field(PIPES)))),
            Self::TWO_LEVEL => Ok(Some(Self(
                TWO_LEVEL_FIELDS
                    .into_iter()
                    .fold(4 << 20 | field(PIPES), |word, f| word | field(f)),
            ))),
            other => Err(other),
        }
    }
}

/// Why a surface is not shown. Nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowError {
    /// It does not start at a multiple of 256 bytes.
    Alignment,
    /// Its lines are shorter than the picture, or too long.
    Pitch,
    /// It is not wholly in video memory.
    Outside,
}

/// The controller taken over.
#[derive(Clone, Copy, Debug)]
pub struct Scanout {
    adopted: Adopted,
    map: Map,
}

impl Scanout {
    #[must_use]
    pub fn new(adopted: Adopted, map: Map) -> Self {
        Self { adopted, map }
    }

    #[must_use]
    pub fn adopted(&self) -> &Adopted {
        &self.adopted
    }

    #[must_use]
    pub fn map(&self) -> &Map {
        &self.map
    }

    /// Whether a surface could be shown as a picture of `size`. Nothing is
    /// read or written.
    ///
    /// # Errors
    ///
    /// [`ShowError`].
    pub fn check(
        &self,
        offset: u64,
        pitch_pixels: u32,
        (width, height): (u32, u32),
    ) -> Result<(), ShowError> {
        if !offset.is_multiple_of(256) {
            return Err(ShowError::Alignment);
        }
        if !(width..=PITCH).contains(&pitch_pixels) {
            return Err(ShowError::Pitch);
        }
        let bytes = u64::from(pitch_pixels) * u64::from(height) * 4;
        if offset
            .checked_add(bytes)
            .is_none_or(|end| end > self.map.vram_bytes)
        {
            return Err(ShowError::Outside);
        }
        Ok(())
    }

    /// Shows the surface at byte `offset` of video memory, a picture of
    /// `size`, which is the running mode's, from the next vertical blank.
    ///
    /// # Errors
    ///
    /// [`ShowError`].
    pub fn show(
        &self,
        registers: &dyn Window,
        offset: u64,
        pitch_pixels: u32,
        size: (u32, u32),
        layout: Layout,
    ) -> Result<(), ShowError> {
        self.check(offset, pitch_pixels, size)?;
        let control = match layout {
            // As the firmware had them, which this display has shown.
            Layout::Rows => self.adopted.control,
            Layout::Tiles(Tiling(bits)) => DEPTH_32 | bits,
        };
        self.write(registers, offset, pitch_pixels, control);
        Ok(())
    }

    /// Shows the firmware's picture again. Register writes only, with no wait
    /// and no lock, so a panic can use it.
    pub fn restore(&self, registers: &dyn Window) {
        let a = &self.adopted;
        self.write(registers, a.offset, a.pitch_pixels, a.control);
    }

    /// Has the controller show pictures of `width` by `height`, for a mode
    /// that is being set (`dce_v6_0_crtc_do_set_base`), whatever it was left
    /// as: the firmware's setting of it does not outlive a reset.
    pub fn resize(&self, registers: &dyn Window, (width, height): (u32, u32)) {
        let base = DISPLAY_OFFSETS[self.adopted.controller];
        let vga = reg::VGA_CONTROL[self.adopted.controller] as usize * 4;
        registers.write32(vga, registers.read32(vga) & !VGA_ENABLED);
        for (register, value) in [
            (reg::SWAP, 0),
            (reg::PAST_TABLE, 0),
            (reg::OFFSET_X, 0),
            (reg::OFFSET_Y, 0),
            (reg::X_START, 0),
            (reg::Y_START, 0),
            (reg::X_END, width),
            (reg::Y_END, height),
            (reg::ENABLE, ENABLED),
            (reg::DESKTOP_HEIGHT, height),
            (reg::VIEWPORT_START, 0),
            // An even number of lines.
            (reg::VIEWPORT_SIZE, width << 16 | (height + 1) & !1),
            // Anywhere in the blank.
            (reg::UPDATE_MODE, 0),
        ] {
            registers.write32((register + base) as usize * 4, value);
        }
    }

    /// The reference's order (`dce_v6_0_page_flip`): the low half of the
    /// address is last, then a read so that the writes have arrived.
    fn write(&self, registers: &dyn Window, offset: u64, pitch: u32, control: u32) {
        let base = DISPLAY_OFFSETS[self.adopted.controller];
        let put = |register: u32, value| registers.write32((register + base) as usize * 4, value);
        let address = self.map.vram + offset;
        // At the vertical blank, not at the next line.
        put(reg::FLIP_CONTROL, 0);
        if read(registers, self.adopted.controller, reg::CONTROL) != control {
            put(reg::CONTROL, control);
        }
        put(reg::PITCH, pitch);
        #[allow(clippy::cast_possible_truncation, reason = "the halves of an address")]
        {
            put(reg::ADDRESS_HIGH, (address >> 32) as u32);
            put(reg::ADDRESS, address as u32);
        }
        read(registers, self.adopted.controller, reg::ADDRESS);
    }

    /// Whether the last surface asked for is not shown yet.
    #[must_use]
    pub fn pending(&self, registers: &dyn Window) -> bool {
        read(registers, self.adopted.controller, reg::UPDATE) & PENDING != 0
    }
}

#[cfg(test)]
mod tests {
    use core::cell::RefCell;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    use super::*;

    struct Model {
        registers: RefCell<BTreeMap<u32, u32>>,
        writes: RefCell<Vec<(u32, u32)>>,
    }

    impl Window for Model {
        fn read32(&self, offset: usize) -> u32 {
            let r = u32::try_from(offset / 4).unwrap();
            *self.registers.borrow().get(&r).unwrap_or(&0)
        }
        fn write32(&self, offset: usize, value: u32) {
            let r = u32::try_from(offset / 4).unwrap();
            self.registers.borrow_mut().insert(r, value);
            self.writes.borrow_mut().push((r, value));
        }
    }

    const SIXTH: u32 = DISPLAY_OFFSETS[5];
    const VRAM: u64 = 0xf4_0000_0000;
    const MAC: (u32, u32) = (2560, 1440);
    /// Rows, with fields for tiles left set.
    const MAC_CONTROL: u32 = 0x0a10_800a;

    fn map() -> Map {
        Map::new(VRAM, 6 << 30).unwrap()
    }

    /// The Mac's picture: 2560 by 1440 on controller 5, 0x180000 into video
    /// memory, as the machine's registers read on 2026-12-24.
    fn mac() -> Model {
        let registers = BTreeMap::from([
            (0x1b9c + SIXTH, 0x1021_3001),
            (reg::ENABLE + SIXTH, 1),
            (reg::CONTROL + SIXTH, MAC_CONTROL),
            (reg::ADDRESS + SIXTH, 0x0018_0000),
            (reg::ADDRESS_HIGH + SIXTH, 0xf4),
            (reg::PITCH + SIXTH, 2560),
            (reg::X_END + SIXTH, 2560),
            (reg::Y_END + SIXTH, 1440),
            (reg::VIEWPORT_SIZE + SIXTH, 2560 << 16 | 1440),
        ]);
        Model {
            registers: RefCell::new(registers),
            writes: RefCell::default(),
        }
    }

    fn with(register: u32, value: u32) -> Model {
        let m = mac();
        m.registers.borrow_mut().insert(register, value);
        m
    }

    #[test]
    fn the_firmwares_picture_is_adopted_by_reading() {
        let m = mac();
        let a = adopt(&m, &map()).unwrap();
        assert_eq!(
            (a.controller, a.offset, a.width, a.height, a.pitch_pixels),
            (5, 0x18_0000, 2560, 1440, 2560)
        );
        assert!(m.writes.borrow().is_empty());
    }

    #[test]
    fn what_cannot_be_put_back_or_shown_is_left_alone() {
        let refused = |r, v| adopt(&with(r, v), &map()).unwrap_err();
        assert_eq!(refused(0x1b9c, 1), NotAdoptable::Controllers(0b10_0001));
        assert_eq!(refused(0x1b9c + SIXTH, 0), NotAdoptable::Controllers(0));
        assert_eq!(refused(reg::ENABLE + SIXTH, 0), NotAdoptable::NoSurface);
        assert_eq!(refused(0xfb, 1), NotAdoptable::NoSurface);
        assert_eq!(refused(reg::PITCH + SIXTH, u32::MAX), NotAdoptable::Silent);
        for control in [1, 0x102, 4 << 20 | 2, 1 << 16 | 2] {
            assert_eq!(
                refused(reg::CONTROL + SIXTH, control),
                NotAdoptable::Format(control, 0)
            );
        }
        assert_eq!(
            refused(reg::SWAP + SIXTH, 0x220),
            NotAdoptable::Format(MAC_CONTROL, 0x220)
        );
        for (r, v) in [
            (reg::PITCH, 2559),
            (reg::X_START, 4),
            (reg::VIEWPORT_START, 2),
            (reg::Y_END, 1080),
            (reg::VIEWPORT_SIZE, 0),
        ] {
            assert_eq!(refused(r + SIXTH, v), NotAdoptable::Shape, "{r:x}");
        }
        assert_eq!(
            refused(reg::ADDRESS_HIGH + SIXTH, 0),
            NotAdoptable::Address(0x18_0000)
        );
        // One that starts in video memory and runs past its end.
        let end = with(reg::ADDRESS_HIGH + SIXTH, 0xf5);
        end.registers
            .borrow_mut()
            .insert(reg::ADDRESS + SIXTH, 0x7ff0_0000);
        assert!(matches!(adopt(&end, &map()), Err(NotAdoptable::Address(_))));
    }

    #[test]
    fn a_frame_is_shown_in_the_references_order_and_the_first_put_back() {
        let m = mac();
        let s = Scanout::new(adopt(&m, &map()).unwrap(), map());
        s.show(&m, 0x100_0000, 2560, MAC, Layout::Rows).unwrap();
        assert_eq!(
            m.writes.take(),
            [
                (reg::FLIP_CONTROL + SIXTH, 0),
                (reg::PITCH + SIXTH, 2560),
                (reg::ADDRESS_HIGH + SIXTH, 0xf4),
                (reg::ADDRESS + SIXTH, 0x0100_0000),
            ]
        );
        let tiles = Tiling::from_flags(4 | 12 << 4).unwrap().unwrap();
        s.show(&m, 0x200_0000, 2624, MAC, Layout::Tiles(tiles))
            .unwrap();
        assert_eq!(
            read(&m, 5, reg::CONTROL),
            12 << 24 | 4 << 20 | DEPTH_32,
            "tiles"
        );
        s.restore(&m);
        assert_eq!(adopt(&m, &map()).unwrap(), *s.adopted());
        assert!(!s.pending(&m));
        m.registers.borrow_mut().insert(reg::UPDATE + SIXTH, 4);
        assert!(s.pending(&m));
    }

    #[test]
    fn a_smaller_picture_has_its_own_shape() {
        let m = mac();
        let s = Scanout::new(adopt(&m, &map()).unwrap(), map());
        s.resize(&m, (1920, 1080));
        s.show(&m, 0x100_0000, 1920, (1920, 1080), Layout::Rows)
            .unwrap();
        let a = adopt(&m, &map()).unwrap();
        assert_eq!((a.width, a.height, a.pitch_pixels), (1920, 1080, 1920));
        assert_eq!(read(&m, 5, reg::DESKTOP_HEIGHT), 1080);
        s.resize(&m, MAC);
        s.restore(&m);
        assert_eq!(adopt(&m, &map()).unwrap(), *s.adopted());
    }

    #[test]
    fn a_controller_that_was_reset_shows_as_the_firmware_had_it() {
        let m = mac();
        let s = Scanout::new(adopt(&m, &map()).unwrap(), map());
        m.registers.borrow_mut().clear();
        for left in [0xfb, reg::PAST_TABLE + SIXTH, reg::UPDATE_MODE + SIXTH] {
            m.registers.borrow_mut().insert(left, 1);
        }
        s.resize(&m, MAC);
        s.restore(&m);
        assert_eq!(read(&m, 5, reg::PAST_TABLE), 0);
        assert_eq!(read(&m, 5, reg::UPDATE_MODE), 0);
        // The mode's setting turns it on.
        (m.registers.borrow_mut()).insert(0x1b9c + SIXTH, 0x1021_3001);
        assert_eq!(adopt(&m, &map()).unwrap(), *s.adopted());
    }

    #[test]
    fn a_frame_that_does_not_fit_writes_nothing() {
        let m = mac();
        let s = Scanout::new(adopt(&m, &map()).unwrap(), map());
        let show = |offset, pitch| s.show(&m, offset, pitch, MAC, Layout::Rows);
        assert_eq!(show(0x80, 2560), Err(ShowError::Alignment));
        assert_eq!(show(0, 2559), Err(ShowError::Pitch));
        assert_eq!(show(0, 0x8000), Err(ShowError::Pitch));
        assert_eq!(show((6 << 30) - 4096, 2560), Err(ShowError::Outside));
        assert_eq!(show(u64::MAX - 255, 2560), Err(ShowError::Outside));
        assert!(m.writes.borrow().is_empty());
    }

    #[test]
    fn tiling_flags_go_where_the_controller_wants_them() {
        assert_eq!(Tiling::from_flags(0), Ok(None));
        assert_eq!(Tiling::from_flags(1), Ok(None));
        assert_eq!(Tiling::from_flags(3), Err(3));
        // One level: only the pipes matter.
        assert_eq!(
            Tiling::from_flags(2 | 10 << 4 | 7 << 9 | 3 << 21),
            Ok(Some(Tiling(2 << 20 | 10 << 24)))
        );
        // Two levels, every field with a value of its own.
        let flags = 4 | 12 << 4 | 5 << 9 | 1 << 15 | 2 << 17 | 1 << 19 | 3 << 21;
        assert_eq!(
            Tiling::from_flags(flags),
            Ok(Some(Tiling(
                4 << 20 | 12 << 24 | 5 << 13 | 1 << 6 | 2 << 11 | 1 << 18 | 3 << 2
            )))
        );
    }
}
