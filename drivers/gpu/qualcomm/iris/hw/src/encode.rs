// SPDX-License-Identifier: BSD-2-Clause
//! An encoder session (02 §6, §7; 03 §2.4): the settings the host sends, and how large the
//! buffers are that the firmware works in. Arithmetic and message building only.
//!
//! The firmware trusts the sizes: a buffer smaller than it expects is written past its end.

use crate::session::{Numbers, One, Port};
use crate::sizes::Codec;

// Properties of an encoder session (02 §6.3 to §6.5).
pub const RAW_RESOLUTION: u32 = 0x0300_0178;
pub const FRAME_RATE: u32 = 0x0300_010C;
pub const SEQ_HEADER_MODE: u32 = 0x0300_0149;
pub const REQUEST_SYNC_FRAME: u32 = 0x0300_0145;
pub const TOTAL_BITRATE: u32 = 0x0300_013B;
pub const RATE_CONTROL: u32 = 0x0300_012A;
pub const TIME_DELTA_RATE_CONTROL: u32 = 0x0300_012B;
pub const MAX_GOP_FRAMES: u32 = 0x0300_0146;
pub const DEBLOCKING_MODE: u32 = 0x0300_0129;
pub const MIN_QP: u32 = 0x0300_012F;
pub const MAX_QP: u32 = 0x0300_0130;
pub const MAX_B_FRAMES: u32 = 0x0300_0147;

/// The number the firmware knows the encoder of a codec by (02 §3.3). `None` for a codec
/// the SC8280XP does not encode.
#[must_use]
pub const fn number(codec: Codec) -> Option<u32> {
    match codec {
        Codec::H264 => Some(2),
        Codec::Hevc => Some(4),
        Codec::Vp9 => None,
    }
}

/// How the firmware holds the stream to its bit rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
    Variable = 0,
    Constant = 1,
}

/// Where the stream's headers go ([`SEQ_HEADER_MODE`]): before every key frame.
const HEADERS_WITH_KEY_FRAMES: u32 = 4;
/// A key frame with the headers before it ([`REQUEST_SYNC_FRAME`]).
pub const KEY_FRAME_WITH_HEADERS: u32 = 2;
/// The most the firmware takes as the total bit rate, with and without CABAC.
const MOST_BITRATE_CABAC: u32 = 160_000_000;
const MOST_BITRATE: u32 = 220_000_000;
/// The most frames per second.
pub const MOST_RATE: u32 = 480;

/// What a program chose for a stream to be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choices {
    pub codec: Codec,
    /// The pictures' size, as they are and not rounded.
    pub width: u32,
    pub height: u32,
    /// Bits per second.
    pub bitrate: u32,
    pub control: RateControl,
    /// Frames per second.
    pub rate: u32,
    /// Frames from one key frame to the next.
    pub gop: u32,
    /// In the numbering of 02 §3.4.
    pub profile: u32,
    pub level: u32,
    /// H.264: arithmetic coding.
    pub cabac: bool,
    /// The least and the most quantiser, for every kind of frame.
    pub qp: (u32, u32),
    /// The colour information, in the layout of 02 §3.3.
    pub color: u32,
}

impl Choices {
    /// What Linux's driver starts from (03 §4.2, §6.1).
    #[must_use]
    pub const fn default(codec: Codec) -> Self {
        let (profile, level) = match codec {
            // High, level 5.0.
            Codec::H264 => (4, 14),
            // Main, level 5.
            Codec::Hevc | Codec::Vp9 => (0, 7),
        };
        Self {
            codec,
            width: 320,
            height: 240,
            bitrate: 20_000_000,
            control: RateControl::Variable,
            rate: 30,
            gop: 59,
            profile,
            level,
            cabac: true,
            qp: (1, 51),
            color: 0x1400_0003,
        }
    }

    /// Whether the stream is coded arithmetically: H.264's baseline profiles are not.
    #[must_use]
    pub const fn arithmetic(&self) -> bool {
        matches!(self.codec, Codec::H264) && self.cabac && !matches!(self.profile, 0 | 1)
    }

    /// The coded size: the pictures' rounded up to the codec's blocks.
    #[must_use]
    pub const fn coded(&self) -> (u32, u32) {
        crate::sizes::coded(self.codec, self.width, self.height)
    }

    /// The settings of 02 §6.5 that a session without layers, long-term references,
    /// rotation or refresh has, in order; sent in whole before each port starts. `None`
    /// past the last.
    pub fn setting(&self, n: &mut Numbers, session: u32, index: usize) -> Option<One> {
        let most = if self.arithmetic() {
            MOST_BITRATE_CABAC
        } else {
            MOST_BITRATE
        };
        let bitrate = if self.bitrate > most {
            most
        } else {
            self.bitrate
        };
        let (least, highest) = (self.qp.0 & 0xFF, self.qp.1 & 0xFF);
        // The same for the three kinds of frame, all three valid.
        let all = |q: u32| 7 << 24 | q << 16 | q << 8 | q;
        Some(match index {
            0 => n.choice(session, crate::session::PROFILE, Port::Stream, self.profile),
            1 => n.choice(session, crate::session::LEVEL, Port::Stream, self.level),
            2 => n.word(session, crate::session::HOST_MAX_COUNT, Port::Pictures, 64),
            3 => n.word(session, crate::session::HOST_MAX_COUNT, Port::Stream, 64),
            4 => n.word(session, crate::session::STAGE, Port::None, 2),
            5 => n.choice(
                session,
                SEQ_HEADER_MODE,
                Port::Stream,
                HEADERS_WITH_KEY_FRAMES,
            ),
            6 => n.choice(
                session,
                REQUEST_SYNC_FRAME,
                Port::Pictures,
                KEY_FRAME_WITH_HEADERS,
            ),
            7 => n.word(session, TOTAL_BITRATE, Port::Pictures, bitrate),
            8 => n.choice(session, RATE_CONTROL, Port::Stream, self.control as u32),
            9 => n.word(session, TIME_DELTA_RATE_CONTROL, Port::Stream, 0),
            10 => n.word(session, MAX_GOP_FRAMES, Port::Pictures, self.gop),
            // The loop filter on, its two offsets zero (each is sent with 6 added).
            11 => n.packed(session, DEBLOCKING_MODE, Port::Stream, 6 << 16 | 6 << 8),
            12 => n.packed(session, MIN_QP, Port::Stream, all(least)),
            13 => n.packed(session, MAX_QP, Port::Stream, all(highest)),
            14 => n.word(session, MAX_B_FRAMES, Port::Stream, 0),
            15 if matches!(self.codec, Codec::H264) => n.word(
                session,
                crate::session::CABAC,
                Port::Stream,
                self.arithmetic() as u32,
            ),
            _ => return None,
        })
    }
}

const fn up(x: u64, n: u64) -> u64 {
    x.div_ceil(n) * n
}

/// The reference frames of a session without B frames, layers or long-term references.
const REFERENCES: u64 = 1;

/// What the sizes of 02 §7 are computed from.
#[derive(Clone, Copy)]
struct Frame {
    hevc: bool,
    w: u64,
    h: u64,
    /// The count of the codec's largest blocks, and the size in whole ones.
    blocks: u64,
    wide: u64,
    high: u64,
    wc: u64,
    hc: u64,
}

impl Frame {
    const fn of(codec: Codec, w: u32, h: u32) -> Self {
        let hevc = matches!(codec, Codec::Hevc);
        let lcu: u64 = if hevc { 32 } else { 16 };
        let (w, h) = (w as u64, h as u64);
        let (wide, high) = (w.div_ceil(lcu), h.div_ceil(lcu));
        Self {
            hevc,
            w,
            h,
            blocks: wide * high,
            wide,
            high,
            wc: wide * lcu,
            hc: high * lcu,
        }
    }

    /// The metadata of a compressed reference frame.
    const fn meta(&self) -> u64 {
        up(
            up(self.w.div_ceil(32), 64) * up(self.h.div_ceil(8), 16),
            4096,
        )
    }
}

/// The buffer of the firmware's own that lives as long as the session.
pub const ARP: u64 = 204_800;

/// The sizes below take the coded size, as [`Choices::coded`] gives it.
#[must_use]
pub const fn bin(codec: Codec, w: u32, h: u32) -> u64 {
    let f = Frame::of(codec, w, h);
    let mut bits = f.w * f.h * 3;
    let m = up(f.w, 32) * up(f.h, 32) / 256;
    if m < 3680 {
        bits *= 2;
    } else if m <= 36864 {
        bits /= 4;
    } else {
        bits /= 8;
    }
    let b = up(up(bits * 5 / 4, 4096), 256);
    let s = up(up(b * 17 / 10, 256) / 2, 256);
    let o = 64 * (((f.w + 32) * (f.h + 32)) >> 10) + 384;
    up(up(o + s, 256) * 4, 256) * 3 + 512
}

#[must_use]
pub const fn comv(codec: Codec, w: u32, h: u32) -> u64 {
    let f = Frame::of(codec, w, h);
    let mv = if f.hevc {
        16 * (f.blocks * 4 + 32)
    } else {
        48 * (f.blocks + 32)
    };
    let (mw, mh) = ((f.w + 15) >> 4, (f.h + 15) >> 4);
    up(mv, 256) * (REFERENCES + 1) + up(((mw + 7) >> 3) * 32 * mh, 256) * 6
}

#[must_use]
pub const fn non_comv(codec: Codec, w: u32, h: u32) -> u64 {
    let f = Frame::of(codec, w, h);
    let n = f.blocks;
    let shift = if f.hevc { 5 } else { 4 };
    let slices = up(256 + n * 16, 256);
    let fixed = 20480 + 6144 + 98304 + 2816 + if f.hevc { 256 } else { 0 };
    let rate = up(
        up((256 + 16 * (14 + (((f.hc >> shift) + 7) >> 3))) * 11, 256) * 4,
        512,
    ) * 6;
    let bits = up(256 + 4 * n, 256);
    let bitmap = up(256 + (n >> 3), 256);
    let over = up(16 * ((f.high * (f.wide + 8) + 7) >> 3), 256) * 2;
    let refresh = up(((n * 2 + 7) & !7) * 3, 256);
    slices + fixed + rate + bits + bitmap + over + refresh
}

#[must_use]
pub const fn line(codec: Codec, w: u32, h: u32) -> u64 {
    let f = Frame::of(codec, w, h);
    let (wc, hc) = (f.wc, f.hc);
    let control = 2 * up(wc, 256);
    let data = up(8 * wc + 1024, 256) + 2 * up((8 * wc + 1024) >> 1, 256);
    let left_control = if f.hevc {
        up(up((hc + 32) / 32 * 64 + 512, 512) * 4, 256)
    } else {
        up(up(hc.div_ceil(16) * 80 + 512, 512) * 4, 256)
    };
    let left = up(2 * hc + 256, 2048);
    let top = if f.hevc {
        up(64 * (wc >> 5), 256)
    } else {
        up(256 + 16 * (wc >> 4), 256)
    };
    let meta = up(256 + 64 * (hc / 64), 256) * 4 + up(256 + 64 * (hc / 32), 256) * 4;
    let rebuilt = up(2 * wc, 256);
    let front = up(256 + 64 * (hc >> 4), 2048) * 4;
    let two = up(256 + 16 * (wc >> 4), 256) + up(16 * (wc >> 5), 256);
    let m = if wc > hc { wc } else { hc };
    let q = (2 * m + 3) >> 2;
    let scaler = up(
        (65600 + (q << 5) + 64) * 8
            + ((q << 4) + 256 + (((m + 3) >> 2) << 4) + 256) * 2
            + ((wc + 1) << 3)
            + (hc << 3) * 4,
        256,
    );
    control + data + left_control + left + top + meta + rebuilt + front + two + scaler
}

/// The store of reference frames.
#[must_use]
pub const fn references(codec: Codec, w: u32, h: u32) -> u64 {
    let f = Frame::of(codec, w, h);
    ((up(f.h, 32) + up(f.h >> 1, 32)) * up(f.w, 128) + 2 * f.meta()) * (REFERENCES + 3) + 4096
}

/// The scaler's buffer: needed when the coded size is not the size the pictures are stored
/// in, `stored`.
#[must_use]
pub const fn scaler(codec: Codec, w: u32, h: u32, stored: (u32, u32)) -> Option<u64> {
    if w == stored.0 && h == stored.1 {
        return None;
    }
    let f = Frame::of(codec, w, h);
    Some((up(f.h, 32) + up(f.h >> 1, 32)) * up(f.w, 32) + 2 * f.meta())
}

/// The bytes of a buffer for the compressed stream of pictures of `w` by `h` (03 §2.4),
/// under rate control.
#[must_use]
pub const fn stream(w: u32, h: u32) -> u64 {
    let (aw, ah) = (up(w as u64, 32), up(h as u64, 32));
    let area = aw * ah;
    let mut bytes = area * 3;
    if area > 4096 * 2176 {
        bytes /= 8;
    } else if area > 1280 * 720 {
        bytes /= 4;
    }
    up(bytes, 4096)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check values of 02 §7.2: H.264, variable rate, one reference, 1920 by 1088.
    #[test]
    fn working_buffers_of_full_hd() {
        let (w, h) = (1920, 1088);
        assert_eq!(bin(Codec::H264, w, h), 21_661_184);
        assert_eq!(comv(Codec::H264, w, h), 983_040);
        assert_eq!(non_comv(Codec::H264, w, h), 542_720);
        assert_eq!(line(Codec::H264, w, h), 984_576);
        assert_eq!(references(Codec::H264, w, h), 12_636_160);
    }

    #[test]
    fn the_scaler_is_for_a_size_that_is_not_the_stored_one() {
        assert_eq!(scaler(Codec::H264, 1280, 736, (1280, 736)), None);
        assert!(scaler(Codec::H264, 1280, 720, (1280, 736)).is_some());
    }

    #[test]
    fn the_stream_buffer_follows_the_area() {
        // 320 by 256, three bytes a sample.
        assert_eq!(stream(320, 240), 245_760);
        // Over 1280 by 720: a quarter, in whole pages.
        assert_eq!(stream(1920, 1080), 1_568_768);
    }

    #[test]
    fn settings_end_and_carry_the_choices() {
        let c = Choices {
            bitrate: 500_000_000,
            ..Choices::default(Codec::H264)
        };
        let mut n = Numbers::default();
        let mut count = 0;
        while let Some(one) = c.setting(&mut n, 9, count) {
            if one.words()[9] == TOTAL_BITRATE {
                assert_eq!(one.words()[16], MOST_BITRATE_CABAC);
            }
            count += 1;
        }
        assert_eq!(count, 16);
        let mut n = Numbers::default();
        let hevc = Choices::default(Codec::Hevc);
        assert!(hevc.setting(&mut n, 9, 15).is_none());
        assert!(!hevc.arithmetic());
    }
}
