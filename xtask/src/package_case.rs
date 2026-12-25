// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-package` boot case (docs/designs/pkgbase.md §3): `pkg` installs our packages over a
//! system whose kernel no package owns, the machine starts from what an upgrade cut short leaves,
//! and the upgrade is finished.
//!
//! And the `<arch>-pkgbase` boot case (§4): a system all of whose files are of packages comes up to
//! multi-user, and `pkg` finds it whole.

use std::fs;
use std::time::Duration;

use crate::arch::Arch;
use crate::expect::{Session, Step, step};
use crate::nextboot::log_in;
use crate::qemu::{Vm, Vmm};
use crate::util::Result;
use crate::{build, image};

const MINUTE: Duration = Duration::from_secs(60);

const SET_PROMPT: Step = step("PS1='@''sh> '\n", "\n", "set the prompt");

const INSTALL: &[Step] = &[
    SET_PROMPT,
    step(
        "mkdir -p /usr/local/etc/pkg/repos && cd /usr/local/etc/pkg/repos && \
         echo 'FreeBSD-ports: { enabled: no } FreeBSD-ports-kmods: { enabled: no }' > FreeBSD.conf && \
         echo 'AbyssBSD-base: { url: \"file:///repo\", signature_type: \"none\" }' > AbyssBSD.conf && \
         cd / && echo conf-$?\n",
        "\nconf-0\r\n",
        "the repository",
    ),
    step(
        "pkg-static install -y AbyssBSD-kernel; echo install-$?\n",
        "\ninstall-0\r\n",
        "install the kernel and the loader",
    ),
    step(
        "test -f /boot/kernel.old/kernel && test ! -e /boot/abyss/upgrading && \
         test ! -e /boot/kernel.ABYSSBSD/kernel.pkgsave; echo kept-$?\n",
        "\nkept-0\r\n",
        "the kernel before it is kept, and nothing else left over",
    ),
    step(
        "cmp /boot/abyss/loader.efi /boot/efi/EFI/BOOT/BOOT*.EFI && \
         pkg-static check -s AbyssBSD-kernel AbyssBSD-loader; echo check-$?\n",
        "\ncheck-0\r\n",
        "the EFI partition has the loader, and the files are the packages'",
    ),
    // What an upgrade cut short leaves: the mark, and a kernel's directory that is not whole.
    step(
        "echo kernel.old > /boot/abyss/upgrading && rm /boot/kernel.ABYSSBSD/zfs.ko && sync && \
         echo cut-$?\n",
        "\ncut-0\r\n",
        "an upgrade cut short",
    ),
];

const FINISH: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile kern.module_path\n",
        "\n/boot/kernel.old/kernel\r\n/boot/kernel.old;/boot/modules;",
        "the whole kernel runs",
    ),
    step(
        "pkg-static install -fy AbyssBSD-kernel; echo again-$?\n",
        "\nagain-0\r\n",
        "finish the upgrade",
    ),
    step(
        "test ! -e /boot/abyss/upgrading && test -f /boot/kernel.old/kernel && \
         pkg-static check -s AbyssBSD-kernel; echo whole-$?\n",
        "\nwhole-0\r\n",
        "the kernel's directory is whole",
    ),
];

const LAST: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile\n",
        "\n/boot/kernel.ABYSSBSD/kernel\r\n",
        "the package's kernel runs",
    ),
];

/// On a system all of packages.
const PKGBASE: &[Step] = &[
    step(
        "pkg info -e FreeBSD-set-minimal && pkg info -e FreeBSD-set-base && \
         pkg info -e AbyssBSD-kernel && pkg info -e AbyssBSD-loader && \
         ! pkg info -e FreeBSD-kernel-generic; echo sets-$?\n",
        "\nsets-0\r\n",
        "FreeBSD's base is installed, with our kernel and not its own",
    ),
    step(
        "pkg which -q $(sysctl -n kern.bootfile) | sed 's/-[^-]*$//'; \
         test -z \"$(ls /boot/kernel)\"; echo owner-$?\n",
        "\nAbyssBSD-kernel\r\nowner-0\r\n",
        "the running kernel is the package's, and /boot/kernel is empty",
    ),
    // As FreeBSD's packages have them: /root, /etc/ntp, /usr/bin/lpr, /lib/libc.so.7, /etc/spwd.db.
    step(
        "stat -f '%Su:%Sg %Mp%Lp %Sf' /root /etc/ntp /usr/bin/lpr /lib/libc.so.7 /etc/spwd.db | \
         tr '\\n' ' '; echo\n",
        "\nroot:wheel 0750 - root:wheel 0700 - root:daemon 6555 - root:wheel 0444 schg \
         root:wheel 0600 - \r\n",
        "owners, modes and flags",
    ),
    step(
        "ls /etc/ssl/certs/*.0 | wc -l | awk '{ print ($1 > 50) ? \"many\" : $1 }'; \
         getent services ssh/tcp | awk '{ print $2 }'\n",
        "\nmany\r\n22/tcp\r\n",
        "what the install scripts made",
    ),
    step(
        "pkg check -d -a -n -q; echo dependencies-$?\n",
        "\ndependencies-0\r\n",
        "no dependency is missing",
    ),
    step(
        "pkg check -s -a -q; echo sums-$?\n",
        "\nsums-0\r\n",
        "every file is its package's",
    ),
];

pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run(arch, release, "package", image::build_packages_root, boots)
}

pub(crate) fn pkgbase_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run(arch, release, "pkgbase", image::build_pkgbase_root, |s| {
        log_in(s)?;
        s.script(&[SET_PROMPT], MINUTE)?;
        s.script(crate::multiuser::LOGGED_IN, 5 * MINUTE)?;
        // It reads all of the system: slow where the CPU is emulated.
        s.script(PKGBASE, 20 * MINUTE)?;
        s.send("shutdown -p now\n")
    })
}

fn run(
    arch: Arch,
    release: bool,
    name: &str,
    build: fn(Arch, build::Options, &str) -> Result<std::path::PathBuf>,
    script: fn(&mut Session) -> Result<()>,
) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join(name);
    fs::create_dir_all(&dir)?;
    let disk = dir.join("disk.img");
    {
        let _lock = image::lock()?;
        let cmdline = "boot_multicons=YES boot_serial=YES";
        fs::copy(build(arch, opts, cmdline)?, &disk)?;
    }
    let vm = Vm {
        nvme: true,
        smp: 4,
        mem: "2G".into(),
        allow_reset: true,
        ..Vm::new(Vmm::Qemu, arch, disk.clone())
    };
    let mut session = Session::start(vm, &dir.join("boot.log"))?;
    let result = script(&mut session);
    let exited = session.finish(5 * MINUTE);
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the machine did not power off".into()),
        (Ok(()), Ok(true)) => crate::test::root_left_clean(&disk),
    };
    if verdict.is_err() {
        println!("{arch}-{name}: serial log in {}", dir.display());
    }
    Ok(verdict)
}

fn boots(s: &mut Session) -> Result<()> {
    log_in(s)?;
    s.script(INSTALL, 5 * MINUTE)?;
    s.send("shutdown -r now\n")?;

    s.expect("looking in /boot/kernel.old first", 5 * MINUTE)?;
    log_in(s)?;
    s.script(FINISH, 5 * MINUTE)?;
    s.send("shutdown -r now\n")?;

    log_in(s)?;
    s.script(LAST, MINUTE)?;
    s.send("shutdown -p now\n")
}
