// SPDX-License-Identifier: BSD-2-Clause
//! A read-only reader of OpenZFS pools, for the boot loader (docs/storage/zfs.md).
//!
//! It reads what a ZFS root needs: the vdev labels and the newest uberblock, the block tree with
//! its checksums and decompression, the meta object set and the DSL's directories and datasets,
//! ZAP objects (micro and fat), and the ZPL (system-attribute and old-style znodes). It reads
//! pools of one disk or one mirror. It writes nothing.
//!
//! What it cannot read it refuses with [`Error::Unsupported`] and a name: RAID-Z, several
//! top-level vdevs, big-endian pools, gang blocks, `gzip`/`zstd` blocks, the checksums nothing
//! here computes, encryption. Nothing in it panics on bad input: every length is checked.
//!
//! Written from the on-disk format (OpenZFS's `spa.h`, `dmu.h`, `zap_impl.h`, `sa_impl.h`
//! documentation); FreeBSD's `stand/libsa/zfs` is the behavior reference.

#![no_std]
#![forbid(unsafe_code)]
#![allow(
    clippy::cast_possible_truncation,
    reason = "the loader and the kernel run on 64-bit machines only"
)]

extern crate alloc;

mod bp;
mod cksum;
mod compress;
mod dmu;
mod nvx;
mod pool;
mod zap;
mod zpl;

#[cfg(test)]
mod tests;

pub use bp::{Blkptr, Dva};
pub use dmu::Dnode;
pub use pool::Pool;
pub use zpl::{Fs, Kind, Node};

use alloc::boxed::Box;

/// Why a read failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The device failed or the offset is past its end.
    Io,
    /// No pool label on the devices.
    NoPool,
    /// A checksum did not match on every copy.
    Checksum,
    /// The structure is inconsistent (the string says where).
    Corrupt(&'static str),
    /// A feature or layout this reader does not read (the string names it).
    Unsupported(&'static str),
    /// No such name.
    NotFound,
    /// A path component that is not a directory.
    NotDir,
    /// A directory where a file was needed.
    IsDir,
    /// More than eight symbolic links in a path.
    Loop,
    /// A file too large to hold in memory here.
    TooBig,
}

/// A device the pool is on (a partition, an image).
pub trait Device {
    /// Its size in bytes.
    fn size(&self) -> u64;
    /// Reads `buf.len()` bytes at `offset`.
    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error>;
}

impl<D: Device + ?Sized> Device for Box<D> {
    fn size(&self) -> u64 {
        (**self).size()
    }
    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), Error> {
        (**self).read(offset, buf)
    }
}

/// Little-endian reads that cannot run past the slice (an out-of-range read gives zero).
pub(crate) fn le64(b: &[u8], at: usize) -> u64 {
    match b.get(at..at.wrapping_add(8)) {
        Some(s) => u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
        None => 0,
    }
}

pub(crate) fn le32(b: &[u8], at: usize) -> u32 {
    match b.get(at..at.wrapping_add(4)) {
        Some(s) => u32::from_le_bytes([s[0], s[1], s[2], s[3]]),
        None => 0,
    }
}

pub(crate) fn le16(b: &[u8], at: usize) -> u16 {
    match b.get(at..at.wrapping_add(2)) {
        Some(s) => u16::from_le_bytes([s[0], s[1]]),
        None => 0,
    }
}
