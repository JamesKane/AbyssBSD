// SPDX-License-Identifier: BSD-2-Clause
//! ZFS pools as the loader reads them (docs/storage/zfs.md): the `freebsd-zfs` partitions of the
//! loader's disk, each opened as a pool by `lib/fs/zfs-boot`, the boot environment chosen as
//! FreeBSD's loader chooses it (the pool's `bootfs`), and files read from it into pages the
//! kernel keeps.

#![allow(
    clippy::cast_possible_truncation,
    reason = "the loader runs on 64-bit machines, and each size is bounded by a transfer"
)]

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use efi::{Console, Handle, SystemTable};
use zfs_boot::{Device, Error as ZfsError, Fs, Kind, Pool};

use crate::kernel::Loaded;
use crate::ufs::{self, Aligned, Origin, Partition};
use crate::{Error, geli, tracked};

/// The most bytes one firmware transfer reads.
const MAX_TRANSFER: usize = 1 << 20;

/// A `freebsd-zfs` partition as the reader's device.
struct Part<'a>(Partition<'a>);

impl Device for Part<'_> {
    fn size(&self) -> u64 {
        self.0.blocks * u64::from(self.0.media.block_size)
    }

    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), ZfsError> {
        let bs = u64::from(self.0.media.block_size);
        let end = offset.checked_add(buf.len() as u64).ok_or(ZfsError::Io)?;
        // Reads lie within the partition (and the rounding below cannot overflow).
        if end > self.size() {
            return Err(ZfsError::Io);
        }
        let first = offset / bs * bs;
        let last = end.next_multiple_of(bs);
        let mut done = 0u64;
        while first + done < last {
            let n = ((last - first - done) as usize).min(MAX_TRANSFER);
            let mut tmp = Aligned::new(n, self.0.media.io_align as usize);
            self.0
                .read_into(first + done, tmp.bytes())
                .map_err(|_| ZfsError::Io)?;
            // The part of this transfer that is wanted.
            let lo = offset.max(first + done);
            let hi = end.min(first + done + n as u64);
            if lo < hi {
                let from = (lo - first - done) as usize;
                let to = (lo - offset) as usize;
                let len = (hi - lo) as usize;
                buf[to..to + len].copy_from_slice(&tmp.bytes()[from..from + len]);
            }
            done += n as u64;
        }
        Ok(())
    }
}

/// A pool found, and where.
pub(crate) struct Found<'a> {
    pub(crate) origin: Origin,
    pub(crate) pool: Pool<'a>,
}

/// The pools on the `freebsd-zfs` partitions of the disk that `boot` lies on, one entry per pool.
/// A partition that is GELI for boot is unlocked first (`keys`; the prompts on `con`).
pub(crate) fn pools<'a>(
    st: &'a SystemTable,
    boot: Handle,
    keys: &mut geli::Keys,
    con: &mut Console<'_>,
) -> Vec<Found<'a>> {
    let mut out: Vec<Found<'_>> = Vec::new();
    for (disk, whole) in ufs::disks(st, boot) {
        for (index, first_lba, blocks, guid, label) in
            ufs::partitions(&whole, gpt::types::FREEBSD_ZFS)
        {
            let part = Partition {
                first_lba,
                blocks,
                cache: core::cell::RefCell::new(Vec::new()),
                ..whole
            };
            let sector = part.media.block_size;
            let name = format!("disk{disk}p{index}");
            let device: Box<dyn Device + '_> =
                match geli::open(st, con, &name, Part(part), sector, keys) {
                    geli::Opened::Plain(p) => Box::new(p),
                    geli::Opened::Eli(e) => e,
                    geli::Opened::Locked => continue,
                };
            let Ok(pool) = Pool::open(alloc::vec![device]) else {
                continue;
            };
            if out.iter().any(|f| f.pool.guid() == pool.guid()) {
                continue;
            }
            out.push(Found {
                origin: Origin {
                    disk,
                    partition: index,
                    guid,
                    label,
                },
                pool,
            });
        }
    }
    out
}

impl Found<'_> {
    /// The boot environment to use: the pool's `bootfs`, else `POOL/ROOT/default`; and the others
    /// there are, for the log.
    pub(crate) fn boot_environment(
        &self,
        asked: Option<&str>,
        con: &mut Console<'_>,
    ) -> Option<String> {
        let name = self.pool.name();
        let root = format!("{name}/ROOT");
        let others = self.pool.children(&root).unwrap_or_default();
        let chosen = match (asked, self.pool.bootfs()) {
            // `vfs.root.mountfrom=zfs:POOL/ROOT/BE`, from the command line, names the
            // environment (FreeBSD's loader takes `currdev`/`vfs.root.mountfrom` likewise).
            (Some(be), _) if be.strip_prefix(name).is_some_and(|r| r.starts_with('/')) => {
                String::from(be)
            }
            // Another pool's environment was asked for.
            (Some(_), _) => return None,
            (_, Ok(Some(b))) => b,
            _ => format!("{root}/default"),
        };
        let _ = writeln!(
            con,
            "loader: pool {name} ({}): boot environment {chosen}; in {root}: {}",
            self.origin,
            others.join(" ")
        );
        Some(chosen)
    }
}

/// Reads the file at `path` of `fs` into pages the kernel keeps.
pub(crate) fn load(st: &SystemTable, fs: &Fs<'_, '_>, path: &str) -> Option<Loaded> {
    let node = fs.lookup(path).ok().filter(|n| n.kind == Kind::File)?;
    read_node(st, fs, &node).ok()
}

fn read_node(st: &SystemTable, fs: &Fs<'_, '_>, node: &zfs_boot::Node) -> Result<Loaded, Error> {
    let len = usize::try_from(node.size).map_err(|_| Error::Kernel("file too large"))?;
    let pages = len.div_ceil(4096).max(1);
    let phys = tracked::boot_data(st, pages).map_err(|s| Error::Efi("allocate file buffer", s))?;
    // SAFETY: freshly allocated, non-null, identity-mapped pages that only this function
    // refers to (recorded as boot data by range alone), `pages * 4096` bytes long.
    let buf = unsafe { core::slice::from_raw_parts_mut(phys as *mut u8, pages * 4096) };
    buf.fill(0);
    let mut done = 0;
    while done < len {
        let n = fs
            .read(node, done as u64, &mut buf[done..len])
            .map_err(|_| Error::Kernel("ZFS read"))?;
        if n == 0 {
            return Err(Error::Kernel("ZFS short read"));
        }
        done += n;
    }
    Ok(Loaded {
        phys: addr::PhysAddr::new(phys),
        len,
    })
}

/// The first `max` bytes of the file at `path`.
pub(crate) fn read(fs: &Fs<'_, '_>, path: &str, max: usize) -> Option<Vec<u8>> {
    let node = fs.lookup(path).ok().filter(|n| n.kind == Kind::File)?;
    let mut buf = alloc::vec![0u8; usize::try_from(node.size).unwrap_or(max).min(max)];
    let n = fs.read(&node, 0, &mut buf).ok()?;
    buf.truncate(n);
    Some(buf)
}
