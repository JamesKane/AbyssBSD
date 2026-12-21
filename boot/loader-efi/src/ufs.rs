// SPDX-License-Identifier: BSD-2-Clause
//! Files from UFS2 (P5.4), as FreeBSD's `loader.efi` reads the kernel
//! from the root partition: the disk the loader was loaded from (the one
//! whose device path the boot partition's extends) is searched for GPT
//! partitions of type `freebsd-ufs`, and the first holding the file
//! supplies it, unless the command line's `vfs.root.mountfrom` names one
//! of them (by GPT label or GUID): then that one is tried first, as
//! FreeBSD's loader takes a configured `rootdev` (a disk can hold another
//! FreeBSD, whose partition may come first). Other disks are not searched: FreeBSD's `find_currdev`
//! tries only the boot device's partitions (`try_boot_device_partitions`),
//! so a machine's own FreeBSD install is never picked up by a loader on a
//! USB stick.
//!
//! Metadata reads go through a small cache of recent blocks (an indirect
//! block is read again for each block it maps); file data is read run by
//! run (`bmap_run`) straight into the page-aligned destination.
//!
//! The one write is [`FileSystem::replace_start`]'s: bytes of a file that
//! are there already, changed in place, as FreeBSD's loader writes
//! (`stand/libsa/ufs.c`, `buf_write_file`). No metadata changes, so it
//! does not matter whether the file system is clean.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use efi::{Handle, SystemTable, raw};

use crate::kernel::Loaded;
use crate::{Error, tracked};

/// Blocks kept by the metadata cache.
const CACHED: usize = 8;
/// The most bytes one transfer reads.
const MAX_TRANSFER: usize = 1 << 20;

/// One `freebsd-ufs` partition, through its disk's Block I/O.
pub(crate) struct Partition<'a> {
    pub(crate) st: &'a SystemTable,
    pub(crate) bio: *mut raw::BlockIo,
    pub(crate) media: raw::BlockIoMedia,
    pub(crate) first_lba: u64,
    /// Blocks in the partition.
    pub(crate) blocks: u64,
    /// Recent metadata reads: offset, and the bytes.
    pub(crate) cache: RefCell<Vec<(u64, Vec<u8>)>>,
}

impl Partition<'_> {
    /// Reads whole blocks at byte `offset` of the partition into `buf`,
    /// which meets the media's alignment.
    pub(crate) fn read_into(&self, offset: u64, buf: &mut [u8]) -> Result<(), ufs::Error> {
        let bs = u64::from(self.media.block_size);
        let len = buf.len() as u64;
        if !offset.is_multiple_of(bs)
            || !len.is_multiple_of(bs)
            || (offset + len) / bs > self.blocks
        {
            return Err(ufs::Error::Io);
        }
        for (i, chunk) in buf.chunks_mut(MAX_TRANSFER).enumerate() {
            let at = offset + (i * MAX_TRANSFER) as u64;
            // SAFETY: `bio` is the firmware's live protocol for this disk.
            unsafe {
                self.st.read_blocks(
                    self.bio,
                    self.media.media_id,
                    self.first_lba + at / bs,
                    chunk,
                )
            }
            .map_err(|_| ufs::Error::Io)?;
        }
        Ok(())
    }
}

/// A heap buffer of `len` bytes aligned to `align` (a power of two),
/// as the firmware's `io_align` asks.
pub(crate) struct Aligned {
    raw: Vec<u8>,
    start: usize,
    len: usize,
}

impl Aligned {
    pub(crate) fn new(len: usize, align: usize) -> Self {
        let align = align.max(1);
        let raw = alloc::vec![0u8; len + align];
        let start = raw.as_ptr().align_offset(align).min(align);
        Self { raw, start, len }
    }

    pub(crate) fn bytes(&mut self) -> &mut [u8] {
        &mut self.raw[self.start..self.start + self.len]
    }
}

impl ufs::BlockIo for Partition<'_> {
    type Cx = ();

    fn read(
        &self,
        _: &(),
        offset: u64,
        len: usize,
        f: &mut dyn FnMut(&[u8]),
    ) -> Result<(), ufs::Error> {
        if let Some((_, b)) = self
            .cache
            .borrow()
            .iter()
            .find(|(o, b)| *o == offset && b.len() == len)
        {
            f(b);
            return Ok(());
        }
        let mut buf = Aligned::new(len, self.media.io_align as usize);
        self.read_into(offset, buf.bytes())?;
        let bytes = buf.bytes().to_vec();
        f(&bytes);
        let mut cache = self.cache.borrow_mut();
        if cache.len() == CACHED {
            cache.remove(0);
        }
        cache.push((offset, bytes));
        Ok(())
    }
}

/// Where a file system is, for the log and the root's name.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Origin {
    /// The disk's place in the firmware's order, and the partition's
    /// index in its GPT (1-based, as FreeBSD names `p1`).
    pub(crate) disk: usize,
    pub(crate) partition: u32,
    /// The partition's unique GUID (its `/dev/gptid/` name).
    pub(crate) guid: gpt::Guid,
    /// The partition's GPT label (its `/dev/gpt/` name), UTF-16 padded with zeros.
    pub(crate) label: [u16; gpt::NAME_UNITS],
}

impl Origin {
    /// Whether the root device `mountfrom` names this partition.
    pub(crate) fn named_by(&self, mountfrom: &str) -> bool {
        names(mountfrom, &self.label, self.guid)
    }
}

/// Whether the root device `mountfrom` (`vfs.root.mountfrom`: `ufs:/dev/gpt/LABEL` or
/// `ufs:/dev/gptid/GUID`) names the partition with GPT `label` and unique `guid`. The loader's
/// counterpart of FreeBSD's `rootdev`: a disk with more than one system boots the one named.
pub(crate) fn names(mountfrom: &str, label: &[u16], guid: gpt::Guid) -> bool {
    let Some(dev) = mountfrom.strip_prefix("ufs:") else {
        return false;
    };
    if let Some(want) = dev.strip_prefix("/dev/gpt/") {
        let units = label.iter().copied().take_while(|&u| u != 0);
        return !want.is_empty() && want.encode_utf16().eq(units);
    }
    dev.strip_prefix("/dev/gptid/")
        .is_some_and(|want| format!("{guid}").eq_ignore_ascii_case(want))
}

impl core::fmt::Display for Origin {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "disk {} partition {}", self.disk, self.partition)
    }
}

/// A UFS2 file system, and where it is.
pub(crate) struct FileSystem<'a> {
    pub(crate) origin: Origin,
    fs: ufs::Ufs<Partition<'a>>,
}

/// The disks on the same device path as `boot` (the loader's own partition, or a whole disk),
/// each as its whole-disk [`Partition`] and its place in the firmware's order (from 1).
pub(crate) fn disks(st: &SystemTable, boot: Handle) -> Vec<(usize, Partition<'_>)> {
    let mut out = Vec::new();
    let Some(boot_path) = st.device_path(boot) else {
        return out;
    };
    let Ok(handles) = st.handles_with::<raw::BlockIo>() else {
        return out;
    };
    let mut disk = 0;
    for &h in handles.handles() {
        let Ok(bio) = st.handle_protocol::<raw::BlockIo>(h) else {
            continue;
        };
        // SAFETY: firmware returned this protocol and its media.
        let media = unsafe { *(*bio).media };
        if media.logical_partition != 0 || media.media_present == 0 || media.block_size < 512 {
            continue;
        }
        if !st
            .device_path(h)
            .is_some_and(|disk| !disk.is_empty() && boot_path.starts_with(&disk))
        {
            continue;
        }
        disk += 1;
        out.push((
            disk,
            Partition {
                st,
                bio,
                media,
                first_lba: 0,
                blocks: media.last_block + 1,
                cache: RefCell::new(Vec::new()),
            },
        ));
    }
    out
}

/// The UFS2 file systems on the disk that `boot` (the loader's own
/// partition, or a whole disk) lies on.
pub(crate) fn file_systems(st: &SystemTable, boot: Handle) -> Vec<FileSystem<'_>> {
    let mut out = Vec::new();
    for (disk, whole) in disks(st, boot) {
        let block_size = whole.media.block_size;
        for (index, first_lba, blocks, guid, label) in partitions(&whole, gpt::types::FREEBSD_UFS) {
            let part = Partition {
                first_lba,
                blocks,
                cache: RefCell::new(Vec::new()),
                ..whole
            };
            if let Ok(fs) = ufs::Ufs::open(&(), part, block_size) {
                let origin = Origin {
                    disk,
                    partition: index,
                    guid,
                    label,
                };
                out.push(FileSystem { origin, fs });
            }
        }
    }
    out
}

/// The partitions of type `ty` of a disk's GPT: index, first block,
/// length in blocks, unique GUID, and label.
pub(crate) fn partitions(
    disk: &Partition<'_>,
    ty: gpt::Guid,
) -> Vec<(u32, u64, u64, gpt::Guid, [u16; gpt::NAME_UNITS])> {
    let bs = disk.media.block_size as usize;
    let mut header = Aligned::new(bs, disk.media.io_align as usize);
    if disk.read_into(bs as u64, header.bytes()).is_err() {
        return Vec::new();
    }
    let Ok(h) = gpt::PrimaryHeader::read(header.bytes()) else {
        return Vec::new();
    };
    let len = h.entries_len.next_multiple_of(bs);
    let mut entries = Aligned::new(len, disk.media.io_align as usize);
    if disk
        .read_into(h.entries_lba * bs as u64, entries.bytes())
        .is_err()
    {
        return Vec::new();
    }
    let Ok(table) = gpt::Table::from_parts(&h, entries.bytes()) else {
        return Vec::new();
    };
    table
        .partitions()
        .filter(|p| p.type_guid == ty)
        .map(|p| (p.index + 1, p.first_lba, p.sectors(), p.unique_guid, p.name))
        .collect()
}

impl FileSystem<'_> {
    /// The regular file at `path`.
    fn find(&self, path: &str) -> Option<ufs::Inode> {
        let (_, ip) = self.fs.namei(&(), path.as_bytes()).ok()??;
        (ip.kind() == ufs::Kind::Regular).then_some(ip)
    }

    /// Whether there is a regular file at `path`.
    pub(crate) fn has(&self, path: &str) -> bool {
        self.find(path).is_some()
    }

    /// The file at `path`, read into fresh pages.
    pub(crate) fn load(&self, path: &str) -> Option<Loaded> {
        load(self.fs.io().st, &self.fs, &self.find(path)?).ok()
    }

    /// The first `max` bytes of the file at `path`.
    pub(crate) fn read(&self, path: &str, max: usize) -> Option<Vec<u8>> {
        let ip = self.find(path)?;
        let mut buf = alloc::vec![0u8; usize::try_from(ip.size).unwrap_or(max).min(max)];
        let n = self.fs.read(&(), &ip, 0, &mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    }

    /// Changes the first bytes of the file at `path` from `old` to `new`,
    /// as long, on the disk: the one sector that holds them is written,
    /// and read again to see that it changed. Nothing is written unless
    /// the sector starts with `old`.
    pub(crate) fn replace_start<const N: usize>(
        &self,
        path: &str,
        old: &[u8; N],
        new: &[u8; N],
    ) -> Result<(), ufs::Error> {
        let part = self.fs.io();
        let ip = self.find(path).ok_or(ufs::Error::Io)?;
        let block = self.fs.bmap(&(), &ip, 0)?;
        if part.media.read_only != 0 || ip.size < N as u64 || block == 0 {
            return Err(ufs::Error::ReadOnly);
        }
        let at = block * u64::from(self.fs.superblock().fsize);
        let align = part.media.io_align as usize;
        let mut sector = Aligned::new(part.media.block_size as usize, align);
        part.read_into(at, sector.bytes())?;
        if !sector.bytes().starts_with(old) {
            return Err(ufs::Error::Io);
        }
        sector.bytes()[..N].copy_from_slice(new);
        // `read_into` found `at` to be a sector inside the partition.
        let lba = part.first_lba + at / u64::from(part.media.block_size);
        // SAFETY: `bio` is the firmware's live protocol for this disk.
        unsafe {
            part.st
                .write_blocks(part.bio, part.media.media_id, lba, sector.bytes())
        }
        .map_err(|_| ufs::Error::Io)?;
        part.cache.borrow_mut().clear();
        let mut now = Aligned::new(part.media.block_size as usize, align);
        part.read_into(at, now.bytes())?;
        if now.bytes() == sector.bytes() {
            Ok(())
        } else {
            Err(ufs::Error::Io)
        }
    }

    /// The root file system for a kernel that came from here
    /// (`vfs.root.mountfrom`): what `/etc/fstab` mounts on `/`, as
    /// FreeBSD's loader reads it, or else this file system by its
    /// partition's GUID.
    pub(crate) fn root_mount(&self) -> String {
        self.read("/etc/fstab", 64 * 1024)
            .and_then(|text| fstab_root(core::str::from_utf8(&text).ok()?))
            .unwrap_or_else(|| {
                let guid = format!("{}", self.origin.guid).to_ascii_lowercase();
                format!("ufs:/dev/gptid/{guid}")
            })
    }
}

/// `type:device` for the `/` line of an fstab (FreeBSD's loader
/// `getrootmount`): the first whose second field is `/`.
pub(crate) fn fstab_root(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or(""))
        .find_map(|l| {
            let mut f = l.split_ascii_whitespace();
            let (dev, on, kind) = (f.next()?, f.next()?, f.next()?);
            (on == "/").then(|| format!("{kind}:{dev}"))
        })
}

/// The whole of file `ip`, run by run, into pages allocated for it.
fn load(st: &SystemTable, fs: &ufs::Ufs<Partition<'_>>, ip: &ufs::Inode) -> Result<Loaded, Error> {
    let len = usize::try_from(ip.size).map_err(|_| Error::Kernel("file too large"))?;
    let sb = fs.superblock();
    let bsize = u64::from(sb.bsize);
    let fsize = u64::from(sb.fsize);
    // Whole blocks past the end, so each run reads straight in.
    let room = usize::try_from(ip.size.next_multiple_of(bsize))
        .map_err(|_| Error::Kernel("file too large"))?;
    let pages = room.div_ceil(4096).max(1);
    let phys = tracked::boot_data(st, pages).map_err(|s| Error::Efi("allocate file buffer", s))?;
    // SAFETY: freshly allocated pages, identity mapped, `pages * 4096`
    // bytes long.
    let buf = unsafe { core::slice::from_raw_parts_mut(phys as *mut u8, pages * 4096) };
    let part = fs.io();
    let blocks = ip.size.div_ceil(bsize);
    let max_run = (MAX_TRANSFER as u64 / bsize).max(1);
    let mut lbn = 0;
    while lbn < blocks {
        let (addr, run) = fs
            .bmap_run(&(), ip, lbn, max_run.min(blocks - lbn))
            .map_err(|_| Error::Kernel("UFS block map"))?;
        let start = usize::try_from(lbn * bsize).map_err(|_| Error::Kernel("file too large"))?;
        // Only the allocated fragments of the file's last block.
        let last = lbn + run - 1;
        let n = usize::try_from((run - 1) * bsize + u64::from(sb.block_size(ip.size, last)))
            .map_err(|_| Error::Kernel("file too large"))?;
        let out = &mut buf[start..start + n];
        if addr == 0 {
            out.fill(0);
        } else {
            part.read_into(addr * fsize, out)
                .map_err(|_| Error::Kernel("UFS read"))?;
        }
        lbn += run;
    }
    Ok(Loaded {
        phys: addr::PhysAddr::new(phys),
        len,
    })
}
