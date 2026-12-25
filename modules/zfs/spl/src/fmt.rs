// SPDX-License-Identifier: BSD-2-Clause
//! `printf`'s formatting, for the C's kernel messages and strings (docs/storage/zfs.md §4.1): the
//! conversions OpenZFS uses, over its `va_list`. There is no floating point in the module.
//!
//! Behavior reference: sys/kern/subr_prf.c (`kvprintf`); the host tests compare with the host
//! C library's `snprintf`.

use alloc::vec::Vec;
use core::ffi::{VaList, c_char};

/// Where the arguments come from.
pub trait Args {
    /// The next argument, an `int` or what is promoted to one.
    fn int(&mut self) -> u32;
    /// The next argument, a 64-bit integer.
    fn long(&mut self) -> u64;
    /// The next argument, a pointer.
    fn pointer(&mut self) -> *const c_char;
}

impl Args for VaList<'_> {
    fn int(&mut self) -> u32 {
        // SAFETY: the format says the next argument is one: the C caller's contract, which
        // clang checks against the format where the function is declared so.
        unsafe { self.next_arg::<u32>() }
    }

    fn long(&mut self) -> u64 {
        // SAFETY: as above.
        unsafe { self.next_arg::<u64>() }
    }

    fn pointer(&mut self) -> *const c_char {
        // SAFETY: as above.
        unsafe { self.next_arg::<*const c_char>() }
    }
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
}

/// Appends `format`, a NUL-terminated C string without its NUL, to `out`.
///
/// # Safety
/// Each `%s` of `format` has a matching argument that is null or points at bytes that are
/// NUL-terminated, or at least as many as its precision; the other arguments are as their
/// conversions say.
pub unsafe fn format(out: &mut Vec<u8>, format: &[u8], args: &mut impl Args) {
    let mut at = 0;
    let next = |at: &mut usize| {
        let c = format.get(*at).copied().unwrap_or(0);
        *at += 1;
        c
    };
    while at < format.len() {
        let c = next(&mut at);
        if c != b'%' {
            out.push(c);
            continue;
        }
        let start = at - 1;
        let mut spec = Spec::default();
        let mut c = next(&mut at);
        loop {
            match c {
                b'-' => spec.left = true,
                b'+' => spec.plus = true,
                b' ' => spec.space = true,
                b'#' => spec.alt = true,
                b'0' => spec.zero = true,
                _ => break,
            }
            c = next(&mut at);
        }
        if c == b'*' {
            let width = args.int().cast_signed();
            spec.left |= width < 0;
            spec.width = width.unsigned_abs() as usize;
            c = next(&mut at);
        } else {
            while c.is_ascii_digit() {
                spec.width = spec.width * 10 + usize::from(c - b'0');
                c = next(&mut at);
            }
        }
        if c == b'.' {
            c = next(&mut at);
            if c == b'*' {
                // A negative precision is as none given.
                spec.precision = usize::try_from(args.int().cast_signed()).ok();
                c = next(&mut at);
            } else {
                let mut n = 0;
                while c.is_ascii_digit() {
                    n = n * 10 + usize::from(c - b'0');
                    c = next(&mut at);
                }
                spec.precision = Some(n);
            }
        }
        // The argument's size in bytes, for the integer conversions.
        let mut size = 4;
        loop {
            match c {
                b'h' => size = if size == 2 { 1 } else { 2 },
                b'l' | b'z' | b'j' | b't' | b'q' => size = 8,
                _ => break,
            }
            c = next(&mut at);
        }
        let integer = |args: &mut dyn FnMut(bool) -> u64, signed: bool| {
            let raw = args(size == 8);
            let bits = size * 8;
            let value = raw & (u64::MAX >> (64 - bits));
            if signed && value >> (bits - 1) & 1 != 0 {
                (true, (value | !(u64::MAX >> (64 - bits))).wrapping_neg())
            } else {
                (false, value)
            }
        };
        let mut take = |wide: bool| {
            if wide {
                args.long()
            } else {
                u64::from(args.int())
            }
        };
        match c {
            b'd' | b'i' => {
                let (negative, value) = integer(&mut take, true);
                let sign: &[u8] = if negative {
                    b"-"
                } else if spec.plus {
                    b"+"
                } else if spec.space {
                    b" "
                } else {
                    b""
                };
                number(out, &spec, sign, value, 10, false);
            }
            b'u' | b'o' | b'x' | b'X' => {
                let (_, value) = integer(&mut take, false);
                let base = match c {
                    b'u' => 10,
                    b'o' => 8,
                    _ => 16,
                };
                let prefix: &[u8] = match c {
                    b'x' if spec.alt && value != 0 => b"0x",
                    b'X' if spec.alt && value != 0 => b"0X",
                    b'o' if spec.alt && value != 0 => b"0",
                    _ => b"",
                };
                number(out, &spec, prefix, value, base, c == b'X');
            }
            b'p' => {
                // As the kernel prints pointers, a null one too.
                let value = args.pointer().addr() as u64;
                number(out, &spec, b"0x", value, 16, false);
            }
            b'c' => {
                let ch = [args.int().to_le_bytes()[0]];
                field(out, &spec, &ch);
            }
            b's' => {
                let s = args.pointer();
                let text: &[u8] = if s.is_null() {
                    b"(null)"
                } else {
                    let limit = spec.precision.unwrap_or(usize::MAX);
                    let mut n = 0;
                    // SAFETY: the caller says the string ends with a NUL or has `limit`
                    // bytes, and no more are read.
                    while n < limit && unsafe { *s.add(n) } != 0 {
                        n += 1;
                    }
                    // SAFETY: the `n` bytes just read.
                    unsafe { core::slice::from_raw_parts(s.cast::<u8>(), n) }
                };
                let text = &text[..text.len().min(spec.precision.unwrap_or(usize::MAX))];
                field(out, &spec, text);
            }
            b'%' => out.push(b'%'),
            // Not one of these: shown as it is, taking no argument.
            _ => out.extend_from_slice(&format[start..at.min(format.len())]),
        }
    }
}

/// `text` in a field of the width asked, padded with spaces.
fn field(out: &mut Vec<u8>, spec: &Spec, text: &[u8]) {
    let pad = spec.width.saturating_sub(text.len());
    if !spec.left {
        out.extend(core::iter::repeat_n(b' ', pad));
    }
    out.extend_from_slice(text);
    if spec.left {
        out.extend(core::iter::repeat_n(b' ', pad));
    }
}

/// An integer: its sign or base prefix, at least as many digits as the precision asks, in a
/// field of the width asked.
fn number(out: &mut Vec<u8>, spec: &Spec, prefix: &[u8], value: u64, base: u64, upper: bool) {
    let digits: &[u8; 16] = if upper {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut text = [0u8; 24];
    let mut first = text.len();
    let mut left = value;
    while left != 0 {
        first -= 1;
        text[first] = digits[usize::try_from(left % base).unwrap_or(0)];
        left /= base;
    }
    let text = &text[first..];
    let mut zeros = spec.precision.unwrap_or(1).saturating_sub(text.len());
    // `#` with `o` asks for a leading zero, which precision's zeros already are.
    let prefix = if base == 8 && zeros > 0 {
        &[][..]
    } else {
        prefix
    };
    if spec.zero && !spec.left && spec.precision.is_none() {
        zeros += spec.width.saturating_sub(prefix.len() + text.len() + zeros);
    }
    let pad = spec.width.saturating_sub(prefix.len() + zeros + text.len());
    if !spec.left {
        out.extend(core::iter::repeat_n(b' ', pad));
    }
    out.extend_from_slice(prefix);
    out.extend(core::iter::repeat_n(b'0', zeros));
    out.extend_from_slice(text);
    if spec.left {
        out.extend(core::iter::repeat_n(b' ', pad));
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::format;
    use alloc::vec::Vec;
    use core::ffi::{CStr, c_char, c_int};

    unsafe extern "C" {
        fn snprintf(buf: *mut c_char, size: usize, format: *const c_char, ...) -> c_int;
    }

    /// # Safety
    /// As [`format`].
    unsafe extern "C" fn ours(out: &mut Vec<u8>, fmt: *const c_char, mut ap: ...) {
        // SAFETY: a C string literal from the test below.
        let fmt = unsafe { CStr::from_ptr(fmt) };
        // SAFETY: the test passes what the format says.
        unsafe { format(out, fmt.to_bytes(), &mut ap) };
    }

    macro_rules! same {
        ($fmt:literal $(, $arg:expr)*) => {{
            let fmt: &CStr = $fmt;
            let mut theirs = [0u8; 256];
            // SAFETY: the arguments are what the format says, and the buffer's size is given.
            let n = unsafe { snprintf(theirs.as_mut_ptr().cast(), theirs.len(), fmt.as_ptr() $(, $arg)*) };
            let mut mine = Vec::new();
            // SAFETY: as above.
            unsafe { ours(&mut mine, fmt.as_ptr() $(, $arg)*) };
            assert_eq!(
                std::string::String::from_utf8_lossy(&mine),
                std::string::String::from_utf8_lossy(&theirs[..usize::try_from(n).unwrap()]),
                "{fmt:?}"
            );
        }};
    }

    #[test]
    fn integers_as_the_c_library_prints_them() {
        same!(c"%d %i %u", -5i32, 7i32, u32::MAX);
        same!(
            c"%5d|%-5d|%05d|%+d|% d",
            -42i32,
            -42i32,
            -42i32,
            42i32,
            42i32
        );
        same!(c"%.5d|%8.3d|%.0d|%-8.5x|", -7i32, 7i32, 0i32, 255u32);
        same!(
            c"%x %X %#x %#X %#x",
            0xbeefu32,
            0xbeefu32,
            1u32,
            0xau32,
            0u32
        );
        same!(c"%o %#o %#.5o", 8u32, 8u32, 8u32);
        same!(c"%llu %lld %llx", u64::MAX, i64::MIN, 0x1234_5678_9abcu64);
        same!(
            c"%lu %ld %zu %zd",
            1u64 << 40,
            -(1i64 << 40),
            usize::MAX,
            -1isize
        );
        same!(c"%#llx %-20llu| %020llu", 1u64 << 63, 12u64, 34u64);
        same!(
            c"%hu %hd %hhu %hhd",
            0x12345u32,
            0x1ffffi32,
            0x1234u32,
            0xffi32
        );
        same!(c"%*d|%-*d|%.*d", 6i32, 1i32, 6i32, 2i32, 4i32, 3i32);
        same!(c"%*d|%.*d", -6i32, 1i32, -1i32, 0i32);
    }

    #[test]
    fn strings_and_characters_as_the_c_library_prints_them() {
        same!(c"%s/%s", c"pool".as_ptr(), c"ds".as_ptr());
        same!(
            c"%8s|%-8s|%.2s|%.*s",
            c"abc".as_ptr(),
            c"abc".as_ptr(),
            c"abc".as_ptr(),
            1i32,
            c"abc".as_ptr()
        );
        same!(
            c"%c%3c%-3c| 100%%",
            u32::from(b'a'),
            u32::from(b'b'),
            u32::from(b'c')
        );
    }

    #[test]
    fn a_string_is_read_no_further_than_its_precision() {
        // No NUL follows the three bytes.
        let bytes = *b"abc";
        let mut out = Vec::new();
        // SAFETY: the precision is the array's length.
        unsafe { ours(&mut out, c"%.3s".as_ptr(), bytes.as_ptr().cast::<c_char>()) };
        assert_eq!(out, b"abc");
    }

    #[test]
    fn null_pointers_print_as_the_kernel_prints_them() {
        let mut out = Vec::new();
        let null = core::ptr::null::<c_char>();
        // SAFETY: a null `%s` is allowed.
        unsafe { ours(&mut out, c"%s %p".as_ptr(), null, null) };
        assert_eq!(out, b"(null) 0x0");
    }
}
