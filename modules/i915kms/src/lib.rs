// SPDX-License-Identifier: BSD-2-Clause
//! `i915kms.ko`: Intel graphics' driver as a loadable module (docs/drivers/modules.md §5.2), by the name
//! FreeBSD's `drm-kmod` gives it, so that `kld_list="i915kms"` in `rc.conf` loads it.
#![no_std]

module::module!(
    name: "i915kms",
    version: 1,
    drivers: [
        drmn_intel::DRIVER,
    ],
);
