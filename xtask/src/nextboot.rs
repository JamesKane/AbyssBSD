// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-nextboot` boot case (docs/system/installing.md §11):
//! an installed system boots another kernel once with `nextboot(8)`, and
//! the normal one at the reset after it.
//!
//! The other kernel starts single-user and panics there: `rc` removes
//! `/boot/nextboot.conf` on every multi-user boot (`rc.d/root`), which
//! would hide a loader that does not switch it off. A kernel that does not
//! load is tried too.

use std::fs;
use std::time::Duration;

use crate::arch::Arch;
use crate::expect::{Session, Step, step};
use crate::multiuser::ROOT_PROMPT;
use crate::qemu::{Vm, Vmm};
use crate::util::Result;
use crate::{build, image};

const MINUTE: Duration = Duration::from_secs(60);

const SET_PROMPT: Step = step("PS1='@''sh> '\n", "\n", "set the prompt");

/// The installed system, and how it is told to boot the other kernel.
const ARM: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile kern.module_path\n",
        "\n/boot/kernel.ABYSSBSD/kernel\r\n/boot/kernel.ABYSSBSD;/boot/modules;",
        "the normal kernel runs",
    ),
    step(
        "cp -Rp /boot/kernel.ABYSSBSD /boot/kernel.test && echo copied-$?\n",
        "\ncopied-0\r\n",
        "another kernel",
    ),
    step(
        "nextboot -k kernel.test -o '-s' -e abyss.words='two words' \
         -e kern.panic_reboot_wait_time=1 && head -1 /boot/nextboot.conf\n",
        "\nnextboot_enable=\"YES\"\r\n",
        "nextboot",
    ),
];

/// The other kernel, single-user.
const ONCE: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile kern.module_path\n",
        "\n/boot/kernel.test/kernel\r\n/boot/kernel.test;/boot/modules;",
        "the other kernel runs, with its modules",
    ),
    step(
        "kldstat -v | grep -o '(/boot.*kernel)'\n",
        "\n(/boot/kernel.test/kernel)\r\n",
        "kldstat names it",
    ),
    step(
        "kenv abyss.words\n",
        "\ntwo words\r\n",
        "a variable with a space",
    ),
    step(
        "head -1 /boot/nextboot.conf | tr ' ' _\n",
        "\nnextboot_enable=\"NO\"_\r\n",
        "the file is switched off on the disk",
    ),
    step(
        "grep -c '^kernel=\"kernel.test\"$' /boot/nextboot.conf\n",
        "\n1\r\n",
        "the rest of it is as it was",
    ),
];

/// The normal kernel after the panic; then a kernel that is not one.
const AFTER: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile; kenv -q abyss.words || echo none-$?\n",
        "\n/boot/kernel.ABYSSBSD/kernel\r\nnone-255\r\n",
        "the normal kernel runs, with none of the settings",
    ),
    step(
        "mkdir /boot/kernel.bad && echo junk > /boot/kernel.bad/kernel && \
         nextboot -k kernel.bad -o '-s' && echo armed-$?\n",
        "\narmed-0\r\n",
        "nextboot, with a file that is not a kernel",
    ),
];

const LAST: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile\n",
        "\n/boot/kernel.ABYSSBSD/kernel\r\n",
        "the normal kernel runs",
    ),
    // As an install from before the kernel had its own directory, with one there that is not
    // for this loader: the kernel's note names another owner, and it has no export table by
    // the name that stands for one.
    step(
        "cd /boot && mv kernel.ABYSSBSD/* kernel/ && \
         LC_ALL=C sed -e 's/AbyssBSD/OtherBSD/g' -e 's/abyss_exports/other_exports/g' \
         kernel/kernel > kernel.ABYSSBSD/kernel && cd / && echo moved-$?\n",
        "\nmoved-0\r\n",
        "the kernel where FreeBSD's is, and another system's in its place",
    ),
];

/// The loader passed over the kernel that is not ours.
const OLD_PLACE: &[Step] = &[
    SET_PROMPT,
    step(
        "sysctl -n kern.bootfile kern.module_path\n",
        "\n/boot/kernel/kernel\r\n/boot/kernel;/boot/modules;",
        "the kernel in /boot/kernel runs",
    ),
];

pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join("nextboot");
    fs::create_dir_all(&dir)?;
    let disk = dir.join("disk.img");
    {
        let _lock = image::lock()?;
        let cmdline = "boot_multicons=YES boot_serial=YES";
        fs::copy(image::build_installed_root(arch, opts, cmdline)?, &disk)?;
    }
    let vm = Vm {
        nvme: true,
        smp: 4,
        mem: "2G".into(),
        allow_reset: true,
        ..Vm::new(Vmm::Qemu, arch, disk.clone())
    };
    let mut session = Session::start(vm, &dir.join("boot.log"))?;
    let result = boots(&mut session);
    let exited = session.finish(5 * MINUTE);
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the machine did not power off".into()),
        // The loader wrote to it, twice.
        (Ok(()), Ok(true)) => crate::test::root_left_clean(&disk),
    };
    if verdict.is_err() {
        println!("{arch}-nextboot: serial log in {}", dir.display());
    }
    Ok(verdict)
}

fn boots(s: &mut Session) -> Result<()> {
    log_in(s)?;
    s.script(ARM, 2 * MINUTE)?;
    s.send("shutdown -r now\n")?;

    s.expect("nextboot.conf used, and switched off", 5 * MINUTE)?;
    s.expect("RETURN for /bin/sh:", 10 * MINUTE)?;
    s.send("\n")?;
    s.expect("# ", MINUTE)?;
    s.script(ONCE, MINUTE)?;
    s.send("sysctl debug.kdb.panic=1\n")?;
    s.expect("kdb_sysctl_panic", MINUTE)?;

    log_in(s)?;
    s.script(AFTER, MINUTE)?;
    s.send("shutdown -r now\n")?;

    s.expect("no kernel \"kernel.bad\" that loads", 5 * MINUTE)?;
    log_in(s)?;
    s.script(LAST, MINUTE)?;
    s.send("shutdown -r now\n")?;

    s.expect(
        "/boot/kernel.ABYSSBSD/kernel passed over: not a kernel of AbyssBSD",
        5 * MINUTE,
    )?;
    log_in(s)?;
    s.script(OLD_PLACE, MINUTE)?;
    s.send("shutdown -p now\n")
}

/// Waits for a multi-user system and logs in.
fn log_in(s: &mut Session) -> Result<()> {
    let patterns = ["login: ", "RETURN for /bin/sh:", "mountroot>", "(no init)"];
    let hit = s.expect_any(&patterns, 15 * MINUTE)?;
    if hit > 0 {
        return Err(format!("{:?} before a login prompt", patterns[hit]).into());
    }
    s.send("root\n")?;
    s.expect(ROOT_PROMPT, 2 * MINUTE)
}
