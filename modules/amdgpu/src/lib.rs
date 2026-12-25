// SPDX-License-Identifier: BSD-2-Clause
//! `amdgpu.ko`: AMD GPUs' driver as a loadable module (docs/drivers/modules.md §5.2), by the name
//! FreeBSD's `drm-kmod` gives it, so that `kld_list="amdgpu"` in `rc.conf` loads it.
#![no_std]

module::module!(
    name: "amdgpu",
    version: 1,
    drivers: [
        drmn_amd::DRIVER,
    ],
    depends: ["drmn"],
);
