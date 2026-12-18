// SPDX-License-Identifier: BSD-2-Clause
//! The ZFS root boot case (docs/ZFS-Z4.md): a disk whose root is a pool `makefs` made, booted by
//! the loader's own reader and the preloaded `zfs.ko`, on to the shell, where the root is checked
//! to be the pool's boot environment, read, made writable, and written.

use std::time::Duration;

use crate::arch::Arch;
use crate::expect::{Session, Step, step};
use crate::qemu::{Vm, Vmm};
use crate::util::Result;
use crate::{build, image};

/// What the shell on the ZFS root is asked.
const STEPS: &[Step] = &[
    step("PATH=/rescue:$PATH\n", "\n", "the rescue tools"),
    step(
        "mount\n",
        "abzroot/ROOT/default on / (zfs, local, read-only",
        "the root is the boot environment, read-only",
    ),
    step("kldstat\n", "zfs.ko", "the module came from the loader"),
    step(
        "ls -l /boot/kernel/kernel && echo ls-$?\n",
        "\nls-0\r\n",
        "the kernel is in the pool",
    ),
    step(
        "mount -u -o rw / && echo rw-$?\n",
        "\nrw-0\r\n",
        "the root is made writable",
    ),
    step(
        "echo root-on-zfs > /zfsroot-test && cat /zfsroot-test\n",
        "\nroot-on-zfs\r\n",
        "a file is written and read back",
    ),
    step("sync\n", "\n", "synced"),
];

/// Builds the disk, boots it, and runs [`STEPS`].
pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let lock = image::lock()?;
    let disk = image::build_zfs_root(arch, opts, "abyss.verifier=1")?;
    let copy = disk.with_file_name("disk-zfsroot.img");
    std::fs::copy(&disk, &copy)?;
    drop(lock);
    let log = copy.with_file_name("zfsroot.log");
    let vm = Vm {
        smp: 4,
        mem: "2G".into(),
        nvme: true,
        ..Vm::new(Vmm::Qemu, arch, copy)
    };
    let mut session = Session::start(vm, &log)?;
    let result = (|| -> Result<()> {
        session.expect("# ", Duration::from_secs(300))?;
        session.script(STEPS, Duration::from_secs(120))
    })();
    let _ = session.finish(Duration::from_secs(5));
    Ok(result.map_err(|e| {
        println!("{arch}-zfsroot: serial log in {}", log.display());
        e.to_string()
    }))
}
