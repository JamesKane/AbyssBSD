// SPDX-License-Identifier: BSD-2-Clause
//! Which kernel of a file system to boot, and with what settings: the one
//! in `/boot/kernel`, or for one boot what `nextboot(8)` asked for in
//! `/boot/nextboot.conf`.
//!
//! The file is switched off on the disk before anything in it is used, so
//! a kernel that hangs or panics is followed by the normal one. FreeBSD's
//! loader goes on when it cannot write that; this one then leaves the
//! file alone and boots normally, as a kernel that hangs would otherwise
//! be started again at every reset. It has no prompt to stop at either:
//! when the kernel asked for does not load, it boots the normal one.

use alloc::string::String;
use core::fmt::Write;

use efi::{Console, Handle, SystemTable};
use loader_conf::{DISABLED, ENABLED, Settings, Vars, kernel_paths};

use crate::kernel::{self, Loaded};
use crate::ufs::{self, FileSystem};

const KERNEL: &str = "kernel";
const KERNEL_FILE: &str = "/boot/kernel/kernel";
const MD_FILE: &str = "/boot/abyss/md";
const NEXTBOOT: &str = "/boot/nextboot.conf";
/// The longest `nextboot.conf` read; `nextboot` writes a few lines.
const NEXTBOOT_MAX: usize = 64 * 1024;

/// What to boot.
pub(crate) struct Choice {
    pub(crate) kernel: Loaded,
    /// The memory disk, if there is one.
    pub(crate) md: Option<Loaded>,
    pub(crate) settings: Settings,
}

/// The kernel of the first file system on the loader's disk with a
/// `/boot/kernel/kernel`, if any; everything else comes from that one too.
pub(crate) fn from_ufs(
    st: &SystemTable,
    device: Handle,
    settings: &Settings,
    con: &mut Console<'_>,
) -> Option<Choice> {
    ufs::file_systems(st, device)
        .iter()
        .filter(|fs| fs.has(KERNEL_FILE))
        .find_map(|fs| from(fs, settings, con))
}

fn from(fs: &FileSystem<'_>, settings: &Settings, con: &mut Console<'_>) -> Option<Choice> {
    let once = nextboot(fs, con).and_then(|vars| {
        let mut settings = settings.clone();
        settings.apply(&vars);
        let name = vars.iter().rev().find(|(n, _)| n == KERNEL);
        let name = name.map_or(KERNEL, |(_, v)| v);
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
            settings.set_kernel(KERNEL_FILE, Some("/boot/kernel"));
            (fs.load(KERNEL_FILE)?, settings)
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
        settings,
    })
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
