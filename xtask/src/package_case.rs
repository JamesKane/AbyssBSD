// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-package` boot case (docs/designs/pkgbase.md §3): `pkg` installs our packages over a
//! system whose kernel no package owns, the machine starts from what an upgrade cut short leaves,
//! and the upgrade is finished.
//!
//! And the `<arch>-pkgbase` boot case (§4): a system all of whose files are of packages comes up to
//! multi-user, and `pkg` finds it whole.
//!
//! And the `<arch>-upgrade` and `<arch>-upgrade-zfs` boot cases (§5): `pkg` upgrades the whole base
//! of such a system from the release before while it runs, and it starts again with our kernel.
//!
//! And the `<arch>-update` boot case (§5): `freebsd-update` patches a system from `base.txz`, with a
//! kernel among the patches, and ours still starts. It fetches from FreeBSD's servers.

use std::fs;
use std::time::Duration;

use crate::arch::Arch;
use crate::expect::{Session, Step, step};
use crate::nextboot::log_in;
use crate::qemu::{Net, Vm, Vmm};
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

/// On a system of the release before, with this one's packages at hand.
const BEFORE: &[Step] = &[
    step(
        "case $(freebsd-version -u) in 15.1-*) pkg info -e FreeBSD-set-base AbyssBSD-kernel && \
         echo before-$((6*7));; esac\n",
        "\nbefore-42\r\n",
        "the userland is the release before's, and of packages",
    ),
    step(
        "ls -i /lib/libc.so.7 /sbin/init /libexec/ld-elf.so.1 | cksum > /root/inodes; \
         pgrep -x cron > /root/cron; pkg -o IGNORE_OSVERSION=yes update -f < /dev/null; echo update-$?\n",
        "\nupdate-0\r\n",
        "the catalogues, with FreeBSD's signature checked",
    ),
];

/// `pkg` takes the release from the userland that runs, and asks before it takes packages of a newer
/// one: with `IGNORE_OSVERSION` the administrator has answered.
const UPGRADE: &[Step] = &[step(
    "pkg -o IGNORE_OSVERSION=yes upgrade -y < /dev/null > /root/upgrade.log 2>&1; r=$?; tail -5 /root/upgrade.log; echo upgrade-$r\n",
    "\nupgrade-0\r\n",
    "the whole base is upgraded",
)];

/// After it, before the restart and again after.
const AFTER: &[Step] = &[
    step(
        "case $(freebsd-version -u) in 15.2-*) echo now-$((6*7));; esac\n",
        "\nnow-42\r\n",
        "the userland is this release's",
    ),
    step(
        "case $(sysctl -n kern.bootfile) in /boot/kernel.ABYSSBSD/kernel) echo ours-$((6*7));; esac\n",
        "\nours-42\r\n",
        "our kernel runs",
    ),
    step(
        "stat -f '%Su:%Sg %Mp%Lp %Sf' /lib/libc.so.7 /sbin/init /libexec/ld-elf.so.1 | \
         sort -u; echo flags-$?\n",
        "\nroot:wheel 0444 schg\r\nroot:wheel 0555 schg\r\nflags-0\r\n",
        "the immutable files are immutable again",
    ),
    step(
        "find -x / -name '*.pkgtemp*' | wc -l | awk '{ print \"temp-\" $1 }'\n",
        "\ntemp-0\r\n",
        "no temporary file is left",
    ),
    step(
        "pkg upgrade -n | grep -q 'up to date'; echo current-$?\n",
        "\ncurrent-0\r\n",
        "nothing is left to upgrade",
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

/// While the programs of the release before still run.
const RUNNING: &[Step] = &[
    step(
        "[ \"$(ls -i /lib/libc.so.7 /sbin/init /libexec/ld-elf.so.1 | cksum)\" != \"$(cat /root/inodes)\" ]; \
         echo replaced-$?\n",
        "\nreplaced-0\r\n",
        "the C library, init and the linker were replaced",
    ),
    step(
        "[ \"$(pgrep -x cron)\" = \"$(cat /root/cron)\" ]; echo cron-$?\n",
        "\ncron-0\r\n",
        "a daemon started before it still runs",
    ),
    step(
        "grep -i -E 'fail|error|cannot|conflict' /root/upgrade.log; ls /etc/*.pkgnew /etc/*/*.pkgnew 2>/dev/null; \
         echo log-$((6*7))\n",
        "\nlog-42\r\n",
        "what the upgrade said",
    ),
];

/// FreeBSD's kernel was upgraded beside ours.
const BESIDE: &[Step] = &[step(
    "pkg which -q /boot/kernel/kernel /boot/kernel/zfs.ko | grep -c '^FreeBSD-kernel-generic-15\\.2'\n",
    "\n2\r\n",
    "FreeBSD's kernel is there, and this release's",
)];

const NO_OTHER: &[Step] = &[step(
    "! pkg info -e FreeBSD-kernel-generic && test ! -e /boot/kernel/kernel; echo alone-$?\n",
    "\nalone-0\r\n",
    "the upgrade brought no kernel of FreeBSD's",
)];

const POOL: &[Step] = &[step(
    "zpool scrub -w abzroot; zpool status -x\n",
    "\nall pools are healthy\r\n",
    "the pool is whole",
)];

pub(crate) fn upgrade_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run(arch, release, "upgrade", image::build_upgrade_root, |s| {
        upgrade(s, &[NO_OTHER])
    })
}

pub(crate) fn upgrade_zfs_case(
    arch: Arch,
    release: bool,
) -> Result<std::result::Result<(), String>> {
    let build = image::build_upgrade_zfs_root;
    run(arch, release, "upgrade-zfs", build, |s| {
        upgrade(s, &[BESIDE, POOL])
    })
}

fn upgrade(s: &mut Session, more: &[&[Step]]) -> Result<()> {
    log_in(s)?;
    s.script(&[SET_PROMPT], MINUTE)?;
    s.script(BEFORE, 10 * MINUTE)?;
    s.script(UPGRADE, 60 * MINUTE)?;
    s.script(RUNNING, 5 * MINUTE)?;
    s.script(AFTER, 20 * MINUTE)?;
    s.send("shutdown -r now\n")?;

    log_in(s)?;
    s.script(&[SET_PROMPT], MINUTE)?;
    s.script(crate::multiuser::LOGGED_IN, 5 * MINUTE)?;
    s.script(AFTER, 20 * MINUTE)?;
    for steps in more {
        s.script(steps, 10 * MINUTE)?;
    }
    s.send("shutdown -p now\n")
}

/// `freebsd-update` replaces what is at a path its index names, whatever is there: the stand-in in
/// `/boot/kernel` shows that the patches have a kernel, and that it is put in place.
const PATCH: &[Step] = &[
    step(
        "case $(freebsd-version -u) in 15.1-RELEASE) echo before-$((6*7));; esac\n",
        "\nbefore-42\r\n",
        "the userland is the release before's, without patches",
    ),
    step(
        "find -s /boot/kernel.ABYSSBSD -type f -exec sha256 {} + > /root/ours && \
         mkdir -p /boot/kernel && echo stand-in > /boot/kernel/kernel; echo stand-in-$?\n",
        "\nstand-in-0\r\n",
        "a file where FreeBSD's kernel goes",
    ),
    // `uname -r` is the kernel's, which says this release.
    step(
        "PAGER=cat freebsd-update --not-running-from-cron --currently-running 15.1-RELEASE fetch \
         < /dev/null > /root/fetch.log 2>&1; r=$?; tail -5 /root/fetch.log; echo fetch-$r\n",
        "\nfetch-0\r\n",
        "the patches are fetched",
    ),
    step(
        "PAGER=cat freebsd-update --not-running-from-cron --currently-running 15.1-RELEASE install \
         < /dev/null > /root/install.log 2>&1; r=$?; tail -5 /root/install.log; echo install-$r\n",
        "\ninstall-0\r\n",
        "the patches are installed",
    ),
];

/// After the patches, before the restart and again after.
const PATCHED: &[Step] = &[
    step(
        "case $(freebsd-version -u) in 15.1-RELEASE-p*) echo patched-$((6*7));; esac\n",
        "\npatched-42\r\n",
        "the userland has the patches",
    ),
    step(
        "[ $(stat -f %z /boot/kernel/kernel) -gt 10000000 ] && \
         strings /boot/kernel/kernel | grep -q '^FreeBSD 15.1-RELEASE-p'; echo theirs-$?\n",
        "\ntheirs-0\r\n",
        "FreeBSD's kernel was among them, and is in /boot/kernel",
    ),
    step(
        "find -s /boot/kernel.ABYSSBSD -type f -exec sha256 {} + | cmp - /root/ours; echo same-$?\n",
        "\nsame-0\r\n",
        "our kernel and modules are as they were",
    ),
    step(
        "case $(sysctl -n kern.bootfile) in /boot/kernel.ABYSSBSD/kernel) echo ours-$((6*7));; esac\n",
        "\nours-42\r\n",
        "our kernel runs",
    ),
];

pub(crate) fn update_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run(arch, release, "update", image::build_update_root, |s| {
        log_in(s)?;
        s.script(&[SET_PROMPT], MINUTE)?;
        s.script(PATCH, 60 * MINUTE)?;
        s.script(PATCHED, 5 * MINUTE)?;
        s.send("shutdown -r now\n")?;

        log_in(s)?;
        s.script(&[SET_PROMPT], MINUTE)?;
        s.script(crate::multiuser::LOGGED_IN, 5 * MINUTE)?;
        s.script(PATCHED, 5 * MINUTE)?;
        s.send("shutdown -p now\n")
    })
}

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
        net: (name == "update").then(|| Net::User { forwards: vec![] }),
        ..Vm::new(Vmm::Qemu, arch, disk.clone())
    };
    let mut session = Session::start(vm, &dir.join("boot.log"))?;
    let result = script(&mut session);
    let exited = session.finish(5 * MINUTE);
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the machine did not power off".into()),
        // A pool was checked by the system itself.
        (Ok(()), Ok(true)) if name.ends_with("-zfs") => Ok(()),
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
