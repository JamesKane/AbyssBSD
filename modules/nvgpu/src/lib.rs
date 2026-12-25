// SPDX-License-Identifier: BSD-2-Clause
//! `nvgpu.ko`: NVIDIA GPUs' driver as a loadable module (docs/drivers/modules.md §5.2). Not named
//! `nvidia.ko`, which is NVIDIA's own driver's name in FreeBSD's ports.
#![no_std]

module::module!(
    name: "nvgpu",
    version: 1,
    drivers: [
        drmn_nvidia::DRIVER,
    ],
);
