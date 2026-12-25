// SPDX-License-Identifier: BSD-2-Clause
//! `gzip` (docs/storage/zfs.md §4.1): `z_compress_level` and `z_uncompress`, which OpenZFS's `gzip.c`
//! calls, over FreeBSD's zlib (`contrib/freebsd/sys/contrib/zlib`, compiled into the module), and
//! zlib's allocator.
//!
//! Behavior reference: FreeBSD 15.1's `module/os/freebsd/spl/spl_zlib.c` and
//! `sys/dev/zlib/zcalloc.c`: one stream per call, memory taken without waiting, as FreeBSD's
//! `M_NOWAIT`, so a call that finds none fails (`Z_MEM_ERROR`), and a block that could not be
//! compressed is written as it is.

use core::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use core::ptr;

/// zlib's `z_stream` (`zlib.h`), whose offsets `c/os_layer.c` checks against the C's.
#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,
    msg: *const c_char,
    state: *mut c_void,
    zalloc: Option<unsafe extern "C" fn(*mut c_void, c_uint, c_uint) -> *mut c_void>,
    zfree: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    opaque: *mut c_void,
    data_type: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}

const _: () = assert!(core::mem::offset_of!(Stream, total_out) == 40);
const _: () = assert!(core::mem::offset_of!(Stream, zalloc) == 64);
const _: () = assert!(core::mem::offset_of!(Stream, data_type) == 88);

impl Stream {
    fn new(input: *const u8, input_len: c_uint, output: *mut u8, output_len: c_uint) -> Self {
        Self {
            next_in: input,
            avail_in: input_len,
            total_in: 0,
            next_out: output,
            avail_out: output_len,
            total_out: 0,
            msg: ptr::null(),
            state: ptr::null_mut(),
            zalloc: Some(zcalloc),
            zfree: Some(zcfree),
            opaque: ptr::null_mut(),
            data_type: 0,
            adler: 0,
            reserved: 0,
        }
    }
}

const Z_OK: c_int = 0;
const Z_STREAM_END: c_int = 1;
const Z_NEED_DICT: c_int = 2;
const Z_DATA_ERROR: c_int = -3;
const Z_BUF_ERROR: c_int = -5;
const Z_FINISH: c_int = 4;

// SAFETY: zlib defines these with these signatures (zlib.h), and `c/os_layer.c` the version, all
// compiled into this module.
unsafe extern "C" {
    fn deflateInit_(strm: *mut Stream, level: c_int, version: *const c_char, size: c_int) -> c_int;
    fn deflate(strm: *mut Stream, flush: c_int) -> c_int;
    fn deflateEnd(strm: *mut Stream) -> c_int;
    fn inflateInit_(strm: *mut Stream, version: *const c_char, size: c_int) -> c_int;
    fn inflate(strm: *mut Stream, flush: c_int) -> c_int;
    fn inflateEnd(strm: *mut Stream) -> c_int;
    /// `ZLIB_VERSION`, which the initializers check, as zlib.h's `deflateInit` passes it.
    static zfs_abyss_zlib_version: [c_char; 0];
}

/// `sizeof (z_stream)`, which the initializers check.
const STREAM_SIZE: c_int = 112;
const _: () = assert!(size_of::<Stream>() == 112);

/// The bytes before a block of [`zcalloc`]'s, which hold its size for [`zcfree`].
const HEADER: usize = 16;

/// zlib's allocator: `items * size` bytes, or null. Also under its own name, which zlib's
/// initializers fall back to (`zutil.h`), as FreeBSD's `zcalloc.c` defines it.
#[unsafe(no_mangle)]
unsafe extern "C" fn zcalloc(_opaque: *mut c_void, items: c_uint, size: c_uint) -> *mut c_void {
    let Some(whole) = (items as usize)
        .checked_mul(size as usize)
        .and_then(|n| n.checked_add(HEADER))
        // The allocator's layouts stop at `isize::MAX`, past which it would panic; zlib asks for
        // a few hundred KiB at most.
        .filter(|&n| n <= usize::MAX >> 2)
    else {
        return ptr::null_mut();
    };
    let p = zfs_spl::allocate_nowait(whole);
    if p.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `whole` bytes were just allocated, aligned to 16 bytes as `malloc`'s are (what zlib
    // needs), `HEADER` of them first; the header keeps `whole`, the exact size `zcfree` gives back.
    unsafe {
        p.cast::<usize>().write(whole);
        p.add(HEADER).cast()
    }
}

/// Frees what [`zcalloc`] gave.
#[unsafe(no_mangle)]
unsafe extern "C" fn zcfree(_opaque: *mut c_void, p: *mut c_void) {
    if p.is_null() {
        return;
    }
    // SAFETY: `zcalloc` gave `p`, `HEADER` bytes into a block whose size it wrote first.
    unsafe {
        let block = p.cast::<u8>().sub(HEADER);
        zfs_spl::release(block, block.cast::<usize>().read());
    }
}

/// Compresses `source` into `dest` at `level`; `dest_len` is its room, then what was written.
///
/// # Safety
/// As `zmod.h`'s: the buffers are as long as their lengths say.
#[unsafe(no_mangle)]
unsafe extern "C" fn z_compress_level(
    dest: *mut u8,
    dest_len: &mut usize,
    source: *const u8,
    source_len: usize,
    level: c_int,
) -> c_int {
    // `spl_zlib.c` refuses a destination longer than zlib's lengths and cuts a longer source
    // short; a longer source is refused too, since it cannot be compressed whole (ZFS's blocks
    // are 16 MiB at most).
    let (Ok(input), Ok(output)) = (c_uint::try_from(source_len), c_uint::try_from(*dest_len))
    else {
        return Z_BUF_ERROR;
    };
    let mut stream = Stream::new(source, input, dest, output);
    // SAFETY: the stream's buffers are the caller's, and its allocator is ours; zlib's version
    // and the stream's size are what zlib.h's `deflateInit` passes.
    unsafe {
        let err = deflateInit_(
            &mut stream,
            level,
            zfs_abyss_zlib_version.as_ptr(),
            STREAM_SIZE,
        );
        if err != Z_OK {
            return err;
        }
        let err = deflate(&mut stream, Z_FINISH);
        if err != Z_STREAM_END {
            deflateEnd(&mut stream);
            return if err == Z_OK { Z_BUF_ERROR } else { err };
        }
        // At most the room given, which was a `usize`.
        *dest_len = usize::try_from(stream.total_out).unwrap_or(*dest_len);
        deflateEnd(&mut stream)
    }
}

/// Decompresses `source` into `dest`; `dest_len` is its room, then what was written.
///
/// # Safety
/// As `zmod.h`'s: the buffers are as long as their lengths say.
#[unsafe(no_mangle)]
unsafe extern "C" fn z_uncompress(
    dest: *mut u8,
    dest_len: &mut usize,
    source: *const u8,
    source_len: usize,
) -> c_int {
    let (Ok(input), Ok(output)) = (c_uint::try_from(source_len), c_uint::try_from(*dest_len))
    else {
        return Z_BUF_ERROR;
    };
    let mut stream = Stream::new(source, input, dest, output);
    // SAFETY: as in `z_compress_level`.
    unsafe {
        let err = inflateInit_(&mut stream, zfs_abyss_zlib_version.as_ptr(), STREAM_SIZE);
        if err != Z_OK {
            return err;
        }
        let err = inflate(&mut stream, Z_FINISH);
        if err != Z_STREAM_END {
            inflateEnd(&mut stream);
            return if err == Z_NEED_DICT || (err == Z_BUF_ERROR && stream.avail_in == 0) {
                Z_DATA_ERROR
            } else {
                err
            };
        }
        // At most the room given, which was a `usize`.
        *dest_len = usize::try_from(stream.total_out).unwrap_or(*dest_len);
        inflateEnd(&mut stream)
    }
}
