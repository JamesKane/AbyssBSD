// SPDX-License-Identifier: BSD-2-Clause
//! The records in a module file that name it and say which devices it drives (FreeBSD's
//! `sys/module.h`: `modmetadata_set`), from which `linker.hints` is written and `devmatch(8)`
//! chooses a module to load (docs/drivers/modules.md §8.2). They are made at compile time from the
//! drivers' match tables, so the two cannot differ.

use core::ffi::c_void;
use core::ptr;

use bus::{Ids, VGA_CHILD_AMD, VGA_CHILD_INTEL, VGA_CHILD_NVIDIA};

/// A record of the module's name.
pub const MDT_MODULE: i32 = 2;
/// A record of its version.
pub const MDT_VERSION: i32 = 3;
/// A record of the devices it drives on one bus.
pub const MDT_PNP_INFO: i32 = 4;
/// The device id that matches any (`V16` in a table's description).
pub const ANY: u16 = 0xffff;
/// The longest ACPI ID, with its terminating zero.
pub const HID_LEN: usize = 16;

/// `struct mod_metadata`.
#[derive(Debug)]
#[repr(C)]
pub struct Metadata {
    version: i32,
    kind: i32,
    data: *const c_void,
    name: *const u8,
}

// SAFETY: every pointer is to a static nothing writes.
unsafe impl Sync for Metadata {}

impl Metadata {
    /// A record of kind `kind` with `data`, under `name` (zero-terminated).
    #[must_use]
    pub const fn new(kind: i32, data: *const c_void, name: &'static [u8]) -> Self {
        Self {
            version: 1,
            kind,
            data,
            name: name.as_ptr(),
        }
    }
}

/// `struct mod_pnp_match_info`.
#[derive(Debug)]
#[repr(C)]
pub struct PnpInfo {
    description: *const u8,
    bus: *const u8,
    table: *const c_void,
    entry_len: i32,
    entries: i32,
}

// SAFETY: every pointer is to a static nothing writes.
unsafe impl Sync for PnpInfo {}

impl PnpInfo {
    /// The `entries` entries at `table`, of `entry_len` bytes each, laid out as `description`
    /// says, on `bus` (both strings zero-terminated).
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a driver's table is a few entries of a few bytes"
    )]
    pub const fn new(
        description: &'static [u8],
        bus: &'static [u8],
        table: *const c_void,
        entry_len: usize,
        entries: usize,
    ) -> Self {
        Self {
            description: description.as_ptr(),
            bus: bus.as_ptr(),
            table,
            entry_len: entry_len as i32,
            entries: entries as i32,
        }
    }
}

/// The layout of [`PciEntry`].
pub const PCI_DESCRIPTION: &[u8] = b"U16:vendor;V16:device;\0";
/// The layout of an ACPI table: a pointer to the ID.
pub const ACPI_DESCRIPTION: &[u8] = b"Z:_HID;\0";

/// One device of a PCI or `vgapci` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct PciEntry {
    /// The vendor.
    pub vendor: u16,
    /// The device, or [`ANY`].
    pub device: u16,
}

/// Pointers a static may hold.
#[derive(Debug)]
#[repr(transparent)]
pub struct Pointers<T, const N: usize>(pub [*const T; N]);

// SAFETY: they point at statics nothing writes.
unsafe impl<T, const N: usize> Sync for Pointers<T, N> {}

/// The table of PCI devices `drivers` name, its length first: entries past it are unused. A
/// driver that matches by class alone names no vendor and has no entry.
#[must_use]
pub const fn pci<const N: usize>(drivers: &[Ids]) -> (usize, [PciEntry; N]) {
    let mut out = [PciEntry {
        vendor: 0,
        device: 0,
    }; N];
    let (mut n, mut i) = (0, 0);
    while i < drivers.len() {
        if let Ids::Pci(ids) = drivers[i] {
            let mut j = 0;
            while j < ids.len() {
                if let (Some(vendor), device) = ids[j].ids() {
                    if n < N {
                        out[n] = PciEntry {
                            vendor,
                            device: match device {
                                Some(d) => d,
                                None => ANY,
                            },
                        };
                    }
                    n += 1;
                }
                j += 1;
            }
        }
        i += 1;
    }
    (n, out)
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The graphics cards `drivers` drive as `vgapci`'s children, as [`pci`] gives them.
#[must_use]
pub const fn vga<const N: usize>(drivers: &[Ids]) -> (usize, [PciEntry; N]) {
    let mut out = [PciEntry {
        vendor: 0,
        device: 0,
    }; N];
    let (mut n, mut i) = (0, 0);
    while i < drivers.len() {
        if let Ids::Nexus(classes) = drivers[i] {
            let mut j = 0;
            while j < classes.len() {
                let known = [VGA_CHILD_AMD, VGA_CHILD_INTEL, VGA_CHILD_NVIDIA];
                let mut k = 0;
                while k < known.len() {
                    if same(classes[j], known[k].0) {
                        if n < N {
                            out[n] = PciEntry {
                                vendor: known[k].1,
                                device: ANY,
                            };
                        }
                        n += 1;
                    }
                    k += 1;
                }
                j += 1;
            }
        }
        i += 1;
    }
    (n, out)
}

/// The ACPI IDs `drivers` name, zero-terminated, as [`pci`] gives them.
#[must_use]
pub const fn acpi<const N: usize>(drivers: &[Ids]) -> (usize, [[u8; HID_LEN]; N]) {
    let mut out = [[0; HID_LEN]; N];
    let (mut n, mut i) = (0, 0);
    while i < drivers.len() {
        if let Ids::Acpi(ids) = drivers[i] {
            let mut j = 0;
            while j < ids.len() {
                let hid = ids[j].hid().as_bytes();
                assert!(
                    hid.len() < HID_LEN,
                    "an ACPI ID longer than the table holds"
                );
                if n < N {
                    let mut c = 0;
                    while c < hid.len() {
                        out[n][c] = hid[c];
                        c += 1;
                    }
                }
                n += 1;
                j += 1;
            }
        }
        i += 1;
    }
    (n, out)
}

/// The first `N` of `from`.
#[must_use]
pub const fn first<T: Copy, const N: usize, const M: usize>(from: &[T; M], blank: T) -> [T; N] {
    let mut out = [blank; N];
    let mut i = 0;
    while i < N {
        out[i] = from[i];
        i += 1;
    }
    out
}

/// A pointer to each of `ids`, the entries of an ACPI table.
#[must_use]
pub const fn pointers<const N: usize>(ids: &'static [[u8; HID_LEN]; N]) -> Pointers<u8, N> {
    let mut out = [ptr::null(); N];
    let mut i = 0;
    while i < N {
        out[i] = ids[i].as_ptr();
        i += 1;
    }
    Pointers(out)
}

/// The `N` records of `all` that `keep` marks, in order.
#[must_use]
pub const fn kept<const N: usize, const M: usize>(
    all: [&'static Metadata; M],
    keep: [bool; M],
) -> Pointers<Metadata, N> {
    let mut out = [ptr::null(); N];
    let (mut n, mut i) = (0, 0);
    while i < M {
        if keep[i] {
            out[n] = ptr::from_ref(all[i]);
            n += 1;
        }
        i += 1;
    }
    assert!(n == N);
    Pointers(out)
}

/// The records of a module named `$name`, of version `$version`, with the drivers `$driver`:
/// part of [`module!`](crate::module).
#[macro_export]
#[doc(hidden)]
macro_rules! pnp_records {
    ($name:literal, $version:literal, [$($driver:expr),*]) => {
        const _: () = {
            use ::core::ffi::c_void;
            use ::core::ptr;
            use $crate::pnp::{self, Metadata, PciEntry, PnpInfo, Pointers};

            const IDS: [::bus::Ids; <[&str]>::len(&[$(stringify!($driver)),*])] =
                [$($driver.ids),*];
            const NONE: PciEntry = PciEntry { vendor: 0, device: 0 };
            const PCI: usize = pnp::pci::<0>(&IDS).0;
            const VGA: usize = pnp::vga::<0>(&IDS).0;
            const ACPI: usize = pnp::acpi::<0>(&IDS).0;

            static PCI_TABLE: [PciEntry; PCI] = pnp::first(&pnp::pci::<PCI>(&IDS).1, NONE);
            static VGA_TABLE: [PciEntry; VGA] = pnp::first(&pnp::vga::<VGA>(&IDS).1, NONE);
            static HIDS: [[u8; pnp::HID_LEN]; ACPI] = pnp::acpi::<ACPI>(&IDS).1;
            static ACPI_TABLE: Pointers<u8, ACPI> = pnp::pointers(&HIDS);

            static PCI_INFO: PnpInfo = PnpInfo::new(
                pnp::PCI_DESCRIPTION,
                b"pci\0",
                ptr::from_ref(&PCI_TABLE).cast(),
                size_of::<PciEntry>(),
                PCI,
            );
            static VGA_INFO: PnpInfo = PnpInfo::new(
                pnp::PCI_DESCRIPTION,
                b"vgapci\0",
                ptr::from_ref(&VGA_TABLE).cast(),
                size_of::<PciEntry>(),
                VGA,
            );
            static ACPI_INFO: PnpInfo = PnpInfo::new(
                pnp::ACPI_DESCRIPTION,
                b"acpi\0",
                ptr::from_ref(&ACPI_TABLE).cast(),
                size_of::<*const u8>(),
                ACPI,
            );
            static VERSION: i32 = $version;

            const NAME: &[u8] = concat!($name, "\0").as_bytes();
            static MODULE: Metadata = Metadata::new(pnp::MDT_MODULE, ptr::null::<c_void>(), NAME);
            static MODULE_VERSION: Metadata =
                Metadata::new(pnp::MDT_VERSION, ptr::from_ref(&VERSION).cast(), NAME);
            static PCI_PNP: Metadata = Metadata::new(
                pnp::MDT_PNP_INFO,
                ptr::from_ref(&PCI_INFO).cast(),
                b"pci\0",
            );
            static VGA_PNP: Metadata = Metadata::new(
                pnp::MDT_PNP_INFO,
                ptr::from_ref(&VGA_INFO).cast(),
                b"vgapci\0",
            );
            static ACPI_PNP: Metadata = Metadata::new(
                pnp::MDT_PNP_INFO,
                ptr::from_ref(&ACPI_INFO).cast(),
                b"acpi\0",
            );

            const RECORDS: usize =
                2 + (PCI > 0) as usize + (VGA > 0) as usize + (ACPI > 0) as usize;

            // The linker names the section's ends `__start_` and `__stop_`, which are how
            // `kldxref` finds the records.
            #[unsafe(link_section = "set_modmetadata_set")]
            #[used]
            static SET: Pointers<Metadata, RECORDS> = pnp::kept(
                [&MODULE, &MODULE_VERSION, &PCI_PNP, &VGA_PNP, &ACPI_PNP],
                [true, true, PCI > 0, VGA > 0, ACPI > 0],
            );
        };
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use devtree::ids::{AcpiId, PciId};

    #[test]
    fn a_graphics_drivers_class_names_its_vendors_cards() {
        const IDS: [Ids; 1] = [Ids::Nexus(&["drmn-amd"])];
        let (n, table) = vga::<1>(&IDS);
        assert_eq!(n, 1);
        assert_eq!(
            table[0],
            PciEntry {
                vendor: 0x1002,
                device: ANY
            }
        );
        let (_, table) = vga::<1>(&[Ids::Nexus(&["drmn-intel"])]);
        assert_eq!(table[0].vendor, 0x8086);
        assert_eq!(vga::<0>(&[Ids::Nexus(&["edu"])]).0, 0);
    }

    #[test]
    fn a_pci_table_has_each_vendor_and_device() {
        const IDS: [Ids; 1] = [Ids::Pci(&[
            PciId::device(0x1234, 0x11e8),
            PciId::vendor(0x10de),
            PciId::class(0x03_00_00),
        ])];
        let (n, table) = pci::<2>(&IDS);
        assert_eq!(n, 2);
        assert_eq!(
            table[0],
            PciEntry {
                vendor: 0x1234,
                device: 0x11e8
            }
        );
        assert_eq!(
            table[1],
            PciEntry {
                vendor: 0x10de,
                device: ANY
            }
        );
    }

    #[test]
    fn an_acpi_table_has_each_id_ended_by_zero() {
        const IDS: [Ids; 2] = [
            Ids::Acpi(&[AcpiId::new("CIXH5000")]),
            Ids::Acpi(&[AcpiId::new("CIXH5001")]),
        ];
        let (n, table) = acpi::<2>(&IDS);
        assert_eq!(n, 2);
        assert_eq!(&table[1][..9], b"CIXH5001\0");
    }
}
