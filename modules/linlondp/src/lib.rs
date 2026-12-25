// SPDX-License-Identifier: BSD-2-Clause
//! `linlondp.ko`: the CIX Sky1's display as a loadable module (docs/drivers/modules.md §5.2): the
//! display processor, the DisplayPort transmitters, and their combo PHYs, which only the
//! transmitters use.
#![no_std]

module::module!(
    name: "linlondp",
    version: 1,
    drivers: [
        sky1_usbdp_phy::acpi_driver::DRIVER,
        sky1_dp::DRIVER,
        linlondp::komeda::DRIVER,
    ],
    depends: ["drmn"],
);
