// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-deploy` boot case: `cargo xtask deploy` ([`crate::deploy`])
//! against a machine in QEMU set up as a reference machine is. It is
//! refused another disk and a loader that cannot boot a kernel once, then
//! tries a file that is not a kernel, and one that is, and keeps that.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::arch::Arch;
use crate::deploy::{self, Machine, Target, What};
use crate::expect::Session;
use crate::qemu::{Vm, Vmm};
use crate::util::Result;
use crate::{build, image, net};

const MINUTE: Duration = Duration::from_secs(60);
/// The serial number QEMU's boot disk has ([`Vm::nvme`]).
const SERIAL: &str = "abyssboot";

pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join("deploy");
    fs::create_dir_all(&dir)?;
    let (key, public) = net::new_key(&dir)?;
    let disk = dir.join("disk.img");
    {
        let _lock = image::lock()?;
        let cmdline = "boot_multicons=YES boot_serial=YES";
        fs::copy(
            image::build_machine_root(arch, opts, cmdline, &public)?,
            &disk,
        )?;
    }
    let (vm, lab) = net::networked(Vm {
        nvme: true,
        smp: 4,
        mem: "2G".into(),
        allow_reset: true,
        ..Vm::new(Vmm::Qemu, arch, disk.clone())
    })?;
    let (host, options) = net::guest_at(&lab, &key)?;
    let target = Target { host, options };
    let mut session = Session::start(vm, &dir.join("boot.log"))?;
    let result = up(&mut session, &target).and_then(|()| {
        deploys(&target, arch, &dir, &build::kernel_path(arch, opts))?;
        target.out("shutdown -p now").map(|_| ())
    });
    let exited = session.finish(5 * MINUTE);
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the machine did not power off".into()),
        (Ok(()), Ok(true)) => crate::test::root_left_clean(&disk),
    };
    if verdict.is_err() {
        println!("{arch}-deploy: serial log in {}", dir.display());
    }
    Ok(verdict)
}

/// Waits for the installed system to let root in.
fn up(session: &mut Session, t: &Target) -> Result<()> {
    let patterns = ["login: ", "panic:", "mountroot>", "(no init)"];
    let hit = session.expect_any(&patterns, 15 * MINUTE)?;
    if hit > 0 {
        return Err(format!("{:?} before a login prompt", patterns[hit]).into());
    }
    let until = Instant::now() + 2 * MINUTE;
    while let Err(e) = t.out("true") {
        if Instant::now() > until {
            return Err(format!("no ssh login: {e}").into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}

fn deploys(t: &Target, arch: Arch, dir: &Path, kernel: &Path) -> Result<()> {
    // As docs/system/installing.md makes the machine's boot entry.
    let file = match arch {
        Arch::X86_64 => "BOOTX64.EFI",
        Arch::Aarch64 => "BOOTAA64.EFI",
        Arch::Riscv64 => "BOOTRISCV64.EFI",
    };
    let loader = format!("/boot/efi/EFI/BOOT/{file}");
    let entry = t.out(&format!(
        "efibootmgr -c -a -L AbyssBSD -l {loader} > /dev/null && \
         efibootmgr | sed -n 's/^[+ ]*Boot\\([0-9A-F]*\\)[* ] *AbyssBSD.*/\\1/p' | head -1"
    ))?;
    let m = Machine {
        name: "guest",
        arch,
        host: "",
        serial: SERIAL,
        boot_entry: entry.trim(),
    };
    let with = |kernel: &Path| What {
        kernel: Some(kernel.to_path_buf()),
        reboot: true,
        ..What::default()
    };
    let keep = What {
        keep: true,
        ..What::default()
    };

    // Nothing is tried yet, and nothing is written where it must not be.
    refused(t, &m, &keep, "runs /boot/kernel.ABYSSBSD/kernel, not")?;
    let other = Machine {
        serial: "another",
        ..m
    };
    refused(t, &other, &with(kernel), "has serial abyssboot, not")?;
    // A loader from before `nextboot.conf`: its text is as good.
    t.out(&format!(
        "set -e; LC_ALL=C sed 's,/boot/nextboot.conf,/boot/nextbook.conf,g' {loader} > /root/l; \
         cp /root/l {loader}; touch /boot/kernel.ABYSSBSD/mark; sync"
    ))?;
    refused(t, &m, &with(kernel), "does not read nextboot.conf")?;
    says(
        t,
        "ls -d /boot/kernel*",
        "/boot/kernel\n/boot/kernel.ABYSSBSD",
    )?;

    // The loader replaced, and a file that is not a kernel: the loader
    // takes the old one, which is not taken for the new.
    let junk: PathBuf = dir.join("junk");
    fs::create_dir_all(&junk)?;
    fs::write(junk.join("kernel"), "not a kernel\n")?;
    let bad = What {
        loader: true,
        keep: true,
        ..with(&junk.join("kernel"))
    };
    refused(t, &m, &bad, "runs /boot/kernel.ABYSSBSD/kernel, not")?;
    refused(t, &m, &keep, "runs /boot/kernel.ABYSSBSD/kernel, not")?;

    deploy::deploy(t, &m, &with(kernel))?;
    says(t, "sysctl -n kern.bootfile", "/boot/kernel.test/kernel")?;
    says(
        t,
        "ls -d /boot/kernel*",
        "/boot/kernel\n/boot/kernel.ABYSSBSD\n/boot/kernel.test",
    )?;
    // Not once its files have changed.
    t.out("echo > /boot/kernel.test/more")?;
    refused(t, &m, &keep, "are not those the running kernel")?;
    t.out("rm /boot/kernel.test/more")?;
    deploy::deploy(t, &m, &keep)?;
    // Twice is as once: the old one is still that.
    deploy::deploy(t, &m, &keep)?;
    says(
        t,
        "cd /boot; ls -d kernel*/mark; diff -r kernel.ABYSSBSD kernel.test && echo same",
        "kernel.old/mark\nsame",
    )?;

    deploy::reboot(t)?;
    says(
        t,
        "sysctl -n kern.bootfile; kenv -q abyss.deploy || echo none",
        "/boot/kernel.ABYSSBSD/kernel\nnone",
    )
}

fn refused(t: &Target, m: &Machine<'_>, what: &What, why: &str) -> Result<()> {
    match deploy::deploy(t, m, what) {
        Err(e) if e.to_string().contains(why) => Ok(()),
        Err(e) => Err(format!("{what:?}: refused for another reason than {why:?}: {e}").into()),
        Ok(()) => Err(format!("{what:?}: not refused, though it {why}").into()),
    }
}

fn says(t: &Target, command: &str, want: &str) -> Result<()> {
    let said = t.out(command)?;
    if said.trim() == want {
        return Ok(());
    }
    Err(format!("`{command}` printed {said:?}, not {want:?}").into())
}
