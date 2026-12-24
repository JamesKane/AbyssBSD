// SPDX-License-Identifier: MIT
// Copyright (c) 2006-2024 Intel Corporation
// Copyright (c) 2026 The AbyssBSD Project
//! The packets that go to an HDMI monitor in the blanking (CTA-861 info
//! frames, `intel_hdmi.c`), as the transcoder's registers take them.

/// The bits that send each kind.
pub const PICTURE: u32 = 1 << 12;
pub const VENDOR: u32 = 1 << 8;
/// Of every kind there is.
pub const ALL: u32 = 1 << 28 | 1 << 20 | 1 << 16 | PICTURE | VENDOR | 1 << 4 | 1;

/// The shape of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Unknown,
    /// 4 to 3.
    Classic,
    /// 16 to 9.
    Wide,
}

/// A packet: a header of three bytes, one the hardware fills in, a checksum
/// and the contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet([u8; 32]);

impl Packet {
    fn new(kind: u8, version: u8, contents: &[u8]) -> Self {
        const HEADER: usize = 5;
        let mut b = [0; 32];
        let room = &mut b[HEADER..];
        let len = contents.len().min(room.len());
        room[..len].copy_from_slice(&contents[..len]);
        b[0] = kind;
        b[1] = version;
        b[2] = u8::try_from(len).unwrap_or(0);
        b[4] = b.iter().fold(0u8, |sum, x| sum.wrapping_sub(*x));
        Self(b)
    }

    /// What the picture is (`drm_hdmi_avi_infoframe_from_display_mode`):
    /// CTA-861's code of its mode, 0 for one that has none.
    #[must_use]
    pub fn picture(code: u8, shape: Shape, limited: bool) -> Self {
        const RGB_WITH_SHAPE_UNDERSCANNED: u8 = 1 << 4 | 2;
        const FILLS_IT: u8 = 8;
        let shape = match shape {
            Shape::Unknown => 0,
            Shape::Classic => 1,
            Shape::Wide => 2,
        };
        let range = if limited { 1 } else { 2 };
        let mut c = [0; 13];
        c[0] = RGB_WITH_SHAPE_UNDERSCANNED;
        c[1] = shape << 4 | FILLS_IT;
        c[2] = range << 2;
        c[3] = code;
        Self::new(0x82, 2, &c)
    }

    /// The modes with 2160 lines that HDMI 1.4 named itself, by its code.
    #[must_use]
    pub fn vendor(code: u8) -> Self {
        /// HDMI's own number, lowest byte first; and "a code follows".
        const HDMI: [u8; 4] = [0x03, 0x0c, 0x00, 1 << 5];
        let [a, b, c, d] = HDMI;
        Self::new(0x81, 1, &[a, b, c, d, code])
    }

    /// The registers' words.
    pub(crate) fn words(&self) -> [u32; 8] {
        let mut out = [0; 8];
        for (word, bytes) in out.iter_mut().zip(self.0.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_add_up() {
        for p in [
            Packet::picture(16, Shape::Wide, true),
            Packet::picture(0, Shape::Unknown, false),
            Packet::vendor(1),
        ] {
            assert_eq!(p.0.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0);
        }
        let p = Packet::picture(16, Shape::Wide, true).0;
        assert_eq!(p[..4], [0x82, 2, 13, 0]);
        assert_eq!(p[5..10], [0x12, 0x28, 0x04, 16, 0]);
        let v = Packet::vendor(3).0;
        assert_eq!(v[..4], [0x81, 1, 5, 0]);
        assert_eq!(v[5..11], [3, 0xc, 0, 0x20, 3, 0]);
    }
}
