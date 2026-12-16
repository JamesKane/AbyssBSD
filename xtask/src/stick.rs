// SPDX-License-Identifier: BSD-2-Clause
//! The USB stick that starts a test machine without another system on its
//! disk (docs/ONE-REPOSITORY.md section 5). `cargo xtask image --root stick`
//! makes its image; this is the boot case: the stick boots from USB on a
//! machine whose NVMe disk is blank, and root logs in with `ssh`. Then it
//! installs AbyssBSD on that disk ([`crate::install::over_ssh`]), which
//! boots without the stick.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::arch::Arch;
use crate::expect::Session;
use crate::net::{self, Lab};
use crate::qemu::{Vm, Vmm};
use crate::util::Result;
use crate::{build, image, install};

/// The machine's own disk, blank.
const DISK_BYTES: u64 = 8 << 30;
/// How much larger a stick is than the image: the table's backup copy is
/// then not at the stick's end, as on any real one.
const STICK_SPARE: u64 = 1 << 30;

/// What the stick's system must say, as (command, what its output must
/// hold, what that shows).
const CHECKS: &[(&str, &str, &str)] = &[
    ("uname -v", "AbyssBSD", "the kernel"),
    ("hostname", net::STICK_HOST, "the host name"),
    (
        "mount -p",
        "/dev/gpt/stickroot\t/\t",
        "the root is the stick's",
    ),
    (
        "gpart show -l da0",
        " stickroot ",
        "the root's disk is the USB one",
    ),
    ("mount -p", "\t/tmp\t", "/tmp is in memory"),
    (
        "geom disk list nda0",
        "Mediasize: 8589934592 ",
        "the blank disk",
    ),
    (
        "gpart show nda0 2>&1 || true",
        "No such geom",
        "nothing was written to the blank disk",
    ),
    (
        "diskinfo -s da0p2 nda0",
        "abyssstick",
        "a disk's serial number, asked of a partition",
    ),
    (
        "for l in root efi; do dd if=/dev/gpt/stick$l of=/dev/null bs=64k count=1 2>/dev/null && echo read $l; done | xargs",
        "read root read efi",
        "a mounted file system's label can be read",
    ),
    (
        "fsck_ffs -f -n / 2>&1",
        "Phase 5 ",
        "the root can be checked, by its label, while it is mounted",
    ),
    // Only a card the kernel heard arrive gives its address. Its link coming
    // up is announced the same way, and `devd` starts DHCP on that.
    (
        "ifconfig -l ether | tr ' ' '\\n' | while read -r i; do ifconfig $i ether; done | \
         tr -d : | grep -q \"ether $(uuidgen | cut -d- -f5)\" && echo heard",
        "heard",
        "the network card's arrival was announced",
    ),
];

/// The `<arch>-stick` boot case.
pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join("stick");
    fs::create_dir_all(&dir)?;
    let (key, public) = net::new_key(&dir)?;
    let cmdline = "boot_multicons=YES boot_serial=YES";
    let stick = dir.join("stick.img");
    let release_image = dir.join("release.img");
    {
        let _lock = image::lock()?;
        fs::copy(
            image::build_stick_root(arch, opts, cmdline, &public)?,
            &stick,
        )?;
        fs::copy(
            image::build_release_root(arch, opts, cmdline)?,
            &release_image,
        )?;
    }
    let file = fs::OpenOptions::new().write(true).open(&stick)?;
    file.set_len(file.metadata()?.len() + STICK_SPARE)?;
    let disk = dir.join("disk.img");
    let _ = fs::remove_file(&disk);
    fs::File::create(&disk)?.set_len(DISK_BYTES)?;

    let log = dir.join("boot.log");
    let (vm, lab) = net::networked(Vm {
        smp: 4,
        mem: "2G".into(),
        usb_boot: true,
        devices: vec![
            "-drive".into(),
            format!("if=none,id=own,format=raw,file={}", disk.display()),
            "-device".into(),
            "nvme,serial=abyssown,drive=own".into(),
        ],
        ..Vm::new(Vmm::Qemu, arch, stick)
    })?;
    let mut session = Session::start(vm, &log)?;
    let result = checks(&mut session, &lab, &key).and_then(|()| {
        install(arch, &lab, &key, public.trim(), &release_image)?;
        net::guest_ssh(&lab, &key, "shutdown -p now")?.output()?;
        Ok(())
    });
    let exited = session.finish(Duration::from_secs(300));
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the machine did not power off".into()),
        // Without the stick.
        (Ok(()), Ok(true)) => install::boot_and_check(
            Vmm::Qemu,
            arch,
            &disk,
            &dir.join("installed.log"),
            &[("grep -c abyss-net /root/.ssh/authorized_keys\n", "\n1\r\n")],
        )
        .map(|_| ())
        .map_err(|e| format!("the installed disk: {e}")),
    };
    if verdict.is_err() {
        println!("{arch}-stick: serial logs in {}", dir.display());
    }
    Ok(verdict)
}

/// Waits for the stick's system and holds it to [`CHECKS`].
fn checks(session: &mut Session, lab: &Lab, key: &Path) -> Result<()> {
    let patterns = ["login: ", "panic:", "mountroot>", "(no init)"];
    let hit = session.expect_any(&patterns, Duration::from_secs(900))?;
    if hit > 0 {
        return Err(format!("{:?} before a login prompt", patterns[hit]).into());
    }
    // The address can come after the prompt.
    let until = Instant::now() + Duration::from_secs(120);
    while !net::guest_ssh(lab, key, "true")?.output()?.status.success() {
        if Instant::now() > until {
            return Err("no ssh login within two minutes of the login prompt".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    for (command, want, what) in CHECKS {
        let out = net::guest_ssh(lab, key, command)?.output()?;
        let text = String::from_utf8_lossy(&out.stdout);
        if !text.contains(want) {
            return Err(format!(
                "{what}: `{command}` printed {text:?}{}",
                String::from_utf8_lossy(&out.stderr)
            )
            .into());
        }
    }
    Ok(())
}

/// Installs onto the blank disk from the stick, after the refusals that
/// must leave it alone.
fn install(arch: Arch, lab: &Lab, key: &Path, public: &str, image: &Path) -> Result<()> {
    let ssh = |command: &str| net::guest_ssh(lab, key, command);
    let install = install::OverSsh {
        arch,
        image,
        disk: "nda0",
        serial: "abyssown",
        swap: "512m",
        key: public,
        password: Some(install::PASSWORD),
        erase: false,
        ssh: &ssh,
    };
    let refused = |what: &str, why: &str, t: &install::OverSsh<'_>| match install::over_ssh(t) {
        Err(e) if e.to_string().contains(why) => Ok(()),
        Err(e) => Err(format!("{what}: refused for another reason: {e}")),
        Ok(()) => Err(format!("{what}: not refused")),
    };
    refused(
        "another serial number",
        "has serial number `abyssown`",
        &install::OverSsh {
            serial: "other",
            ..install
        },
    )?;
    refused(
        "the stick itself",
        "is in use",
        &install::OverSsh {
            disk: "da0",
            serial: "abyssstick",
            erase: true,
            ..install
        },
    )?;
    install::over_ssh(&install)?;
    refused("a disk with a table", "--erase destroys it", &install)?;
    Ok(())
}
