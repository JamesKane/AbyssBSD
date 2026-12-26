// SPDX-License-Identifier: BSD-2-Clause
//! The AbyssBSD UEFI loader.
//!
//! Reads the kernel from `/boot/kernel.ABYSSBSD/kernel` on the first UFS2 file
//! system on its own disk that has one, as FreeBSD's loader does, or for
//! one boot the kernel `nextboot(8)` named there ([`select`]; with the
//! memory disk from `/boot/abyss/md` there), or else `\EFI\ABYSS\KERNEL` (and
//! `\EFI\ABYSS\MD`) from the volume it was loaded from; the optional
//! command line comes from `\EFI\ABYSS\CMDLINE` there. It places the
//! kernel at a random 2 MiB-aligned slide, builds the initial page tables,
//! exits boot services, and jumps to the kernel with a `bootproto::BootInfo`.
//!
//! Built with the `ktest` feature it runs its in-firmware tests first.

#![no_std]
#![no_main]

extern crate alloc;

mod devices;
mod geli;
mod handoff;
mod heap;
mod kernel;
mod logring;
mod paging;
mod rng;
mod select;
mod smbios;
#[cfg(feature = "ktest")]
mod tests;
mod tracked;
mod ufs;
mod zfs;

use core::fmt::Write;
use core::sync::atomic::{AtomicPtr, Ordering};

use addr::PhysAddr;
use bootproto::layout::KASLR_SLOTS;
use efi::{Handle, ResetKind, Status, SystemTable, raw};
use loader_conf::Settings;

/// The system table, for the panic handler. Cleared before boot services
/// are exited.
static SYSTEM_TABLE: AtomicPtr<raw::SystemTable> = AtomicPtr::new(core::ptr::null_mut());

const KERNEL_PATH: &str = "EFI/ABYSS/KERNEL";
const CMDLINE_PATH: &str = "EFI/ABYSS/CMDLINE";
/// Settings for the next boot only, which the loader removes as it reads them.
const NEXTBOOT_PATH: &str = "EFI/ABYSS/NEXTBOOT";
const MD_PATH: &str = "EFI/ABYSS/MD";

/// Why booting failed.
#[derive(Debug)]
pub(crate) enum Error {
    Efi(&'static str, Status),
    Elf(elf::Error),
    Map(pt::MapError),
    Kernel(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Efi(what, status) => write!(f, "{what}: {status:?}"),
            Self::Elf(e) => write!(f, "kernel ELF: {e:?}"),
            Self::Map(e) => write!(f, "page tables: {e:?}"),
            Self::Kernel(what) => f.write_str(what),
        }
    }
}

const ARCH: &str = if cfg!(target_arch = "x86_64") {
    "amd64"
} else if cfg!(target_arch = "riscv64") {
    "riscv"
} else {
    "arm64"
};

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: Handle, st: *mut raw::SystemTable) -> Status {
    // SAFETY: firmware passes the live system table to the entry point.
    let Some(system) = (unsafe { SystemTable::from_raw(st) }) else {
        return Status::ABORTED;
    };
    SYSTEM_TABLE.store(st, Ordering::Release);
    heap::enable(&system);

    let mut con = system.console();
    let fw = system.firmware();
    let rev = system.revision();
    let _ = writeln!(
        con,
        // Major and minor as FreeBSD's loader prints them ("%d.%02d"): 2.70,
        // and 1.10 for the Mac Pro's EFI, which "{}.{}" of minor / 10 showed
        // as 1.1.
        "\nAbyssBSD loader {} ({ARCH}), UEFI {}.{:02} firmware: {fw} rev {:#x}",
        env!("CARGO_PKG_VERSION"),
        rev >> 16,
        rev & 0xFFFF,
        fw.revision
    );
    let _ = system.disable_watchdog();

    #[cfg(feature = "ktest")]
    let _ = ktest::run_tests(&mut con);

    let Err(e) = boot(image, system);
    // `boot` only returns before exiting boot services.
    // SAFETY: still the live table; `boot` consumed the previous wrapper
    // without exiting boot services.
    let system = unsafe { SystemTable::from_raw(st) }.expect("system table");
    let mut con = system.console();
    let _ = writeln!(con, "loader: boot failed: {e}");
    let _ = writeln!(con, "{}", ktest::FAIL_MARKER);
    // Back to the boot manager, which tries the next boot option (on the
    // Orange Pi, FreeBSD's), after time enough to read why.
    let _ = writeln!(con, "loader: returning to the firmware in 10 seconds");
    system.stall(10_000_000);
    Status::LOAD_ERROR
}

/// Loads and starts the kernel. Returns only on failure, and only before
/// boot services are exited.
fn boot(image: Handle, st: SystemTable) -> Result<core::convert::Infallible, Error> {
    let mut con = st.console();
    let loaded = st
        .handle_protocol::<raw::LoadedImage>(image)
        .map_err(|s| Error::Efi("loaded image", s))?;
    // SAFETY: firmware returned our live LoadedImage protocol.
    let device = unsafe { (*loaded).device_handle };
    let root = st
        .open_volume(device)
        .map_err(|s| Error::Efi("open volume", s))?;

    let boot_partition = st.device_path(device).and_then(|p| p.gpt_partition());
    match boot_partition {
        Some(g) => {
            let _ = writeln!(
                con,
                "loader: loaded from partition {}",
                efi::Guid::from_uefi_bytes(g)
            );
        }
        None => {
            let _ = writeln!(con, "loader: not loaded from a GPT partition");
        }
    }

    let mut cmdline = match kernel::read_file(&st, &root, CMDLINE_PATH) {
        Ok(f) => f.bytes().to_vec(),
        Err(_) => alloc::vec::Vec::new(),
    };
    // One-time settings (a ZFS root's `nextboot`: the loader cannot write ZFS, but it can the ESP):
    // `EFI/ABYSS/NEXTBOOT` is read, deleted first so that a boot that fails does not repeat, and
    // follows the command line, so that its settings win.
    if let Ok(f) = kernel::read_file(&st, &root, NEXTBOOT_PATH) {
        if let Ok(old) = root.open(NEXTBOOT_PATH, efi::Mode::Create) {
            let _ = old.delete();
        }
        let _ = writeln!(con, "loader: {NEXTBOOT_PATH} used, and removed");
        cmdline.push(b' ');
        cmdline.extend_from_slice(f.bytes());
    }
    let settings = Settings::new(&cmdline);
    // The kernel from UFS2 if one has it, else from the ESP; the memory
    // disk (optional) from the same place.
    // A disk with both (AbyssBSD's UFS root beside a ZFS pool) boots the UFS one, unless the
    // settings ask for a `zfs:` root: then the pool is tried first, and the UFS one is the fallback.
    let wants_zfs = settings
        .get("vfs.root.mountfrom")
        .is_some_and(|v| v.starts_with(b"zfs:"));
    let ufs = |con: &mut efi::Console<'_>| select::from_ufs(&st, device, &settings, con);
    let zfs = |con: &mut efi::Console<'_>| select::from_zfs(&st, device, &settings, con);
    let found = if wants_zfs {
        zfs(&mut con).or_else(|| ufs(&mut con))
    } else {
        ufs(&mut con).or_else(|| zfs(&mut con))
    };
    let choice = match found {
        Some(choice) => choice,
        None => select::Choice {
            kernel: kernel::read_file(&st, &root, KERNEL_PATH)?,
            md: kernel::read_file(&st, &root, MD_PATH).ok(),
            modules: alloc::vec::Vec::new(),
            settings,
            geli_keys: alloc::vec::Vec::new(),
        },
    };
    let select::Choice {
        kernel: file,
        md,
        modules,
        settings,
        mut geli_keys,
    } = choice;
    let mut preload = bootproto::Modules::NONE;
    for (name, m) in &modules {
        if let Some(range) = bootproto::PhysRange::from_len(m.phys, m.len as u64) {
            let _ = preload.push(name, range);
        }
    }
    let cmdline = &settings.cmdline;
    let md = md.and_then(|f| bootproto::PhysRange::from_len(f.phys, f.len as u64));
    if let Some(md) = &md {
        let _ = writeln!(
            con,
            "loader: memory disk {} KiB at {:#x}",
            (md.end.get() - md.start.get()) / 1024,
            md.start
        );
    }
    let log = logring::setup(&st, &root);
    match &log {
        Some((ring, outcome)) => {
            let _ = writeln!(
                con,
                "loader: log ring at {:#x}, boot {}: {outcome}",
                ring.region.start, ring.boots
            );
        }
        None => {
            let _ = writeln!(con, "loader: no log ring");
        }
    }

    let entropy = rng::gather(&st);
    let kaslr = !cmdline
        .split(|b| b.is_ascii_whitespace())
        .any(|w| w == b"kaslr=0");
    let slide = if kaslr {
        let r = u64::from_le_bytes(entropy.bytes[..8].try_into().unwrap_or_default());
        (r % KASLR_SLOTS) * bootproto::layout::KASLR_ALIGN
    } else {
        0
    };
    let kernel = kernel::load(&st, &file, slide)?;
    let _ = writeln!(
        con,
        "loader: kernel {} KiB at phys {:#x} virt {:#x} (slide {:#x}, entropy {:?})",
        kernel.image.size / 1024,
        kernel.image.phys,
        kernel.image.virt,
        slide,
        entropy.source
    );

    let rsdp = st
        .configuration_table(efi::tables::ACPI_20)
        .ok_or(Error::Kernel("no ACPI 2.0+ RSDP: AbyssBSD requires ACPI"))?;
    let smbios3 = st.configuration_table(efi::tables::SMBIOS3);
    let serial = match devices::serial(rsdp as u64) {
        Ok(s) => Some(s),
        Err(e) => {
            let _ = writeln!(con, "loader: no serial console ({e})");
            None
        }
    };
    let fb = devices::framebuffer(&st);
    let _ = writeln!(con, "loader: serial {serial:?}");
    if let Some(fb) = &fb {
        let _ = writeln!(
            con,
            "loader: framebuffer {}x{} at {:#x}",
            fb.width, fb.height, fb.phys
        );
    }

    // The calling CPU's number, which it has no way to ask itself for.
    #[cfg(target_arch = "riscv64")]
    let hart = st
        .boot_hart()
        .map_err(|s| Error::Efi("the firmware's RISC-V boot protocol", s))?;
    let ram = paging::ram_ranges(&st)?;
    let tables = paging::build(&st, &ram, &kernel, serial, fb)?;

    // Room for the final map: everything now, plus slack for the
    // allocations still to come and firmware splitting regions.
    let map_bytes = st
        .memory_map_size()
        .map_err(|s| Error::Efi("memory map size", s))?
        + 16 * 1024;
    let env = smbios::environment(&st);
    if let Some((_, v)) = env.iter().find(|(n, _)| *n == "smbios.version") {
        let _ = writeln!(
            con,
            "loader: SMBIOS {}, {} variables",
            core::str::from_utf8(v).unwrap_or("?"),
            env.len()
        );
    }
    // The kernel takes the later setting of a name.
    let env = [smbios::serialize(&env), settings.env()].concat();
    let handoff = handoff::prepare(&st, map_bytes / 40 + 64 + 256, cmdline, &env, &geli_keys);
    // The keys are in the handoff now (or nowhere, if it failed): no copy stays in the heap.
    for k in &mut geli_keys {
        k.fill(0);
    }
    core::hint::black_box(&geli_keys);
    drop(geli_keys);
    let handoff = handoff?;
    if let Some((ring, outcome)) = &log {
        logring::report_start(&root, ring, outcome);
    }
    drop(root);
    let mut map_buf = alloc::vec![0u8; map_bytes];

    let firmware = bootproto::Firmware {
        rsdp: Some(PhysAddr::new(rsdp as u64)).into(),
        smbios3: smbios3.map(|p| PhysAddr::new(p as u64)).into(),
        uefi_system_table: PhysAddr::new(st.as_ptr() as u64),
        uefi_runtime_services: PhysAddr::new(st.runtime_services() as u64),
        uefi_revision: st.revision(),
        reserved: 0,
    };
    let _ = writeln!(con, "loader: exiting boot services");

    SYSTEM_TABLE.store(core::ptr::null_mut(), Ordering::Release);
    heap::disable();
    let Ok((_runtime, map)) = st.exit_boot_services(image, &mut map_buf) else {
        // Boot services may be half gone; nothing safe to do but stop.
        halt();
    };

    let info = handoff.finish(
        &map,
        handoff::Fields {
            kernel: kernel.image,
            serial: tables.serial,
            framebuffer: tables.framebuffer,
            firmware,
            symbols: kernel.symbols,
            entropy,
            log: log.map(|(ring, _)| ring),
            md,
            boot_partition,
            modules: preload,
        },
    );
    #[cfg(target_arch = "riscv64")]
    // SAFETY: as below. The one table has the 1:1 mappings too.
    unsafe {
        let satp = arch_riscv64_loader::satp(pt::riscv64::levels(), tables.kernel_root.get());
        arch_riscv64_loader::enter(kernel.entry.get(), info.get(), satp, hart)
    }
    // SAFETY: the entry point follows the `bootproto` calling contract, the
    // image is loaded and relocated, and the tables map it.
    #[cfg(not(target_arch = "riscv64"))]
    unsafe {
        jump(kernel.entry, info, tables.kernel_root, tables.identity_root)
    }
}

#[cfg(target_arch = "x86_64")]
type Entry = extern "sysv64" fn(u64, u64, u64) -> !;
#[cfg(target_arch = "aarch64")]
type Entry = extern "C" fn(u64, u64, u64) -> !;

/// Calls the kernel's physical entry point.
///
/// # Safety
///
/// `entry` must be the entry of a loaded kernel that honours the
/// `bootproto` contract.
#[cfg(not(target_arch = "riscv64"))]
unsafe fn jump(entry: PhysAddr, info: PhysAddr, kernel_root: PhysAddr, identity: PhysAddr) -> ! {
    // SAFETY: per the caller's contract `entry` is code with this
    // signature; the firmware identity map makes its physical address
    // callable.
    let f: Entry = unsafe { core::mem::transmute(entry.get() as *const ()) };
    f(info.get(), kernel_root.get(), identity.get())
}

fn halt() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    let st = SYSTEM_TABLE.load(Ordering::Acquire);
    // SAFETY: the pointer is null or the live system table; it is cleared
    // before boot services are exited.
    if let Some(system) = unsafe { SystemTable::from_raw(st) } {
        let mut con = system.console();
        ktest::report_panic(&mut con, info);
        // A test is over. Anyone else needs time to read why: the screen
        // is the only record.
        if cfg!(not(feature = "ktest")) {
            let _ = writeln!(con, "loader: switching off in 60 seconds");
            system.stall(60_000_000);
        }
        system.reset(ResetKind::Shutdown, Status::ABORTED);
    }
    halt()
}
