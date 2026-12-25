// SPDX-License-Identifier: BSD-2-Clause
//! The ZFS root boot case (docs/storage/zfs.md): a disk whose root is a pool `makefs` made, booted by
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
        "ls -l /boot/kernel.ABYSSBSD/kernel && echo ls-$?\n",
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
    step(
        "zpool list -H -o name,health\n",
        "abzroot\tONLINE",
        "the pool is imported",
    ),
    // A second boot environment, as `bectl create` makes one: a clone of the running one.
    step(
        "zfs snapshot abzroot/ROOT/default@second && \
         zfs clone -o canmount=noauto abzroot/ROOT/default@second abzroot/ROOT/second && \
         echo clone-$?\n",
        "\nclone-0\r\n",
        "a second boot environment is cloned",
    ),
    // The ESP is mounted read-write at `/boot/efi`; the loader reads the command line there.
    step(
        "echo 'vfs.root.mountfrom=zfs:abzroot/ROOT/second' \
         > /boot/efi/EFI/ABYSS/NEXTBOOT && sync && echo cmdline-$?\n",
        "\ncmdline-0\r\n",
        "the loader is told to boot it once",
    ),
];

/// The shell back on the default environment.
const AGAIN: &[Step] = &[step(
    "mount\n",
    "abzroot/ROOT/default on / (zfs, local",
    "the one-time choice is gone",
)];

/// A second pool made by `zpool create` and filled by `cp`, made to boot once.
const OWN: &[Step] = &[
    step(
        "mount -u -o rw / && echo rw-$?\n",
        "\nrw-0\r\n",
        "the root is made writable again after the reboot",
    ),
    step(
        "mkdir -p /mnt && zpool create -f -o altroot=/mnt -O mountpoint=none abzpool2 /dev/gpt/abzspare && \\
         zfs create abzpool2/ROOT && \\
         zfs create -o mountpoint=/ -o canmount=noauto abzpool2/ROOT/default && \\
         zpool set bootfs=abzpool2/ROOT/default abzpool2 && echo create-$?\n",
        "\ncreate-0\r\n",
        "zpool create makes a boot pool",
    ),
    step(
        "mount -t zfs abzpool2/ROOT/default /mnt && echo mount-$?\n",
        "\nmount-0\r\n",
        "its boot environment mounts",
    ),
    step(
        "mkdir -p /mnt/boot/kernel.ABYSSBSD /mnt/dev && cp /boot/kernel.ABYSSBSD/kernel /boot/kernel.ABYSSBSD/zfs.ko /mnt/boot/kernel.ABYSSBSD/ && \\
         echo 'zfs_load=\"YES\"' > /mnt/boot/loader.conf && mkdir /mnt/rescue && cp /rescue/sh /mnt/rescue/sh && \\
         for f in $(ls /rescue); do [ -e /mnt/rescue/$f ] || ln /mnt/rescue/sh /mnt/rescue/$f; done && \\
         echo 'own-pool' > /mnt/marker && echo fill-$?\n",
        "\nfill-0\r\n",
        "the kernel, the module and a shell are copied in",
    ),
    step(
        "umount /mnt && zpool export abzpool2 && echo export-$?\n",
        "\nexport-0\r\n",
        "the pool is exported",
    ),
    step(
        "echo 'vfs.root.mountfrom=zfs:abzpool2/ROOT/default' > /boot/efi/EFI/ABYSS/NEXTBOOT && sync && echo once-$?\n",
        "\nonce-0\r\n",
        "the loader is told to boot it once",
    ),
];

/// The shell on the pool `zpool create` made.
const OWN_BOOTED: &[Step] = &[
    step(
        "mount\n",
        "abzpool2/ROOT/default on / (zfs, local",
        "the root is the pool made by zpool create",
    ),
    step("cat /marker\n", "\nown-pool\r\n", "its file is there"),
];

/// What the shell on the second boot environment is asked.
const SECOND: &[Step] = &[
    step("PATH=/rescue:$PATH\n", "\n", "the rescue tools"),
    step(
        "mount\n",
        "abzroot/ROOT/second on / (zfs, local",
        "the root is the second boot environment",
    ),
    step(
        "cat /zfsroot-test\n",
        "\nroot-on-zfs\r\n",
        "the file the first one wrote came with the clone, so the first pool was left clean",
    ),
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
        allow_reset: true,
        ..Vm::new(Vmm::Qemu, arch, copy)
    };
    let mut session = Session::start(vm, &log)?;
    let result = (|| -> Result<()> {
        let started = std::time::Instant::now();
        session.expect("# ", Duration::from_secs(300))?;
        // Recorded, not gated (docs/storage/zfs.md §13): from the machine's start to the shell.
        println!(
            "{arch}-zfsroot: time to the shell {:.1} s",
            started.elapsed().as_secs_f64()
        );
        session.script(crate::expect::SHELL, Duration::from_secs(30))?;
        session.script(STEPS, Duration::from_secs(120))?;
        session.send("reboot\n")?;
        session.expect(
            "loader: root zfs:abzroot/ROOT/second",
            Duration::from_secs(300),
        )?;
        session.expect("# ", Duration::from_secs(300))?;
        session.script(crate::expect::SHELL, Duration::from_secs(30))?;
        session.script(SECOND, Duration::from_secs(120))?;
        // Once: the next boot is the pool's own choice again.
        session.send("reboot\n")?;
        session.expect(
            "loader: root zfs:abzroot/ROOT/default",
            Duration::from_secs(300),
        )?;
        session.expect("# ", Duration::from_secs(300))?;
        session.script(crate::expect::SHELL, Duration::from_secs(30))?;
        session.script(AGAIN, Duration::from_secs(60))?;
        // A pool of our own `zpool create`, on the disk's spare partition, becomes the boot pool.
        session.script(OWN, Duration::from_secs(240))?;
        session.send("reboot\n")?;
        session.expect(
            "loader: root zfs:abzpool2/ROOT/default",
            Duration::from_secs(300),
        )?;
        session.expect("# ", Duration::from_secs(300))?;
        session.script(crate::expect::SHELL, Duration::from_secs(30))?;
        session.script(OWN_BOOTED, Duration::from_secs(60))
    })();
    let _ = session.finish(Duration::from_secs(5));
    Ok(result.map_err(|e| {
        println!("{arch}-zfsroot: serial log in {}", log.display());
        e.to_string()
    }))
}
