// SPDX-License-Identifier: BSD-2-Clause
//! A pool the machine boots from (docs/storage/zfs.md §12): found on the disks by its name, and put in
//! the namespace as if loaded at boot; the first open of the root dataset loads it. Behavior
//! reference: sys/contrib/openzfs/module/os/freebsd/zfs/spa_os.c (`spa_generate_rootconf`,
//! `spa_import_rootpool`).

use alloc::format;
use alloc::sync::Arc;
use core::ffi::{c_char, c_int, c_void};

use abi::errno::Errno;
use sched::Sleepable;
use storage::Disk;

const VDEV_LABELS: c_int = 4;

// SAFETY: os_layer.c defines these with these signatures.
unsafe extern "C" {
    safe fn zfs_abyss_label_offset(psize: u64, label: c_int) -> u64;
    safe fn zfs_abyss_label_size() -> usize;
    fn zfs_abyss_root_probe(label: *const c_void, pool: *const c_char) -> u64;
    fn zfs_abyss_root_import(label: *const c_void, pool: *const c_char) -> c_int;
}

/// Imports the root pool `pool` from the newest label of any disk.
pub(crate) fn import(s: &Sleepable, pool: &str) -> Result<(), Errno> {
    let cname = format!("{pool}\0");
    let mut best: Option<(u64, Arc<Disk>, alloc::vec::Vec<u8>)> = None;
    for disk in storage::disk::all() {
        let ss = disk.sector_size() as usize;
        if ss == 0 || !ss.is_power_of_two() || disk.bytes() < (64 << 20) {
            continue;
        }
        let size = zfs_abyss_label_size().next_multiple_of(ss);
        for l in 0..VDEV_LABELS {
            let at = zfs_abyss_label_offset(disk.bytes(), l);
            let Ok(label) = disk.read(s, at, size) else {
                continue;
            };
            // SAFETY: `label` is at least `zfs_abyss_label_size()` bytes (the C reads its first bytes
            // only, as a `char` array, so alignment does not matter), and `cname` has exactly one
            // trailing NUL.
            let txg = unsafe { zfs_abyss_root_probe(label.as_ptr().cast(), cname.as_ptr().cast()) };
            if txg != 0 && best.as_ref().is_none_or(|(t, _, _)| txg > *t) {
                best = Some((txg, disk.clone(), label));
            }
        }
    }
    let (_, _, label) = best.ok_or(Errno::ENOENT)?;
    // SAFETY: as above, on the same label.
    let error = unsafe { zfs_abyss_root_import(label.as_ptr().cast(), cname.as_ptr().cast()) };
    if error != 0 {
        return Err(crate::zpl::zfsvfs::errno(error));
    }
    Ok(())
}
