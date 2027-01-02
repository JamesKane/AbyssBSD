// SPDX-License-Identifier: BSD-2-Clause
//! The Video for Linux 2 user interface (`videodev2.h`, `v4l2-controls.h`, `v4l2-common.h`)
//! as programs built for FreeBSD see it (ports' `multimedia/v4l_compat`): the requests a
//! memory-to-memory video device such as a decoder takes, the layouts of their arguments,
//! and the numbers in them.
//!
//! Request numbers use FreeBSD's `<sys/ioccom.h>` encoding, not Linux's `_IOC`. The
//! arguments hold unions, so they are not given as structures: each has its size and the
//! offsets of the fields a memory-to-memory device reads or writes, for an LP64 target,
//! and the kernel reads them from the argument's bytes with [`get32`] and its like.
//!
//! FreeBSD's kernel has no such interface; user programs have (FFmpeg, GStreamer, mpv).
//!
//! Behavior reference: the numbers and layouts are those of the interface's header,
//! `<linux/videodev2.h>` with `v4l2-controls.h` and `v4l2-common.h` (by Bill Dirks, Justin
//! Schoeman, Hans Verkuil and others; offered under BSD-3-Clause as well as the GPL). Nothing
//! of their text is here.

use crate::ioctl::{IOC_IN, IOC_OUT, ioc_of};

/// The group letter of every request.
pub const GROUP: u8 = b'V';

const fn iow(nr: u8, len: usize) -> u32 {
    ioc_of(IOC_IN, GROUP, nr, len)
}
const fn ior(nr: u8, len: usize) -> u32 {
    ioc_of(IOC_OUT, GROUP, nr, len)
}
const fn iowr(nr: u8, len: usize) -> u32 {
    ioc_of(IOC_IN | IOC_OUT, GROUP, nr, len)
}

/// A 32-bit field at `at` of an argument; 0 if the argument is too short.
#[must_use]
pub fn get32(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .and_then(|w| w.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

/// A 64-bit field at `at` of an argument; 0 if the argument is too short.
#[must_use]
pub fn get64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8)
        .and_then(|w| w.try_into().ok())
        .map_or(0, u64::from_le_bytes)
}

/// Writes a 32-bit field at `at`, if the argument has it.
pub fn put32(b: &mut [u8], at: usize, v: u32) {
    if let Some(w) = b.get_mut(at..at + 4) {
        w.copy_from_slice(&v.to_le_bytes());
    }
}

/// Writes a 64-bit field at `at`, if the argument has it.
pub fn put64(b: &mut [u8], at: usize, v: u64) {
    if let Some(w) = b.get_mut(at..at + 8) {
        w.copy_from_slice(&v.to_le_bytes());
    }
}

/// Writes `text` and a NUL into the field of `len` bytes at `at`, cut to fit.
pub fn put_text(b: &mut [u8], at: usize, len: usize, text: &str) {
    if let Some(field) = b.get_mut(at..at + len) {
        field.fill(0);
        let n = text.len().min(len.saturating_sub(1));
        field[..n].copy_from_slice(&text.as_bytes()[..n]);
    }
}

// ---- requests ----

pub const VIDIOC_QUERYCAP: u32 = ior(0, 104);
pub const VIDIOC_ENUM_FMT: u32 = iowr(2, 64);
pub const VIDIOC_G_FMT: u32 = iowr(4, 208);
pub const VIDIOC_S_FMT: u32 = iowr(5, 208);
pub const VIDIOC_REQBUFS: u32 = iowr(8, 20);
pub const VIDIOC_QUERYBUF: u32 = iowr(9, 88);
pub const VIDIOC_QBUF: u32 = iowr(15, 88);
pub const VIDIOC_EXPBUF: u32 = iowr(16, 64);
pub const VIDIOC_DQBUF: u32 = iowr(17, 88);
pub const VIDIOC_STREAMON: u32 = iow(18, 4);
pub const VIDIOC_STREAMOFF: u32 = iow(19, 4);
pub const VIDIOC_G_PARM: u32 = iowr(21, 204);
pub const VIDIOC_S_PARM: u32 = iowr(22, 204);
pub const VIDIOC_G_CTRL: u32 = iowr(27, 8);
pub const VIDIOC_S_CTRL: u32 = iowr(28, 8);
pub const VIDIOC_QUERYCTRL: u32 = iowr(36, 68);
pub const VIDIOC_QUERYMENU: u32 = iowr(37, 44);
pub const VIDIOC_G_CROP: u32 = iowr(59, 20);
pub const VIDIOC_TRY_FMT: u32 = iowr(64, 208);
pub const VIDIOC_G_EXT_CTRLS: u32 = iowr(71, 32);
pub const VIDIOC_S_EXT_CTRLS: u32 = iowr(72, 32);
pub const VIDIOC_TRY_EXT_CTRLS: u32 = iowr(73, 32);
pub const VIDIOC_ENUM_FRAMESIZES: u32 = iowr(74, 44);
pub const VIDIOC_ENUM_FRAMEINTERVALS: u32 = iowr(75, 52);
pub const VIDIOC_TRY_DECODER_CMD: u32 = iowr(97, 72);
pub const VIDIOC_DECODER_CMD: u32 = iowr(96, 72);
pub const VIDIOC_TRY_ENCODER_CMD: u32 = iowr(78, 40);
pub const VIDIOC_ENCODER_CMD: u32 = iowr(77, 40);
pub const VIDIOC_DQEVENT: u32 = ior(89, 136);
pub const VIDIOC_SUBSCRIBE_EVENT: u32 = iow(90, 32);
pub const VIDIOC_UNSUBSCRIBE_EVENT: u32 = iow(91, 32);
pub const VIDIOC_CREATE_BUFS: u32 = iowr(92, 256);
pub const VIDIOC_PREPARE_BUF: u32 = iowr(93, 88);
pub const VIDIOC_G_SELECTION: u32 = iowr(94, 64);
pub const VIDIOC_S_SELECTION: u32 = iowr(95, 64);
pub const VIDIOC_QUERY_EXT_CTRL: u32 = iowr(103, 232);
pub const VIDIOC_G_PRIORITY: u32 = ior(67, 4);
pub const VIDIOC_CROPCAP: u32 = iowr(58, 44);
pub const VIDIOC_G_INPUT: u32 = ior(38, 4);
pub const VIDIOC_ENUMINPUT: u32 = iowr(26, 80);

// ---- numbers ----

pub const V4L2_CAP_VIDEO_M2M_MPLANE: u32 = 0x4000;
pub const V4L2_CAP_STREAMING: u32 = 0x4000000;
pub const V4L2_CAP_DEVICE_CAPS: u32 = 0x80000000;
pub const V4L2_CAP_EXT_PIX_FORMAT: u32 = 0x200000;
pub const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 0x1;
pub const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 0x2;
pub const V4L2_BUF_TYPE_VIDEO_CAPTURE_MPLANE: u32 = 0x9;
pub const V4L2_BUF_TYPE_VIDEO_OUTPUT_MPLANE: u32 = 0xa;
pub const V4L2_MEMORY_MMAP: u32 = 0x1;
pub const V4L2_MEMORY_USERPTR: u32 = 0x2;
pub const V4L2_MEMORY_DMABUF: u32 = 0x4;
pub const V4L2_PIX_FMT_H264: u32 = 0x34363248;
pub const V4L2_PIX_FMT_HEVC: u32 = 0x43564548;
pub const V4L2_PIX_FMT_VP9: u32 = 0x30395056;
pub const V4L2_PIX_FMT_NV12: u32 = 0x3231564e;
pub const V4L2_PIX_FMT_P010: u32 = 0x30313050;
pub const V4L2_PIX_FMT_QC08C: u32 = 0x43383051;
pub const V4L2_PIX_FMT_QC10C: u32 = 0x43303151;
pub const V4L2_FMT_FLAG_COMPRESSED: u32 = 0x1;
pub const V4L2_FMT_FLAG_DYN_RESOLUTION: u32 = 0x8;
pub const V4L2_FIELD_NONE: u32 = 0x1;
pub const V4L2_COLORSPACE_DEFAULT: u32 = 0x0;
pub const V4L2_BUF_FLAG_MAPPED: u32 = 0x1;
pub const V4L2_BUF_FLAG_QUEUED: u32 = 0x2;
pub const V4L2_BUF_FLAG_DONE: u32 = 0x4;
pub const V4L2_BUF_FLAG_KEYFRAME: u32 = 0x8;
pub const V4L2_BUF_FLAG_PFRAME: u32 = 0x10;
pub const V4L2_BUF_FLAG_BFRAME: u32 = 0x20;
pub const V4L2_BUF_FLAG_ERROR: u32 = 0x40;
pub const V4L2_BUF_FLAG_TIMECODE: u32 = 0x100;
pub const V4L2_BUF_FLAG_PREPARED: u32 = 0x400;
pub const V4L2_BUF_FLAG_TIMESTAMP_MASK: u32 = 0xe000;
pub const V4L2_BUF_FLAG_TIMESTAMP_COPY: u32 = 0x4000;
pub const V4L2_BUF_FLAG_TSTAMP_SRC_MASK: u32 = 0x70000;
pub const V4L2_BUF_FLAG_LAST: u32 = 0x100000;
pub const V4L2_BUF_CAP_SUPPORTS_MMAP: u32 = 0x1;
pub const V4L2_BUF_CAP_SUPPORTS_DMABUF: u32 = 0x4;
pub const V4L2_EVENT_EOS: u32 = 0x2;
pub const V4L2_EVENT_CTRL: u32 = 0x3;
pub const V4L2_EVENT_SOURCE_CHANGE: u32 = 0x5;
pub const V4L2_EVENT_SRC_CH_RESOLUTION: u32 = 0x1;
pub const V4L2_DEC_CMD_START: u32 = 0x0;
pub const V4L2_DEC_CMD_STOP: u32 = 0x1;
pub const V4L2_DEC_CMD_PAUSE: u32 = 0x2;
pub const V4L2_DEC_CMD_RESUME: u32 = 0x3;
pub const V4L2_DEC_CMD_FLUSH: u32 = 0x4;
pub const V4L2_SEL_TGT_CROP: u32 = 0x0;
pub const V4L2_SEL_TGT_CROP_DEFAULT: u32 = 0x1;
pub const V4L2_SEL_TGT_CROP_BOUNDS: u32 = 0x2;
pub const V4L2_SEL_TGT_COMPOSE: u32 = 0x100;
pub const V4L2_SEL_TGT_COMPOSE_DEFAULT: u32 = 0x101;
pub const V4L2_SEL_TGT_COMPOSE_BOUNDS: u32 = 0x102;
pub const V4L2_SEL_TGT_COMPOSE_PADDED: u32 = 0x103;
pub const V4L2_CID_MIN_BUFFERS_FOR_CAPTURE: u32 = 0x980927;
pub const V4L2_CID_MIN_BUFFERS_FOR_OUTPUT: u32 = 0x980928;
pub const V4L2_CTRL_FLAG_READ_ONLY: u32 = 0x4;
pub const V4L2_CTRL_FLAG_VOLATILE: u32 = 0x80;
pub const V4L2_CTRL_FLAG_NEXT_CTRL: u32 = 0x80000000;
pub const V4L2_CTRL_FLAG_NEXT_COMPOUND: u32 = 0x40000000;
pub const V4L2_CTRL_TYPE_INTEGER: u32 = 0x1;
pub const V4L2_CTRL_TYPE_BOOLEAN: u32 = 0x2;
pub const V4L2_CTRL_TYPE_MENU: u32 = 0x3;
pub const V4L2_CTRL_TYPE_BUTTON: u32 = 0x4;
/// In a stream parameter's capability: the time of a frame can be set.
pub const V4L2_CAP_TIMEPERFRAME: u32 = 0x1000;
/// In a format's flags: the frame interval is set on the compressed queue.
pub const V4L2_FMT_FLAG_ENC_CAP_FRAME_INTERVAL: u32 = 0x10;
pub const V4L2_ENC_CMD_START: u32 = 0;
pub const V4L2_ENC_CMD_STOP: u32 = 1;
/// The controls of codecs count from here.
pub const V4L2_CID_CODEC_BASE: u32 = 0x0099_0900;
pub const V4L2_CID_MPEG_VIDEO_B_FRAMES: u32 = V4L2_CID_CODEC_BASE + 202;
pub const V4L2_CID_MPEG_VIDEO_GOP_SIZE: u32 = V4L2_CID_CODEC_BASE + 203;
pub const V4L2_CID_MPEG_VIDEO_BITRATE_MODE: u32 = V4L2_CID_CODEC_BASE + 206;
pub const V4L2_CID_MPEG_VIDEO_BITRATE: u32 = V4L2_CID_CODEC_BASE + 207;
pub const V4L2_CID_MPEG_VIDEO_FRAME_RC_ENABLE: u32 = V4L2_CID_CODEC_BASE + 215;
pub const V4L2_CID_MPEG_VIDEO_HEADER_MODE: u32 = V4L2_CID_CODEC_BASE + 216;
pub const V4L2_CID_MPEG_VIDEO_FORCE_KEY_FRAME: u32 = V4L2_CID_CODEC_BASE + 229;
pub const V4L2_CID_MPEG_VIDEO_H264_MIN_QP: u32 = V4L2_CID_CODEC_BASE + 353;
pub const V4L2_CID_MPEG_VIDEO_H264_MAX_QP: u32 = V4L2_CID_CODEC_BASE + 354;
pub const V4L2_CID_MPEG_VIDEO_H264_ENTROPY_MODE: u32 = V4L2_CID_CODEC_BASE + 357;
pub const V4L2_CID_MPEG_VIDEO_H264_LEVEL: u32 = V4L2_CID_CODEC_BASE + 359;
pub const V4L2_CID_MPEG_VIDEO_H264_PROFILE: u32 = V4L2_CID_CODEC_BASE + 363;
pub const V4L2_CID_MPEG_VIDEO_HEVC_MIN_QP: u32 = V4L2_CID_CODEC_BASE + 600;
pub const V4L2_CID_MPEG_VIDEO_HEVC_MAX_QP: u32 = V4L2_CID_CODEC_BASE + 601;
pub const V4L2_CID_MPEG_VIDEO_HEVC_PROFILE: u32 = V4L2_CID_CODEC_BASE + 615;
pub const V4L2_CID_MPEG_VIDEO_HEVC_LEVEL: u32 = V4L2_CID_CODEC_BASE + 616;
pub const V4L2_CID_MPEG_VIDEO_PREPEND_SPSPPS_TO_IDR: u32 = V4L2_CID_CODEC_BASE + 644;
pub const V4L2_FRMSIZE_TYPE_STEPWISE: u32 = 0x3;
pub const V4L2_FRMSIZE_TYPE_CONTINUOUS: u32 = 0x2;
pub const VIDEO_MAX_FRAME: u32 = 0x20;
pub const VIDEO_MAX_PLANES: u32 = 0x8;

/// `struct v4l2_capability`: what a device is.
pub mod capability {
    pub const SIZE: usize = 104;
    /// 16 bytes of text.
    pub const DRIVER: usize = 0;
    /// 32 bytes of text.
    pub const CARD: usize = 16;
    /// 32 bytes of text.
    pub const BUS_INFO: usize = 48;
    pub const VERSION: usize = 80;
    pub const CAPABILITIES: usize = 84;
    pub const DEVICE_CAPS: usize = 88;
}

/// `struct v4l2_fmtdesc`: one of the formats of a queue.
pub mod fmtdesc {
    pub const SIZE: usize = 64;
    pub const INDEX: usize = 0;
    pub const TYPE: usize = 4;
    pub const FLAGS: usize = 8;
    /// 32 bytes of text.
    pub const DESCRIPTION: usize = 12;
    pub const PIXELFORMAT: usize = 44;
}

/// `struct v4l2_format`: the format of a queue, as its multi-planar kind with one plane.
pub mod format {
    pub const SIZE: usize = 208;
    pub const TYPE: usize = 0;
    pub const WIDTH: usize = 8;
    pub const HEIGHT: usize = 12;
    pub const PIXELFORMAT: usize = 16;
    pub const FIELD: usize = 20;
    pub const COLORSPACE: usize = 24;
    /// Of the first plane.
    pub const SIZEIMAGE: usize = 28;
    /// Of the first plane.
    pub const BYTESPERLINE: usize = 32;
    /// One byte.
    pub const NUM_PLANES: usize = 188;
    /// One byte.
    pub const FLAGS: usize = 189;
    /// One byte.
    pub const YCBCR_ENC: usize = 190;
    /// One byte.
    pub const QUANTIZATION: usize = 191;
    /// One byte.
    pub const XFER_FUNC: usize = 192;
}

/// `struct v4l2_requestbuffers`: how many buffers a queue is to have.
pub mod requestbuffers {
    pub const SIZE: usize = 20;
    pub const COUNT: usize = 0;
    pub const TYPE: usize = 4;
    pub const MEMORY: usize = 8;
    pub const CAPABILITIES: usize = 12;
    /// One byte.
    pub const FLAGS: usize = 16;
}

/// `struct v4l2_buffer`: a buffer of a queue.
pub mod buffer {
    pub const SIZE: usize = 88;
    pub const INDEX: usize = 0;
    pub const TYPE: usize = 4;
    pub const BYTESUSED: usize = 8;
    pub const FLAGS: usize = 12;
    pub const FIELD: usize = 16;
    /// 64 bits.
    pub const TIMESTAMP_SEC: usize = 24;
    /// 64 bits.
    pub const TIMESTAMP_USEC: usize = 32;
    /// 16 bytes.
    pub const TIMECODE: usize = 40;
    pub const SEQUENCE: usize = 56;
    pub const MEMORY: usize = 60;
    /// 64 bits: the user's address of the planes, for a multi-planar queue.
    pub const PLANES: usize = 64;
    /// How many planes the user has room for.
    pub const LENGTH: usize = 72;
}

/// `struct v4l2_plane`: one plane of a buffer.
pub mod plane {
    pub const SIZE: usize = 64;
    pub const BYTESUSED: usize = 0;
    pub const LENGTH: usize = 4;
    /// The offset to give `mmap`, or a buffer's descriptor.
    pub const MEM_OFFSET: usize = 8;
    pub const DATA_OFFSET: usize = 16;
}

/// `struct v4l2_exportbuffer`: a buffer to have a descriptor for.
pub mod exportbuffer {
    pub const SIZE: usize = 64;
    pub const TYPE: usize = 0;
    pub const INDEX: usize = 4;
    pub const PLANE: usize = 8;
    pub const FLAGS: usize = 12;
    pub const FD: usize = 16;
}

/// `struct v4l2_event_subscription`: an event asked for.
pub mod event_subscription {
    pub const SIZE: usize = 32;
    pub const TYPE: usize = 0;
    pub const ID: usize = 4;
    pub const FLAGS: usize = 8;
}

/// `struct v4l2_event`: an event taken.
pub mod event {
    pub const SIZE: usize = 136;
    pub const TYPE: usize = 0;
    /// Of a source change: what changed.
    pub const CHANGES: usize = 8;
    pub const PENDING: usize = 72;
    pub const SEQUENCE: usize = 76;
    /// 64 bits.
    pub const TIMESTAMP_SEC: usize = 80;
    /// 64 bits.
    pub const TIMESTAMP_NSEC: usize = 88;
    pub const ID: usize = 96;
}

/// `struct v4l2_decoder_cmd`: a command to a decoder.
pub mod decoder_cmd {
    pub const SIZE: usize = 72;
    pub const CMD: usize = 0;
    pub const FLAGS: usize = 4;
}

/// `struct v4l2_encoder_cmd`: the same for an encoder.
pub mod encoder_cmd {
    pub const SIZE: usize = 40;
    pub const CMD: usize = 0;
    pub const FLAGS: usize = 4;
}

/// `struct v4l2_streamparm`: a queue's frame interval. The capture and the output forms
/// have these fields in the same places.
pub mod streamparm {
    pub const SIZE: usize = 204;
    pub const TYPE: usize = 0;
    pub const CAPABILITY: usize = 4;
    pub const NUMERATOR: usize = 12;
    pub const DENOMINATOR: usize = 16;
}

/// `struct v4l2_selection`: a rectangle of a queue.
pub mod selection {
    pub const SIZE: usize = 64;
    pub const TYPE: usize = 0;
    pub const TARGET: usize = 4;
    pub const FLAGS: usize = 8;
    pub const LEFT: usize = 12;
    pub const TOP: usize = 16;
    pub const WIDTH: usize = 20;
    pub const HEIGHT: usize = 24;
}

/// `struct v4l2_crop`: the older form of a rectangle.
pub mod crop {
    pub const SIZE: usize = 20;
    pub const TYPE: usize = 0;
    pub const LEFT: usize = 4;
    pub const TOP: usize = 8;
    pub const WIDTH: usize = 12;
    pub const HEIGHT: usize = 16;
}

/// `struct v4l2_control`: a control and its value.
pub mod control {
    pub const SIZE: usize = 8;
    pub const ID: usize = 0;
    pub const VALUE: usize = 4;
}

/// `struct v4l2_ext_controls`: several controls.
pub mod ext_controls {
    pub const SIZE: usize = 32;
    pub const WHICH: usize = 0;
    pub const COUNT: usize = 4;
    pub const ERROR_IDX: usize = 8;
    /// 64 bits: the user's address of the controls.
    pub const CONTROLS: usize = 24;
}

/// `struct v4l2_ext_control`: one of several controls.
pub mod ext_control {
    pub const SIZE: usize = 20;
    pub const ID: usize = 0;
    pub const SIZE_OF: usize = 4;
    pub const VALUE: usize = 12;
}

/// `struct v4l2_queryctrl`: what a control is.
pub mod queryctrl {
    pub const SIZE: usize = 68;
    pub const ID: usize = 0;
    pub const TYPE: usize = 4;
    /// 32 bytes of text.
    pub const NAME: usize = 8;
    pub const MINIMUM: usize = 40;
    pub const MAXIMUM: usize = 44;
    pub const STEP: usize = 48;
    pub const DEFAULT: usize = 52;
    pub const FLAGS: usize = 56;
}

/// `struct v4l2_frmsizeenum`: the picture sizes of a format.
pub mod frmsizeenum {
    pub const SIZE: usize = 44;
    pub const INDEX: usize = 0;
    pub const PIXEL_FORMAT: usize = 4;
    pub const TYPE: usize = 8;
    pub const MIN_WIDTH: usize = 12;
    pub const MAX_WIDTH: usize = 16;
    pub const STEP_WIDTH: usize = 20;
    pub const MIN_HEIGHT: usize = 24;
    pub const MAX_HEIGHT: usize = 28;
    pub const STEP_HEIGHT: usize = 32;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ioctl::param_len;

    #[test]
    fn requests_carry_their_arguments_sizes() {
        assert_eq!(param_len(VIDIOC_QUERYCAP) as usize, capability::SIZE);
        assert_eq!(param_len(VIDIOC_S_FMT) as usize, format::SIZE);
        assert_eq!(param_len(VIDIOC_QBUF) as usize, buffer::SIZE);
        assert_eq!(param_len(VIDIOC_DQEVENT) as usize, event::SIZE);
        assert_eq!(param_len(VIDIOC_DECODER_CMD) as usize, decoder_cmd::SIZE);
        assert_eq!(param_len(VIDIOC_G_SELECTION) as usize, selection::SIZE);
        // As FreeBSD's <sys/ioccom.h> makes them: _IOWR('V', 15, struct v4l2_buffer).
        assert_eq!(VIDIOC_QBUF, 0xC058_560F);
        assert_eq!(VIDIOC_STREAMON, 0x8004_5612);
        assert_eq!(VIDIOC_QUERYCAP, 0x4068_5600);
    }

    #[test]
    fn fields_are_read_and_written_in_place() {
        let mut b = [0u8; buffer::SIZE];
        put32(&mut b, buffer::INDEX, 7);
        put64(&mut b, buffer::PLANES, 0x1234_5678_9ABC);
        assert_eq!(get32(&b, buffer::INDEX), 7);
        assert_eq!(get64(&b, buffer::PLANES), 0x1234_5678_9ABC);
        // A field past the end reads as nothing and is not written.
        assert_eq!(get32(&b, buffer::SIZE - 2), 0);
        put32(&mut b, buffer::SIZE - 2, 1);
        let mut c = [0u8; capability::SIZE];
        put_text(
            &mut c,
            capability::DRIVER,
            16,
            "a name longer than the field",
        );
        assert_eq!(&c[..16], b"a name longer t\0");
        assert_eq!(V4L2_PIX_FMT_NV12, u32::from_le_bytes(*b"NV12"));
    }
}
