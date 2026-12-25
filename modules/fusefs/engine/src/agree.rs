// SPDX-License-Identifier: BSD-2-Clause
//! INIT, the first exchange: what the kernel offers and what the two sides then keep to.
//!
//! Behavior reference: `fuse_internal_send_init` and `fuse_internal_init_callback` of
//! sys/fs/fuse/fuse_internal.c, release/15.2.0.

use abi::errno::Errno;

use crate::wire::{Fields, Op, Request, VERSION, Version, Who};

const ASYNC_READ: u32 = 1 << 0;
const POSIX_LOCKS: u32 = 1 << 1;
const EXPORT_SUPPORT: u32 = 1 << 4;
const BIG_WRITES: u32 = 1 << 5;
const WRITEBACK_CACHE: u32 = 1 << 16;
const NO_OPEN_SUPPORT: u32 = 1 << 17;
const NO_OPENDIR_SUPPORT: u32 = 1 << 24;
const SETXATTR_EXT: u32 = 1 << 29;

/// The buffer cache's largest block (`maxbcachebuf`): what is read ahead at most, and `f_iosize`.
pub const BLOCK: u32 = 65536;

/// How a file's data is cached (`enum fuse_data_cache_mode`, `vfs.fusefs.data_cache_mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheMode {
    Uncached,
    WriteThrough,
    WriteBack,
}

/// What the daemon's answer settles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Agreed {
    pub version: Version,
    /// The most data in one WRITE.
    pub max_write: u32,
    /// Blocks read ahead.
    pub readahead: u32,
    pub cache: CacheMode,
    /// The granularity of the daemon's times, in nanoseconds.
    pub time_gran: u32,
    pub async_read: bool,
    pub posix_locks: bool,
    /// It can look up `.` and `..`.
    pub lookup_dot: bool,
    /// SETXATTR's longer form.
    pub setxattr_ext: bool,
    /// The operations a daemon of its version cannot know ([`Op::bit`]).
    pub unknown: u64,
}

/// The kernel's INIT.
///
/// # Errors
/// `ENOMEM`.
pub fn request(who: Who) -> Result<Request, Errno> {
    Ok(Request::new(Op::Init, 0, who, 16)?
        .u32(VERSION.major)
        .u32(VERSION.minor)
        .u32(BLOCK)
        .u32(
            ASYNC_READ
                | POSIX_LOCKS
                | EXPORT_SUPPORT
                | BIG_WRITES
                | WRITEBACK_CACHE
                | NO_OPEN_SUPPORT
                | NO_OPENDIR_SUPPORT
                | SETXATTR_EXT,
        ))
}

impl Agreed {
    /// Reads the daemon's answer; `default` is the cache mode for one too old to say.
    ///
    /// # Errors
    /// `EPROTONOSUPPORT` before 7.4; `EINVAL` for the short form from a daemon that should know
    /// the longer ones.
    pub fn parse(body: &[u8], default: CacheMode) -> Result<Self, Errno> {
        let mut f = Fields::new(body);
        let version = Version {
            major: f.u32(),
            minor: f.u32(),
        };
        if !version.has(4) {
            return Err(Errno::EPROTONOSUPPORT);
        }
        let long = matches!(body.len(), 24 | 64);
        if version.has(5) && !long {
            return Err(Errno::EINVAL);
        }
        let readahead = f.u32();
        let flags = if version.has(5) { f.u32() } else { 0 };
        let _background = (f.u16(), f.u16());
        let max_write = if version.has(5) { f.u32() } else { 4096 };
        let gran = f.u32();
        let mut unknown = 0;
        for (minor, op) in [
            (7, Op::Interrupt),
            (8, Op::Bmap),
            (8, Op::Destroy),
            (19, Op::Fallocate),
            (24, Op::Lseek),
            (28, Op::CopyFileRange),
        ] {
            if !version.has(minor) {
                unknown |= op.bit();
            }
        }
        Ok(Self {
            version,
            max_write,
            readahead: if version.has(6) { readahead / BLOCK } else { 0 },
            cache: if !version.has(23) {
                default
            } else if flags & WRITEBACK_CACHE != 0 {
                CacheMode::WriteBack
            } else {
                CacheMode::WriteThrough
            },
            time_gran: if version.has(23) && (1..=1_000_000_000).contains(&gran) {
                gran
            } else {
                1
            },
            async_read: flags & ASYNC_READ != 0,
            posix_locks: flags & POSIX_LOCKS != 0,
            lookup_dot: flags & EXPORT_SUPPORT != 0,
            setxattr_ext: version.has(33) && flags & SETXATTR_EXT != 0,
            unknown,
        })
    }
}
