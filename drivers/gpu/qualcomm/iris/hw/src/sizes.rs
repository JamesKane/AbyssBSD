// SPDX-License-Identifier: BSD-2-Clause
//! How large the buffers of a decoder session are: those the firmware works in, which the
//! host gives it and never reads (02 §4), the pictures it writes (03 §2.2) and the stream
//! buffers it reads (03 §2.3). Arithmetic only.
//!
//! The firmware trusts these sizes: a buffer smaller than it expects is written past its end,
//! into whatever the SMMU maps next or into a fault.

/// What a session decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Vp9,
}

impl Codec {
    /// The number the firmware knows the decoder by (02 §3.3).
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::H264 => 1,
            Self::Hevc => 3,
            Self::Vp9 => 5,
        }
    }

    /// What the stream's width and height are rounded up to for the firmware.
    #[must_use]
    pub const fn block(self) -> u32 {
        match self {
            Self::Hevc => 32,
            Self::H264 | Self::Vp9 => 16,
        }
    }

    /// How many reference pictures the host assumes before the firmware says.
    #[must_use]
    pub const fn assumed_pictures(self) -> u32 {
        match self {
            Self::Vp9 => 9,
            Self::H264 | Self::Hevc => 4,
        }
    }
}

/// The engines that work side by side in the SC8280XP's codec.
pub const PIPE_COUNT: u32 = 4;
const PIPES: u64 = PIPE_COUNT as u64;

/// `x` rounded up to a multiple of `n`.
const fn up(x: u64, n: u64) -> u64 {
    x.div_ceil(n) * n
}

/// The same for a width or a height, which is far from the type's end.
const fn up32(x: u32, n: u32) -> u32 {
    x.div_ceil(n).saturating_mul(n)
}

/// `x`, or `most` if that is less.
const fn least(x: u64, most: u64) -> u64 {
    if x > most { most } else { x }
}

/// A term of the line buffer: each is rounded up to 256 before it is multiplied.
const fn r(x: u64) -> u64 {
    up(x, 256)
}

/// A stream's width and height as the firmware is told them: rounded up to the codec's
/// block.
#[must_use]
pub const fn coded(codec: Codec, width: u32, height: u32) -> (u32, u32) {
    let b = codec.block();
    (width.div_ceil(b) * b, height.div_ceil(b) * b)
}

/// The buffer that lasts as long as the session.
#[must_use]
pub const fn persist(codec: Codec) -> u64 {
    match codec {
        Codec::H264 => 0x0007_9A00,
        Codec::Hevc => 0x0006_1100,
        Codec::Vp9 => 0x008D_6F00,
    }
}

/// The buffer the stream is unpacked into, for a coded width and height.
#[must_use]
pub const fn bin(codec: Codec, w: u32, h: u32) -> u64 {
    let (w, h) = (w as u64, h as u64);
    let y = up(w, 16) * up(h, 16);
    // Never less than a 1280x736 picture's.
    let y = if y < 942_080 { 942_080 } else { y };
    let s = y * 3 / 2;
    match codec {
        Codec::H264 => up(s / 4, 256) * 4 + up(s * 3 / 4, 256) * 4,
        Codec::Hevc => up(s * 2 / 4, 256) * 4 * 2,
        Codec::Vp9 => (up(s / 2 * 2 / 4, 256) + up(s * 3 / 2 * 2 / 4, 256)) * 4,
    }
}

/// The buffer of motion vectors of `pictures` reference pictures; VP9 has none.
#[must_use]
pub const fn comv(codec: Codec, w: u32, h: u32, pictures: u32) -> Option<u64> {
    let (mw, mh) = ((w as u64).div_ceil(16), (h as u64).div_ceil(16));
    let n = pictures as u64;
    match codec {
        Codec::H264 => {
            let hh = (mh + 1) >> 1;
            let z = up(up(up(mw * 4, 16) * hh, 64) * 2, 512);
            let c = up(up(up(mw * 128, 16) * hh, 64) * 2, 512);
            Some((c + z + 512) * n + 512)
        }
        Codec::Hevc => Some(up((mw * mh) << 8, 512) * n + 512),
        Codec::Vp9 => None,
    }
}

/// The buffer of what is not motion vectors; VP9 has none.
#[must_use]
pub const fn non_comv(codec: Codec, w: u32, h: u32) -> Option<u64> {
    let (w, h) = (w as u64, h as u64);
    match codec {
        Codec::H264 => {
            let s = least(up(h, 32).div_ceil(16) * 48, 1800);
            let bse = s * 128;
            let vpp = least(s * 512, 0x10_0000);
            Some(up(up(bse, 256) + up(vpp, 256) + 65536, 256))
        }
        Codec::Hevc => {
            let k = (up(w, 64) / 16) * (up(h, 64) / 16);
            let n = least(up(k * 32, 256), 3601);
            let bse = 2 * n * 64;
            let vpp = least(2 * up(n, 4) * 256, 0x10_0000);
            Some(up(
                up(bse, 256) + up(vpp, 256) + 56320 + up(4 * k, 256) + 65536 + 4096,
                256,
            ))
        }
        Codec::Vp9 => None,
    }
}

/// The share of the line buffer that is for writing pictures out.
const fn output_lines(w: u64, h: u64) -> u64 {
    let t = up(up(w, 32) / 32 * 256, 256) + 7936;
    let least = 32 * up(h, 8);
    let t = if t < least { least } else { t };
    let u = up(up(h, 8) / 2 * 64, 32);
    2 * t + 2 * u
}

/// The quantiser's share of the line buffer.
const fn quantiser(w: u64, h: u64) -> u64 {
    w.div_ceil(64) * h.div_ceil(64) * 128
}

/// The buffer of what one line of blocks hands to the next.
#[must_use]
pub const fn line(codec: Codec, w: u32, h: u32) -> u64 {
    let (w, h) = (w as u64, h as u64);
    let qp = r(quantiser(w, h));
    let out = output_lines(w, h);
    match codec {
        Codec::H264 => {
            let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
            let sum = r(640 * up(w, 16) * 3)
                + r(64 * mw)
                + r(64 * mh) * PIPES
                + r(16 * mw)
                + r(16 * mh) * PIPES
                + r(384 * mw)
                + r(mw * 128)
                + r(up(h, 16) * 32) * 2
                + qp;
            up(up(sum, 256) + out, 256)
        }
        Codec::Hevc => {
            let sum = r(640 * (up(w, 64) + 8) * 2)
                + r(64 * (up(w, 64) / 16))
                + r(64 * (up(h, 64) / 16)) * PIPES
                + r(128 * ((w + 15) >> 4))
                + r(((h + 63) / 8) * 16) * PIPES
                + r(384 * (up(w, 16) / 16))
                + r(((w + 63) >> 6) * 128)
                + r(((h + 63) >> 6) * 128) * PIPES
                + r(up(h, 16) * 32) * 4
                + qp;
            up(sum + out, 256)
        }
        Codec::Vp9 => {
            let w64 = up(up(w, 8), 64);
            let sum = r((w64 + 8) * 20)
                + r((up(w, 64) + 8) * 20)
                + r(((h + 15) >> 4) * 64) * PIPES
                + r(((w + 15) >> 4) * 64)
                + r(((h + 15) >> 4) * 16) * PIPES
                + r((w64 >> 6) * 176)
                + r((w64 >> 6) * 512 + 256)
                + r(up(up(h, 8) / 2 * 64, 32)) * 2
                + qp;
            sum + out + 4096
        }
    }
}

/// How the pictures a session writes are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// 8 bits, two planes.
    Nv12,
    /// 8 bits, compressed (UBWC).
    Nv12Compressed,
    /// 10 bits in 16, two planes.
    P010,
    /// 10 bits, packed and compressed (UBWC).
    Tp10Compressed,
}

impl Picture {
    /// The number the firmware knows the format by (02 §3.3).
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::Nv12 => 1,
            Self::Nv12Compressed => 2,
            Self::P010 => 3,
            Self::Tp10Compressed => 4,
        }
    }

    /// The compressed format of the same depth: what reference pictures are kept in.
    #[must_use]
    pub const fn reference(self) -> Self {
        match self {
            Self::Nv12 | Self::Nv12Compressed => Self::Nv12Compressed,
            Self::P010 | Self::Tp10Compressed => Self::Tp10Compressed,
        }
    }

    /// The width and height a picture of `w` by `h` has in this format's buffers.
    #[must_use]
    pub const fn rounded(self, w: u32, h: u32) -> (u32, u32) {
        match self {
            Self::Nv12 | Self::Nv12Compressed | Self::P010 => (up32(w, 128), up32(h, 32)),
            Self::Tp10Compressed => (up32(w, 192), up32(h, 16)),
        }
    }

    /// The bytes of a buffer for a picture of `w` by `h`.
    #[must_use]
    pub const fn bytes(self, w: u32, h: u32) -> u64 {
        let (fw, fh) = self.rounded(w, h);
        let (fw, fh) = (fw as u64, fh as u64);
        match self {
            Self::Nv12 => up(
                up(fw, 128) * up(fh, 32) + up(fw, 128) * up((fh + 1) >> 1, 16),
                4096,
            ),
            Self::P010 => up(
                up(2 * fw, 256) * up(fh, 32) + up(2 * fw, 256) * up((fh + 1) >> 1, 16),
                4096,
            ),
            Self::Nv12Compressed => {
                let ym = up(up(fw.div_ceil(32), 64) * up(fh.div_ceil(8), 16), 4096);
                let y = up(up(fw, 128) * up(fh, 32), 4096);
                let cm = up(
                    up((fw / 2).div_ceil(16), 64) * up((fh / 2).div_ceil(8), 16),
                    4096,
                );
                let c = up(up(fw, 128) * up(fh / 2, 32), 4096);
                let extra = up(fw, 128) * 48;
                let extra = if extra < 16384 { 16384 } else { extra };
                up(ym + y + cm + c + extra, 4096)
            }
            Self::Tp10Compressed => {
                let ym = up(up(fw.div_ceil(48), 64) * up(fh.div_ceil(4), 16), 4096);
                let y = up(up(fw * 4 / 3, 256) * up(fh, 16), 4096);
                let cm = up(
                    up(((fw + 1) >> 1).div_ceil(24), 64) * up(((fh + 1) >> 1).div_ceil(4), 16),
                    4096,
                );
                let c = up(up(fw * 4 / 3, 256) * up((fh + 1) >> 1, 16), 4096);
                up(ym + y + cm + c, 4096)
            }
        }
    }

    /// For the two-plane formats, the stride and the lines of the first plane, which the
    /// firmware is told; the second plane has the same stride and half the lines.
    #[must_use]
    pub const fn stride_lines(self, w: u32, h: u32) -> Option<(u32, u32)> {
        match self {
            Self::Nv12 | Self::P010 => Some((up32(w, 128), up32(h, 32))),
            Self::Nv12Compressed | Self::Tp10Compressed => None,
        }
    }
}

/// The bytes of a buffer of compressed stream, which does not follow the picture's size.
#[must_use]
pub const fn stream(codec: Codec, w: u32, h: u32) -> u64 {
    let blocks = (w as u64).div_ceil(16) * (h as u64).div_ceil(16);
    if blocks > 36864 {
        13_271_040
    } else {
        match codec {
            Codec::H264 | Codec::Hevc => 7_077_888,
            Codec::Vp9 => 14_155_776,
        }
    }
}

/// Which of the two ways of working the firmware is told to use: one stage for small
/// pictures, two for the others.
#[must_use]
pub const fn stages(w: u32, h: u32) -> u32 {
    let blocks = (w as u64).div_ceil(16) * (h as u64).div_ceil(16);
    if blocks < 3600 && w < 1280 && h < 1280 {
        1
    } else {
        2
    }
}
