// SPDX-License-Identifier: BSD-2-Clause
//! A pool: its labels, its newest uberblock, block reads, the meta object set and the DSL.

use crate::bp::Blkptr;
use crate::dmu::Dnode;
use crate::nvx::{self, List};
use crate::zap;
use crate::zpl::Fs;
use crate::{Device, Error, cksum, compress, le64};
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

const LABEL_SIZE: u64 = 256 << 10;
const VDEV_PHYS_OFFSET: u64 = 16 << 10;
const VDEV_PHYS_SIZE: usize = 112 << 10;
const UBERBLOCK_RING_OFFSET: u64 = 128 << 10;
const UBERBLOCK_RING: usize = 128 << 10;
/// The two front labels and the boot area: where block offsets start.
const LABEL_START: u64 = 4 << 20;
const ZEC_MAGIC: u64 = 0x0210_da7a_b10c_7a11;
const UBERBLOCK_MAGIC: u64 = 0x00ba_b10c;
/// Blocks kept in the cache: small ones only (metadata).
const CACHE_ENTRIES: usize = 96;
const CACHE_MAX_BLOCK: usize = 32 << 10;

/// Features whose presence is no obstacle to reading (a feature that is active in the pool but
/// that only a block of another kind needs is refused at the block).
const READABLE_FEATURES: &[&str] = &[
    "com.datto:bookmark_v2",
    "com.datto:resilver_defer",
    "com.delphix:async_destroy",
    "com.delphix:bookmark_written",
    "com.delphix:bookmarks",
    "com.delphix:device_removal",
    "com.delphix:embedded_data",
    "com.delphix:empty_bpobj",
    "com.delphix:enabled_txg",
    "com.delphix:extensible_dataset",
    "com.delphix:filesystem_limits",
    "com.delphix:head_errlog",
    "com.delphix:hole_birth",
    "com.delphix:livelist",
    "com.delphix:log_spacemap",
    "com.delphix:obsolete_counts",
    "com.delphix:spacemap_histogram",
    "com.delphix:spacemap_v2",
    "com.delphix:zpool_checkpoint",
    "com.joyent:multi_vdev_crash_dump",
    "com.klarasystems:vdev_zaps_v2",
    "org.freebsd:zstd_compress",
    "org.illumos:edonr",
    "org.illumos:lz4_compress",
    "org.illumos:sha512",
    "org.illumos:skein",
    "org.open-zfs:large_blocks",
    "org.openzfs:blake3",
    "org.openzfs:block_cloning",
    "org.zfsonlinux:allocation_classes",
    "org.zfsonlinux:large_dnode",
    "org.zfsonlinux:project_quota",
    "org.zfsonlinux:redacted_datasets",
    "org.zfsonlinux:redaction_bookmarks",
    "org.zfsonlinux:userobj_accounting",
    "org.openzfs:zilsaxattr",
    "org.zfsonlinux:zilsaxattr",
];

#[derive(Debug)]
struct CacheEntry {
    key: (u64, u64),
    data: Rc<Vec<u8>>,
}

/// An open pool.
pub struct Pool<'d> {
    devs: Vec<Box<dyn Device + 'd>>,
    name: String,
    guid: u64,
    txg: u64,
    mos: Dnode,
    cache: RefCell<Vec<CacheEntry>>,
}

impl core::fmt::Debug for Pool<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Pool")
            .field("name", &self.name)
            .field("guid", &self.guid)
            .field("txg", &self.txg)
            .finish()
    }
}

fn label_offsets(size: u64) -> [u64; 4] {
    let psize = size & !(LABEL_SIZE - 1);
    [
        0,
        LABEL_SIZE,
        psize.saturating_sub(2 * LABEL_SIZE),
        psize.saturating_sub(LABEL_SIZE),
    ]
}

/// Verifies a label-style block: SHA-256 with the embedded checksum standing for `offset`.
fn label_verify(block: &[u8], offset: u64) -> Result<(), Error> {
    let n = block.len();
    if n < 64 {
        return Err(Error::Corrupt("label block"));
    }
    let magic = le64(block, n - 40);
    if magic != ZEC_MAGIC {
        return Err(if magic.swap_bytes() == ZEC_MAGIC {
            Error::Unsupported("big-endian pool")
        } else {
            Error::Corrupt("label checksum magic")
        });
    }
    let want = [
        le64(block, n - 32),
        le64(block, n - 24),
        le64(block, n - 16),
        le64(block, n - 8),
    ];
    let mut copy = block.to_vec();
    copy[n - 32..n - 24].copy_from_slice(&offset.to_le_bytes());
    copy[n - 24..].fill(0);
    if cksum::sha256(&copy) == want {
        Ok(())
    } else {
        Err(Error::Checksum)
    }
}

impl<'d> Pool<'d> {
    /// Opens the pool on `devs` (the devices of one pool; others' labels are ignored).
    pub fn open(devs: Vec<Box<dyn Device + 'd>>) -> Result<Pool<'d>, Error> {
        // The newest valid configuration of any label.
        let mut best: Option<(u64, List)> = None;
        for d in &devs {
            if let Some((txg, cfg)) = newest_config(d.as_ref())
                && best.as_ref().is_none_or(|(t, _)| txg > *t)
            {
                best = Some((txg, cfg));
            }
        }
        let (txg, cfg) = best.ok_or(Error::NoPool)?;
        let guid = cfg.u64("pool_guid").ok_or(Error::Corrupt("pool_guid"))?;
        let name = String::from(cfg.str("name").ok_or(Error::Corrupt("pool name"))?);
        if let Some(f) = cfg.list("features_for_read") {
            for (n, _) in &f.0 {
                if !READABLE_FEATURES.contains(&n.as_str()) {
                    return Err(Error::Unsupported("a required pool feature"));
                }
            }
        }
        if cfg.u64("vdev_children").unwrap_or(1) > 1 {
            return Err(Error::Unsupported("several top-level vdevs"));
        }
        let tree = cfg.list("vdev_tree").ok_or(Error::Corrupt("vdev_tree"))?;
        match tree.str("type") {
            Some("disk") | Some("file") | Some("mirror") => {}
            Some("raidz") | Some("draid") => return Err(Error::Unsupported("RAID-Z")),
            _ => return Err(Error::Unsupported("vdev type")),
        }
        if tree.list("removing").is_some() {
            return Err(Error::Unsupported("device removal"));
        }
        let ashift = tree.u64("ashift").unwrap_or(9).clamp(9, 17) as u32;
        // Keep the devices of this pool.
        let mut mine = Vec::new();
        for d in devs {
            if newest_config(d.as_ref()).is_some_and(|(_, c)| c.u64("pool_guid") == Some(guid)) {
                mine.push(d);
            }
        }
        // The newest uberblock of the labels of every device.
        let mut ub: Option<(u64, u64, Blkptr)> = None;
        let slot = 1usize << ashift.max(10);
        for d in &mine {
            for base in label_offsets(d.size()) {
                let mut ring = vec![0u8; UBERBLOCK_RING];
                if d.read(base + UBERBLOCK_RING_OFFSET, &mut ring).is_err() {
                    continue;
                }
                for (k, s) in ring.chunks_exact(slot).enumerate() {
                    if le64(s, 0) != UBERBLOCK_MAGIC {
                        continue;
                    }
                    let at = base + UBERBLOCK_RING_OFFSET + (k * slot) as u64;
                    if label_verify(s, at).is_err() {
                        continue;
                    }
                    let (t, ts) = (le64(s, 16), le64(s, 32));
                    if ub.as_ref().is_none_or(|(bt, bts, _)| (t, ts) > (*bt, *bts))
                        && let Ok(bp) = Blkptr::parse(&s[40..])
                    {
                        ub = Some((t, ts, bp));
                    }
                }
            }
        }
        let (ub_txg, _, rootbp) = ub.ok_or(Error::Corrupt("no valid uberblock"))?;
        let mut pool = Pool {
            devs: mine,
            name,
            guid,
            txg: ub_txg.max(txg),
            mos: Dnode {
                dtype: 0,
                indblkshift: 0,
                nlevels: 0,
                bonustype: 0,
                blksz: 0,
                maxblkid: 0,
                bps: Vec::new(),
                bonus: Vec::new(),
                spill: None,
            },
            cache: RefCell::new(Vec::new()),
        };
        pool.mos = pool.objset_meta(&rootbp)?;
        Ok(pool)
    }

    /// The pool's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The pool's guid.
    pub fn guid(&self) -> u64 {
        self.guid
    }

    /// The transaction group of the uberblock read.
    pub fn txg(&self) -> u64 {
        self.txg
    }

    /// Reads the block `bp` points to: `lsize` bytes, checked and decompressed.
    pub fn read_bp(&self, bp: &Blkptr) -> Result<Vec<u8>, Error> {
        let lsize = bp.lsize();
        if bp.is_hole() {
            return Ok(vec![0; lsize]);
        }
        if bp.encrypted() {
            return Err(Error::Unsupported("encrypted blocks"));
        }
        if !bp.little_endian() {
            return Err(Error::Unsupported("big-endian blocks"));
        }
        if bp.embedded() {
            let payload = bp.embedded_payload()?;
            return compress::decompress(bp.compress(), &payload, lsize);
        }
        let key = (bp.cksum[0], bp.dva[0].offset);
        let cacheable = lsize <= CACHE_MAX_BLOCK;
        if cacheable
            && let Some(e) = self
                .cache
                .borrow()
                .iter()
                .find(|e| e.key == key && e.data.len() == lsize)
        {
            return Ok((*e.data).clone());
        }
        let psize = bp.psize();
        let mut last = Error::Io;
        let mut got = None;
        'copies: for dva in bp.dva.iter().filter(|d| !d.is_empty()) {
            if dva.gang {
                last = Error::Unsupported("gang blocks");
                continue;
            }
            if dva.vdev != 0 {
                last = Error::Unsupported("several top-level vdevs");
                continue;
            }
            for d in &self.devs {
                let mut buf = vec![0u8; psize];
                if let Err(e) = d.read(LABEL_START + dva.offset, &mut buf) {
                    last = e;
                    continue;
                }
                match cksum::verify(bp.checksum_kind(), &buf, &bp.cksum) {
                    Ok(()) => {
                        got = Some(buf);
                        break 'copies;
                    }
                    Err(e) => last = e,
                }
            }
        }
        let buf = got.ok_or(last)?;
        let data = compress::decompress(bp.compress(), &buf, lsize)?;
        if cacheable {
            let mut c = self.cache.borrow_mut();
            if c.len() >= CACHE_ENTRIES {
                c.remove(0);
            }
            c.push(CacheEntry {
                key,
                data: Rc::new(data.clone()),
            });
        }
        Ok(data)
    }

    /// The meta dnode of the object set at `bp`.
    pub(crate) fn objset_meta(&self, bp: &Blkptr) -> Result<Dnode, Error> {
        let os = self.read_bp(bp)?;
        Dnode::parse(os.get(..512).ok_or(Error::Corrupt("objset"))?)
    }

    /// Object `obj` of the object set whose meta dnode is `meta`.
    pub(crate) fn object(&self, meta: &Dnode, obj: u64) -> Result<Dnode, Error> {
        let at = obj
            .checked_mul(512)
            .ok_or(Error::Corrupt("object number"))?;
        let mut slot = vec![0u8; 512];
        meta.read(self, at, &mut slot)?;
        let extra = slot[12] as usize;
        if extra > 0 {
            slot.resize(512 * (1 + extra), 0);
            meta.read(self, at, &mut slot)?;
        }
        Dnode::parse(&slot)
    }

    /// Object `obj` of the meta object set.
    fn mos_object(&self, obj: u64) -> Result<Dnode, Error> {
        self.object(&self.mos, obj)
    }

    /// A value of the object directory (object 1).
    fn directory_value(&self, name: &str) -> Result<u64, Error> {
        let dir = self.mos_object(1)?;
        zap::lookup(self, &dir, name)?
            .and_then(|v| v.ints.first().copied())
            .ok_or(Error::NotFound)
    }

    /// The dataset object of a DSL directory's head.
    fn dir_head(&self, dir: &Dnode) -> Result<u64, Error> {
        Ok(le64(&dir.bonus, 8))
    }

    /// The DSL directory object named by `path` (`pool/ROOT/default`).
    fn dir_of(&self, path: &str) -> Result<u64, Error> {
        let mut parts = path.split('/');
        if parts.next() != Some(self.name.as_str()) {
            return Err(Error::NotFound);
        }
        let mut obj = self.directory_value("root_dataset")?;
        for comp in parts {
            if comp.is_empty() {
                return Err(Error::NotFound);
            }
            let dir = self.mos_object(obj)?;
            let child = self.mos_object(le64(&dir.bonus, 32))?;
            obj = zap::lookup(self, &child, comp)?
                .and_then(|v| v.ints.first().copied())
                .ok_or(Error::NotFound)?;
        }
        Ok(obj)
    }

    /// The names of the datasets directly under `path` (`pool/ROOT`).
    pub fn children(&self, path: &str) -> Result<Vec<String>, Error> {
        let dir = self.mos_object(self.dir_of(path)?)?;
        let child = self.mos_object(le64(&dir.bonus, 32))?;
        let mut v: Vec<String> = zap::list(self, &child)?
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| !n.starts_with('$'))
            .collect();
        v.sort();
        Ok(v)
    }

    /// The full name of the DSL directory object `obj`.
    fn dir_name(&self, obj: u64) -> Result<String, Error> {
        let mut parts: Vec<String> = Vec::new();
        let mut cur = obj;
        for _ in 0..32 {
            let dir = self.mos_object(cur)?;
            let parent = le64(&dir.bonus, 16);
            if parent == 0 {
                parts.push(self.name.clone());
                parts.reverse();
                return Ok(parts.join("/"));
            }
            let pdir = self.mos_object(parent)?;
            let kids = self.mos_object(le64(&pdir.bonus, 32))?;
            let entry = zap::list(self, &kids)?
                .into_iter()
                .find(|(_, v)| v.ints.first() == Some(&cur))
                .ok_or(Error::Corrupt("dsl directory not in its parent"))?;
            parts.push(entry.0);
            cur = parent;
        }
        Err(Error::Corrupt("dsl directory depth"))
    }

    /// The pool's `bootfs` property: the dataset's name, if set.
    pub fn bootfs(&self) -> Result<Option<String>, Error> {
        let props = match self.directory_value("pool_props") {
            Ok(o) => self.mos_object(o)?,
            Err(Error::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some(v) = zap::lookup(self, &props, "bootfs")? else {
            return Ok(None);
        };
        let ds_obj = *v.ints.first().ok_or(Error::Corrupt("bootfs"))?;
        if ds_obj == 0 {
            return Ok(None);
        }
        let ds = self.mos_object(ds_obj)?;
        Ok(Some(self.dir_name(le64(&ds.bonus, 0))?))
    }

    /// The file system of the dataset `name` (`pool/ROOT/default`), at the pool's newest state.
    pub fn fs(&self, name: &str) -> Result<Fs<'_, 'd>, Error> {
        let dir = self.mos_object(self.dir_of(name)?)?;
        let ds = self.mos_object(self.dir_head(&dir)?)?;
        let bp = Blkptr::parse(ds.bonus.get(128..).ok_or(Error::Corrupt("dataset bonus"))?)?;
        let meta = self.objset_meta(&bp)?;
        Fs::open(self, meta)
    }
}

/// The configuration of the label with the highest transaction group on `d`.
fn newest_config(d: &dyn Device) -> Option<(u64, List)> {
    let mut best: Option<(u64, List)> = None;
    for base in label_offsets(d.size()) {
        let mut buf = vec![0u8; VDEV_PHYS_SIZE];
        if d.read(base + VDEV_PHYS_OFFSET, &mut buf).is_err() {
            continue;
        }
        if label_verify(&buf, base + VDEV_PHYS_OFFSET).is_err() {
            continue;
        }
        let Ok(cfg) = nvx::unpack(&buf) else { continue };
        let txg = cfg.u64("txg").unwrap_or(0);
        if best.as_ref().is_none_or(|(t, _)| txg > *t) {
            best = Some((txg, cfg));
        }
    }
    best
}
