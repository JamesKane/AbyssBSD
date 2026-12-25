// SPDX-License-Identifier: BSD-2-Clause
//! Which kernel of a file system to boot, and with what settings: the one
//! in [`KERNEL_DIR`], else in `/boot/kernel`, or for one boot what `nextboot(8)` asked for in
//! `/boot/nextboot.conf`.
//!
//! The file is switched off on the disk before anything in it is used, so
//! a kernel that hangs or panics is followed by the normal one. FreeBSD's
//! loader goes on when it cannot write that; this one then leaves the
//! file alone and boots normally, as a kernel that hangs would otherwise
//! be started again at every reset. It has no prompt to stop at either:
//! when the kernel asked for does not load, it boots the normal one.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use bootproto::KERNEL_DIR;
use efi::{Console, Handle, SystemTable};
use loader_conf::{DISABLED, ENABLED, Settings, Vars, kernel_paths};

use crate::kernel::{self, Loaded};
use crate::ufs::{self, FileSystem};
use crate::zfs;

const KERNEL: &str = "kernel";
/// Where the kernel is, in the order to look: its own directory, and that of installs made
/// before it had one, which is FreeBSD's kernel's; then what an upgrade or `deploy` kept.
const KERNEL_DIRS: [&str; 3] = [KERNEL_DIR, "/boot/kernel", "/boot/kernel.old"];
/// There while the kernel's package replaces the files of its directory, one after another: the
/// name of a directory in `/boot` with a whole kernel (`tools/package/kernel-pre-install.sh`).
const UPGRADING: &str = "/boot/abyss/upgrading";
const UPGRADING_MAX: usize = 256;
const MD_FILE: &str = "/boot/abyss/md";
const NEXTBOOT: &str = "/boot/nextboot.conf";
/// The longest `nextboot.conf` read; `nextboot` writes a few lines.
const NEXTBOOT_MAX: usize = 64 * 1024;

/// What to boot.
pub(crate) struct Choice {
    pub(crate) kernel: Loaded,
    /// The memory disk, if there is one.
    pub(crate) md: Option<Loaded>,
    /// Modules for the kernel to load before it mounts the root: file name and contents.
    pub(crate) modules: Vec<(String, Loaded)>,
    pub(crate) settings: Settings,
    /// The keys of the GELI providers the loader unlocked, for the kernel.
    pub(crate) geli_keys: Vec<[u8; bootproto::GELI_KEY_LEN]>,
}

/// The kernel of the file system on the loader's disk that the settings' `vfs.root.mountfrom`
/// names, else of the first with a kernel of ours, if any; everything else comes from that
/// one too.
pub(crate) fn from_ufs(
    st: &SystemTable,
    device: Handle,
    settings: &Settings,
    con: &mut Console<'_>,
) -> Option<Choice> {
    let all = ufs::file_systems(st, device);
    let named = settings
        .get("vfs.root.mountfrom")
        .and_then(|v| core::str::from_utf8(v).ok())
        .filter(|v| v.starts_with("ufs:"));
    if let Some(want) = named {
        match all.iter().find(|fs| fs.origin.named_by(want)) {
            Some(fs) => {
                if let Some(choice) = from(fs, settings, con) {
                    return Some(choice);
                }
                let _ = writeln!(con, "loader: root {want} ({}): no kernel", fs.origin);
            }
            None => {
                let _ = writeln!(con, "loader: root {want}: not on this disk");
            }
        }
        let _ = writeln!(con, "loader: searching the disk's other UFS2 file systems");
    }
    all.iter()
        .filter(|fs| named.is_none_or(|want| !fs.origin.named_by(want)))
        .find_map(|fs| from(fs, settings, con))
}

/// The kernel in the first of [`KERNEL_DIRS`] that has one this loader can start, and that
/// directory. One it cannot is passed over, and why is said: FreeBSD's is in `/boot/kernel`.
///
/// The directory [`UPGRADING`] names comes before them: an upgrade that was cut short can have
/// left a kernel and modules of different builds in the kernel's own.
fn normal(
    load: impl Fn(&str) -> Option<Loaded>,
    read: impl Fn(&str, usize) -> Option<Vec<u8>>,
    con: &mut Console<'_>,
) -> Option<(Loaded, String, String)> {
    let whole = read(UPGRADING, UPGRADING_MAX).and_then(|text| {
        let name = core::str::from_utf8(&text).ok()?.trim();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
        (!name.is_empty() && name.bytes().all(plain)).then(|| format!("/boot/{name}"))
    });
    if let Some(dir) = &whole {
        let _ = writeln!(
            con,
            "loader: an upgrade of the kernel was cut short: looking in {dir} first"
        );
    }
    let dirs = whole.into_iter().chain(KERNEL_DIRS.map(String::from));
    dirs.into_iter().find_map(|dir| {
        let file = format!("{dir}/{KERNEL}");
        let loaded = load(&file)?;
        match kernel::examine(&loaded) {
            Ok(_) => Some((loaded, file, dir)),
            Err(e) => {
                let _ = writeln!(con, "loader: {file} passed over: {e}");
                None
            }
        }
    })
}

fn from(fs: &FileSystem<'_>, settings: &Settings, con: &mut Console<'_>) -> Option<Choice> {
    let once = nextboot(fs, con).and_then(|vars| {
        let mut settings = settings.clone();
        settings.apply(&vars);
        let name = vars.iter().rev().find(|(n, _)| n == KERNEL);
        let Some((_, name)) = name else {
            // Settings alone, for the normal kernel.
            let (kernel, file, dir) = normal(|f| fs.load(f), |f, max| fs.read(f, max), con)?;
            settings.set_kernel(&file, Some(&dir));
            return Some((kernel, settings));
        };
        let kernel = load(fs, name, &mut settings);
        if kernel.is_none() {
            let _ = writeln!(
                con,
                "loader: no kernel {name:?} that loads: booting the normal one"
            );
        }
        Some((kernel?, settings))
    });
    let (kernel, mut settings) = match once {
        Some(k) => k,
        None => {
            let mut settings = settings.clone();
            let (kernel, file, dir) = normal(|f| fs.load(f), |f, max| fs.read(f, max), con)?;
            settings.set_kernel(&file, Some(&dir));
            (kernel, settings)
        }
    };
    let file = settings.get("kernelname").unwrap_or_default();
    let _ = writeln!(
        con,
        "loader: kernel {} from UFS2 on {}",
        String::from_utf8_lossy(file),
        fs.origin
    );
    // The root is that file system's, unless the settings name one.
    if settings.get("vfs.root.mountfrom").is_none() {
        let root = fs.root_mount();
        let _ = writeln!(con, "loader: root {root}");
        settings.set("vfs.root.mountfrom", &root);
    }
    Some(Choice {
        kernel,
        md: fs.load(MD_FILE),
        modules: Vec::new(),
        settings,
        geli_keys: Vec::new(),
    })
}

/// The `loader.conf` files of a boot environment, in FreeBSD's order (later ones win).
const LOADER_CONF: [&str; 2] = ["/boot/loader.conf", "/boot/loader.conf.local"];
/// The longest `loader.conf` read.
const LOADER_CONF_MAX: usize = 256 * 1024;
/// The most modules one boot preloads.
const MODULES_MAX: usize = bootproto::MAX_MODULES;

/// The kernel of a ZFS boot environment: the pool's `bootfs` (or `ROOT/default`) on the first
/// pool of the loader's disk that has a kernel there, with its `loader.conf`, the modules that
/// asks for (and `zfs.ko`, which a ZFS root needs), and the root `zfs:DATASET`.
pub(crate) fn from_zfs(
    st: &SystemTable,
    device: Handle,
    settings: &Settings,
    con: &mut Console<'_>,
) -> Option<Choice> {
    let asked = settings
        .get("vfs.root.mountfrom")
        .and_then(|v| core::str::from_utf8(v).ok())
        .and_then(|v| v.strip_prefix("zfs:"))
        .map(String::from);
    let mut keys = crate::geli::Keys::new();
    for found in zfs::pools(st, device, &mut keys, con) {
        let Some(be) = found.boot_environment(asked.as_deref(), con) else {
            continue;
        };
        let fs = match found.pool.fs(&be) {
            Ok(fs) => fs,
            Err(e) => {
                let _ = writeln!(con, "loader: {be}: not readable ({e:?})");
                continue;
            }
        };
        let load = |f: &str| zfs::load(st, &fs, f);
        let Some((kernel, file, dir)) = normal(load, |f, max| zfs::read(&fs, f, max), con) else {
            let _ = writeln!(con, "loader: {be}: no kernel");
            continue;
        };
        let mut settings = settings.clone();
        let mut vars = loader_conf::Vars::new();
        for file in LOADER_CONF {
            if let Some(text) = zfs::read(&fs, file, LOADER_CONF_MAX) {
                let (v, malformed) = loader_conf::parse(&text);
                if malformed > 0 {
                    let _ = writeln!(con, "loader: {file}: {malformed} lines are not settings");
                }
                vars.extend(v);
            }
        }
        settings.apply(&vars);
        settings.set_kernel(&file, Some(&dir));
        let _ = writeln!(
            con,
            "loader: kernel {file} from ZFS {be} ({})",
            found.origin
        );
        let mut wanted = loader_conf::module_names(&vars);
        // A ZFS root cannot be mounted without the module: it is loaded unless loader.conf says no.
        let said_no = vars
            .iter()
            .rev()
            .find(|(n, _)| n == "zfs_load")
            .is_some_and(|(_, v)| !v.eq_ignore_ascii_case("yes"));
        if !said_no && !wanted.iter().any(|m| m == "zfs") {
            wanted.insert(0, String::from("zfs"));
        }
        let module_path = settings
            .get("module_path")
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .unwrap_or_default();
        let mut modules = Vec::new();
        for name in wanted.iter().take(MODULES_MAX) {
            let loaded = loader_conf::module_files(name, &module_path)
                .iter()
                .find_map(|path| zfs::load(st, &fs, path).map(|l| (path.clone(), l)));
            match loaded {
                Some((path, l)) => {
                    let _ = writeln!(con, "loader: module {path}: {} KiB", l.len / 1024);
                    modules.push((format!("{name}.ko"), l));
                }
                None => {
                    let _ = writeln!(con, "loader: module {name}: not found in {module_path}");
                }
            }
        }
        if settings.get("vfs.root.mountfrom").is_none() {
            settings.set("vfs.root.mountfrom", &format!("zfs:{be}"));
        }
        let _ = writeln!(con, "loader: root zfs:{be}");
        return Some(Choice {
            kernel,
            md: None,
            modules,
            settings,
            geli_keys: core::mem::take(&mut keys.handoff),
        });
    }
    None
}

/// The kernel `name` stands for, if one is there and can be started.
fn load(fs: &FileSystem<'_>, name: &str, settings: &mut Settings) -> Option<Loaded> {
    kernel_paths(name).iter().find_map(|(file, dir)| {
        let loaded = fs.load(file)?;
        kernel::examine(&loaded).ok()?;
        settings.set_kernel(file, dir.as_deref());
        Some(loaded)
    })
}

/// The settings for this boot alone, now switched off on the disk.
fn nextboot(fs: &FileSystem<'_>, con: &mut Console<'_>) -> Option<Vars> {
    let text = fs.read(NEXTBOOT, NEXTBOOT_MAX)?;
    if !text.starts_with(ENABLED) {
        return None;
    }
    if let Err(e) = fs.replace_start(NEXTBOOT, ENABLED, DISABLED) {
        let _ = writeln!(
            con,
            "loader: {NEXTBOOT} ignored: it cannot be switched off ({e:?})"
        );
        return None;
    }
    let (vars, malformed) = loader_conf::parse(&text);
    let _ = writeln!(con, "loader: {NEXTBOOT} used, and switched off");
    if malformed > 0 {
        let _ = writeln!(con, "loader: {malformed} lines of it are not settings");
    }
    Some(vars)
}
