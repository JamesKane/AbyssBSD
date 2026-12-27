// SPDX-License-Identifier: BSD-2-Clause
//! riscv64: what the CPUs (harts) can do. S-mode has no registers that say so;
//! the firmware's table does (RHCT). The kernel uses what every CPU has, and
//! tells programs the same (`AT_HWCAP`).
//!
//! Behavior reference: sys/riscv/riscv/identcpu.c.

use acpi_tables::rhct::Hart;
use sync::Once;

use crate::arch;

/// What every CPU has.
#[derive(Clone, Copy, Debug, Default)]
struct Common {
    /// `AT_HWCAP`: a bit for each letter of the instruction set.
    hwcap: u64,
    sstc: bool,
    svpbmt: bool,
    /// The cache block size of Zicbom, 0 without it.
    cache_block: u32,
}

/// The letters FreeBSD's `parse_riscv_isa` knows.
const LETTERS: &str = "abcdfhim";

impl Common {
    fn of(h: &Hart<'_>) -> Self {
        Self {
            hwcap: LETTERS
                .bytes()
                .filter(|&c| core::str::from_utf8(&[c]).is_ok_and(|c| h.has(c)))
                .map(|c| 1 << (c - b'a'))
                .sum(),
            sstc: h.has("sstc"),
            svpbmt: h.has("svpbmt"),
            cache_block: h
                .cache_blocks
                .and_then(|b| b.management)
                .filter(|_| h.has("zicbom"))
                .unwrap_or(0),
        }
    }

    fn and(self, o: Self) -> Self {
        Self {
            hwcap: self.hwcap & o.hwcap,
            sstc: self.sstc && o.sstc,
            svpbmt: self.svpbmt && o.svpbmt,
            // Every block is cleaned with steps of the smallest.
            cache_block: self.cache_block.min(o.cache_block),
        }
    }
}

static HWCAP: Once<u64> = Once::new();

/// `AT_HWCAP`.
pub(crate) fn hwcap() -> u64 {
    HWCAP.get().copied().unwrap_or(0)
}

/// Reads the table and sets up the clock, the page tables' memory types and
/// the cache operations with it. On the boot CPU, before the kernel makes a
/// page table.
pub(crate) fn init() {
    let (firmware, version) = arch::sbi::implementation();
    let (major, minor) = arch::sbi::version();
    kprintln!("SBI: {firmware} {version:#x}, specification version {major}.{minor}");
    if let Some(e) = arch::sbi::missing().next() {
        panic!("the firmware lacks SBI's {e} extension");
    }
    let rhct = crate::acpi::find(*b"RHCT").expect("no RHCT: what the CPUs can do is unknown");
    let rhct = acpi_tables::rhct::parse(&rhct).expect("a valid RHCT");
    arch::clock::set_frequency(rhct.time_base_frequency());
    let madt = crate::acpi::find(*b"APIC").expect("no MADT: cannot find the CPUs");
    let madt = acpi_tables::madt::parse(&madt).expect("a valid MADT");
    let mut common: Option<Common> = None;
    for c in madt.cpus().filter(|c| c.enabled) {
        // A CPU the table says nothing of has nothing past the base.
        let has = match rhct.hart(c.uid) {
            Ok(Some(h)) => Common::of(&h),
            Ok(None) => Common::default(),
            Err(e) => panic!("the RHCT's entry for processor {}: {e:?}", c.uid),
        };
        common = Some(common.map_or(has, |a| a.and(has)));
    }
    let all = common.unwrap_or_default();
    kprintln!(
        "CPUs: {}{}{}{}, counter {} Hz",
        arch::mmu::mode(),
        if all.sstc { ", Sstc" } else { "" },
        if all.svpbmt { ", Svpbmt" } else { "" },
        if all.cache_block != 0 { ", Zicbom" } else { "" },
        arch::clock::frequency()
    );
    arch::clock::use_compare(all.sstc);
    pt::riscv64::set_page_memory_types(all.svpbmt);
    if all.cache_block != 0 {
        arch::mmu::set_cache_block(all.cache_block as usize);
    }
    let _ = HWCAP.set(all.hwcap);
}
