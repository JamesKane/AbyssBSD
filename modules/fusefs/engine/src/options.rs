// SPDX-License-Identifier: BSD-2-Clause
//! The options of a mount.
//!
//! Behavior reference: `fuse_vfsop_mount` and `fuse_vfs_remount` of
//! sys/fs/fuse/fuse_vfsops.c, release/15.2.0. `mount_fusefs` also passes some of these with two
//! underscores before them, to say which are its own defaults; FreeBSD's kernel does nothing
//! with those either.

/// The longest a request may wait for its answer, in seconds (`FUSE_MAX_DAEMON_TIMEOUT`).
const TIMEOUT_MAX: i32 = 600;
/// Unless `timeout=` says otherwise (`FUSE_DEFAULT_DAEMON_TIMEOUT`).
const TIMEOUT: u32 = 60;

/// What an update of the mount may not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each is an option's presence
pub struct Options {
    /// Users other than the daemon's may use it.
    pub allow_other: bool,
    /// Absolute symbolic links are relative to the mount point.
    pub push_symlinks_in: bool,
    /// The kernel checks permissions, by mode.
    pub default_permissions: bool,
    /// Any signal interrupts a request, not only `SIGKILL`.
    pub intr: bool,
    /// The most data in one READ.
    pub max_read: u32,
    /// Seconds a request waits; 0 for ever.
    pub timeout: u32,
    /// The daemon's error numbers are Linux's.
    pub linux_errnos: bool,
}

impl Options {
    /// Reads them, `get` giving an option's value (without its NUL) if it is there.
    pub fn parse<'a>(get: impl Fn(&[u8]) -> Option<&'a [u8]>) -> Self {
        let on = |name: &[u8]| get(name).is_some();
        Self {
            allow_other: on(b"allow_other"),
            push_symlinks_in: on(b"push_symlinks_in"),
            default_permissions: on(b"default_permissions"),
            intr: on(b"intr"),
            max_read: get(b"max_read=").and_then(number).unwrap_or(u32::MAX),
            // An `int` on FreeBSD, so what does not fit one is below the least, 0.
            timeout: get(b"timeout=").and_then(number).map_or(TIMEOUT, |n| {
                n.cast_signed().clamp(0, TIMEOUT_MAX).cast_unsigned()
            }),
            linux_errnos: get(b"linux_errnos")
                .and_then(number)
                .is_some_and(|n| n != 0),
        }
    }

    /// Reads what an update asks for: what it does not name is as before (`vfs_mergeopts`),
    /// unless it says `no` to it.
    #[must_use]
    pub fn updated<'a>(&self, get: impl Fn(&[u8]) -> Option<&'a [u8]>) -> Self {
        let new = Self::parse(&get);
        let on = |now: bool, was: bool, not: &[u8]| now || was && get(not).is_none();
        Self {
            allow_other: on(new.allow_other, self.allow_other, b"noallow_other"),
            push_symlinks_in: on(
                new.push_symlinks_in,
                self.push_symlinks_in,
                b"nopush_symlinks_in",
            ),
            default_permissions: on(
                new.default_permissions,
                self.default_permissions,
                b"nodefault_permissions",
            ),
            intr: on(new.intr, self.intr, b"nointr"),
            max_read: get(b"max_read=").map_or(self.max_read, |_| new.max_read),
            timeout: get(b"timeout=").map_or(self.timeout, |_| new.timeout),
            linux_errnos: get(b"linux_errnos").map_or(self.linux_errnos, |_| new.linux_errnos),
        }
    }

    /// Whether an update asking for `new` leaves everything as it is; `linux_errnos` is not
    /// looked at.
    #[must_use]
    pub fn unchanged_by(&self, new: &Self) -> bool {
        Self {
            linux_errnos: self.linux_errnos,
            ..*new
        } == *self
    }
}

/// A number as `sscanf("%u")` reads one: after blanks and a sign, the digits there are, modulo
/// 2^32; `None` without any.
#[must_use]
pub fn number(v: &[u8]) -> Option<u32> {
    let v = v.trim_ascii_start();
    let (negative, digits) = match v.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, v),
    };
    let mut n = None;
    for d in digits.iter().take_while(|d| d.is_ascii_digit()) {
        n = Some(
            n.unwrap_or(0u32)
                .wrapping_mul(10)
                .wrapping_add(u32::from(d - b'0')),
        );
    }
    n.map(|n| if negative { n.wrapping_neg() } else { n })
}
