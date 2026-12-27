// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask --remote install-test`: the commands docs/system/installing.md marks
//! `sh install` put AbyssBSD on an empty disk (a file behind `md(4)`), and
//! that disk then boots, alone, in bhyve (x86_64) or QEMU (aarch64). The
//! guide's own text is what runs, so the two cannot drift apart.
//!
//! `cargo xtask install` runs them on a test machine started from a USB
//! stick ([`crate::stick`]), over `ssh`: AbyssBSD installing itself. Only
//! the copy differs, the image being here and not there.

use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::arch::Arch;
use crate::cli::Args;
use crate::expect::Session;
use crate::qemu::{self, Vm, Vmm};
use crate::util::{self, Result};
use crate::{build, image, multiuser};

/// The empty disk's size, and the swap the test asks of the guide.
const DISK_BYTES: u64 = 8 << 30;
const SWAP: &str = "512m";
/// What the test types when `pw` asks for root's password.
pub(crate) const PASSWORD: &str = "install-test";

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let arch = Arch::one_from_args(&mut args)?;
    args.finish()?;
    if !cfg!(target_os = "freebsd") {
        return Err("install-test needs FreeBSD's disk tools: use --remote".into());
    }
    let vmm = match arch {
        Arch::X86_64 => Vmm::Bhyve,
        Arch::Aarch64 | Arch::Riscv64 => Vmm::Qemu,
    };
    if qemu::skip_test("install-test", vmm, arch) {
        return Ok(());
    }
    let guide = fs::read_to_string(util::root().join("docs/system/installing.md"))?;
    let steps: String = install_blocks(&guide)?
        .into_iter()
        .map(|b| b.text)
        .collect();

    let opts = build::Options {
        release: true,
        ktest: false,
    };
    let img = {
        let _lock = image::lock()?;
        image::build_release_root(arch, opts, "boot_multicons=YES boot_serial=YES")?
    };
    let dir = util::root()
        .join("build")
        .join(arch.to_string())
        .join("install");
    fs::create_dir_all(&dir)?;
    let disk = dir.join("disk.img");
    let _ = fs::remove_file(&disk);
    fs::File::create(&disk)?.set_len(DISK_BYTES)?;

    {
        let md = Md::attach(&disk)?;
        let script = dir.join("install.sh");
        fs::write(
            &script,
            format!(
                "set -eux\nDISK={}\nIMAGE='{}'\nSWAPSIZE={SWAP}\n{}",
                md.name,
                img.display(),
                steps
            ),
        )?;
        // The guide's `pw -h 0` reads the password from standard input.
        let mut child = Command::new("doas")
            .arg("sh")
            .arg(&script)
            .stdin(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            writeln!(stdin, "{PASSWORD}")?;
        }
        let status = child.wait()?;
        if !status.success() {
            return Err(format!("the guide's install steps failed ({status})").into());
        }
    }

    let sound = boot_and_check(vmm, arch, &disk, &dir.join("boot.log"), &[])?;
    println!("{sound}install-test {arch}: PASS");
    Ok(())
}

/// Boots the installed `disk` ([`boot`]), then holds both its file systems
/// to be sound; returns what the checkers said.
pub(crate) fn boot_and_check(
    vmm: Vmm,
    arch: Arch,
    disk: &Path,
    log: &Path,
    more: &[(&str, &str)],
) -> Result<String> {
    boot(vmm, arch, disk, log, more)?;
    check_disk(disk)
}

/// Holds an installed disk's two file systems to be sound, from the build
/// server, the disk's machine powered off; returns what the checkers said.
pub(crate) fn check_disk(disk: &Path) -> Result<String> {
    let md = Md::attach(disk)?;
    let root = doas(&["fsck_ffs", "-f", "-n", &format!("/dev/{}p3", md.name)])?;
    if root.contains("? no") {
        return Err(format!("fsck_ffs found damage:\n{root}").into());
    }
    let esp = doas(&["fsck_msdosfs", "-n", &format!("/dev/{}p1", md.name)])?;
    Ok(format!("{root}{esp}"))
}

fn doas(args: &[&str]) -> Result<String> {
    util::output(Command::new("doas").args(args))
}

/// A file attached as a memory disk, detached on drop.
struct Md {
    name: String,
}

impl Md {
    fn attach(file: &Path) -> Result<Self> {
        let file = file.to_str().ok_or("a path that is not UTF-8")?;
        let name = doas(&["mdconfig", "-a", "-t", "vnode", "-f", file])?;
        let name = name.trim().to_owned();
        if !name.starts_with("md") {
            return Err(format!("mdconfig gave `{name}`").into());
        }
        Ok(Self { name })
    }
}

impl Drop for Md {
    fn drop(&mut self) {
        // The steps unmount themselves; this is for one that failed.
        let _ = doas(&["umount", "/mnt/abyss"]);
        if let Err(e) = doas(&["mdconfig", "-d", "-u", &self.name]) {
            eprintln!("xtask: {} left attached: {e}", self.name);
        }
    }
}

/// Boots the installed disk, logs in with the password set, and checks
/// what the guide promised.
fn boot(vmm: Vmm, arch: Arch, disk: &Path, log: &Path, more: &[(&str, &str)]) -> Result<()> {
    let vm = Vm {
        nvme: true,
        smp: 4,
        mem: "2G".into(),
        ..Vm::new(vmm, arch, disk.to_path_buf())
    };
    let minute = Duration::from_secs(60);
    let mut s = Session::start(vm, log)?;
    s.expect("login: ", 10 * minute)?;
    s.send("root\n")?;
    s.expect("Password:", minute)?;
    s.send(&format!("{PASSWORD}\n"))?;
    s.expect(multiuser::ROOT_PROMPT, minute)?;
    for (command, answer) in [
        ("uname -v | cut -d' ' -f1\n", "\nAbyssBSD\r\n"),
        (
            "mount | grep -q ' on / .*journaled soft-updates' && echo suj-$((6*7))\n",
            "\nsuj-42\r\n",
        ),
        ("swapinfo | grep -c '^/dev/gpt/abyssswap '\n", "\n1\r\n"),
        (
            "service sshd status >/dev/null && echo sshd-$((6*7))\n",
            "\nsshd-42\r\n",
        ),
        // The root grew past the image into its partition.
        (
            "[ $(df -k / | awk 'NR == 2 { print $2 }') -gt 5000000 ] && echo grown-$((6*7))\n",
            "\ngrown-42\r\n",
        ),
    ]
    .iter()
    .chain(more)
    {
        s.send(command)?;
        s.expect(answer, minute)?;
    }
    s.send("shutdown -p now\n")?;
    if !s.finish(5 * minute)? {
        return Err("the installed system did not power off".into());
    }
    Ok(())
}

/// One of the guide's blocks.
struct Block {
    text: String,
    /// Marked `sh install copy`: it copies the image, a file on the
    /// machine it runs on.
    copy: bool,
}

/// The text of every block marked `sh install`, in order. They run as
/// root on the build server, so a device they name must be the target disk
/// or the image's (or the swap label they write into `fstab`).
fn install_blocks(guide: &str) -> Result<Vec<Block>> {
    let mut blocks = Vec::new();
    let mut open: Option<Block> = None;
    for line in guide.lines() {
        match &mut open {
            None if matches!(line.trim(), "```sh install" | "```sh install copy") => {
                open = Some(Block {
                    text: String::new(),
                    copy: line.trim().ends_with(" copy"),
                });
            }
            Some(_) if line.trim() == "```" => blocks.extend(open.take()),
            Some(block) => {
                for after in line.split("/dev/").skip(1) {
                    if !["${DISK}", "${md}", "gpt/abyssswap"]
                        .iter()
                        .any(|ok| after.starts_with(ok))
                    {
                        return Err(format!("an install step names another device: {line}").into());
                    }
                }
                block.text.push_str(line);
                block.text.push('\n');
            }
            None => {}
        }
    }
    if open.is_some() || blocks.is_empty() {
        return Err("docs/system/installing.md: no `sh install` blocks, or one left open".into());
    }
    Ok(blocks)
}

/// An install from a stick: what to put, and where.
pub(crate) struct OverSsh<'a> {
    pub(crate) arch: Arch,
    /// A `release` image ([`image::build_release_root`]).
    pub(crate) image: &'a Path,
    /// The disk to take (`nda0`), and the serial number it must have.
    pub(crate) disk: &'a str,
    pub(crate) serial: &'a str,
    pub(crate) swap: &'a str,
    /// Root's public key on the installed system.
    pub(crate) key: &'a str,
    /// Root's password there; without one it keeps the base's, none.
    pub(crate) password: Option<&'a str>,
    /// The disk may hold a partition table, which is destroyed.
    pub(crate) erase: bool,
    /// An `ssh` running a command as root on the machine.
    pub(crate) ssh: &'a dyn Fn(&str) -> Result<Command>,
}

/// `cargo xtask install --arch A --image FILE --host H --disk D --serial S
/// [--erase] [--swap SIZE] [--authorized-key K] [--password-file F]`.
pub(crate) fn cmd_over_ssh(mut args: Args) -> Result<()> {
    let arch = Arch::one_from_args(&mut args)?;
    let mut need = |name: &str| -> Result<String> {
        Ok(args
            .take_value(name)?
            .ok_or_else(|| format!("install needs {name}"))?)
    };
    let (image, host) = (PathBuf::from(need("--image")?), need("--host")?);
    let (disk, serial) = (need("--disk")?, need("--serial")?);
    let swap = args.take_value("--swap")?.unwrap_or_else(|| "8g".into());
    let key = match args.take_value("--authorized-key")? {
        Some(k) => k,
        None => {
            let path = home()?.join(".ssh/id_ed25519.pub");
            fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?
        }
    };
    let password = args
        .take_value("--password-file")?
        .map(fs::read_to_string)
        .transpose()?;
    let erase = args.take_flag("--erase");
    args.finish()?;
    if host.starts_with('-') {
        return Err(format!("not a host: `{host}`").into());
    }
    // A stick makes its host keys on its first boot, and the machine's
    // address may have been another system's: kept apart, as `deploy` does.
    let known = home()?.join(".ssh/known_hosts.abyss-stick");
    let ssh = |command: &str| -> Result<Command> {
        let mut c = Command::new("ssh");
        c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"]);
        c.args(["-o", "StrictHostKeyChecking=accept-new", "-o"]);
        c.arg(format!("UserKnownHostsFile={}", known.display()));
        c.args([&format!("root@{host}"), command]);
        Ok(c)
    };
    over_ssh(&OverSsh {
        arch,
        image: &image,
        disk: &disk,
        serial: &serial,
        swap: &swap,
        key: key.trim(),
        password: password.as_deref().map(|p| p.trim_end_matches('\n')),
        erase,
        ssh: &ssh,
    })?;
    println!(
        "installed on {disk} ({serial}) at {host}. Take the stick out, or pick the disk in the firmware's menu, to boot it."
    );
    Ok(())
}

fn home() -> Result<PathBuf> {
    Ok(std::env::var_os("HOME").ok_or("HOME is not set")?.into())
}

/// Runs the guide's steps on a machine started from a stick. The machine
/// must say it is one, and that `disk` has the serial number given, holds
/// nothing in use, and (without `erase`) no partition table; only then is
/// anything written.
pub(crate) fn over_ssh(t: &OverSsh<'_>) -> Result<()> {
    let guide = fs::read_to_string(util::root().join("docs/system/installing.md"))?;
    let [before, after] = remote_scripts(&guide, t.disk, t.swap, t.key, t.password.is_some())?;
    let parts = image::partitions(t.image)?;
    let [esp, root] = parts.as_slice() else {
        return Err(format!("{}: not two partitions", t.image.display()).into());
    };

    let facts = util::output(&mut (t.ssh)(&preflight(t.disk))?)?;
    check_facts(&facts, t)?;
    if facts.contains("table=yes") {
        println!("install: destroying the partition table of {}", t.disk);
        util::run(&mut (t.ssh)(&format!("gpart destroy -F {}", t.disk))?)?;
    }
    run_script(t, &before, None)?;
    for (range, number) in [(esp, 1), (root, 3)] {
        send(t, range, &format!("/dev/{}p{number}", t.disk))?;
    }
    run_script(t, &after, t.password)
}

/// What the machine is asked before anything is written. `disk` has been
/// checked to be a plain name.
fn preflight(disk: &str) -> String {
    format!(
        "echo \"kernel=$(uname -v)\"; echo \"arch=$(uname -p)\"; \
         mount -p | grep -q '^/dev/gpt/stickroot[[:space:]]*/[[:space:]]' && echo stick=yes; \
         echo \"serial=$(geom disk list {disk} | sed -n 's/^ *ident: //p')\"; \
         gpart show {disk} >/dev/null 2>&1 && echo table=yes; \
         for l in $(gpart show -lp {disk} 2>/dev/null | awk '$4 != \"\" {{ print $4 }}'); do \
         echo \"label=$l\"; done; \
         {{ mount -p; swapctl -l; }} | awk '{{ print \"used=\" $1 }}'; \
         gpart show -p {disk} 2>/dev/null | awk '$3 ~ /^{disk}/ {{ print \"part=/dev/\" $3 }}'"
    )
}

/// Refuses a machine or a disk that is not what `t` names.
fn check_facts(facts: &str, t: &OverSsh<'_>) -> Result<()> {
    let all = |name: &str| -> Vec<&str> {
        facts
            .lines()
            .filter_map(|l| l.strip_prefix(name)?.strip_prefix('='))
            .collect()
    };
    let one = |name: &str| all(name).first().copied().unwrap_or_default();
    if !one("kernel").starts_with("AbyssBSD") || one("stick") != "yes" {
        return Err("the machine is not running AbyssBSD from a stick".into());
    }
    let want = match t.arch {
        Arch::X86_64 => "amd64",
        Arch::Aarch64 => "aarch64",
        Arch::Riscv64 => "riscv64",
    };
    if one("arch") != want {
        return Err(format!("the machine is {}, not {want}", one("arch")).into());
    }
    if t.serial.is_empty() || one("serial") != t.serial {
        return Err(format!(
            "{} has serial number `{}`, not `{}`",
            t.disk,
            one("serial"),
            t.serial
        )
        .into());
    }
    let labels: Vec<String> = all("label")
        .iter()
        .map(|l| format!("/dev/gpt/{l}"))
        .collect();
    let parts = all("part");
    if let Some(used) = all("used").iter().find(|u| {
        parts.contains(u)
            || labels.iter().any(|l| l == *u)
            || u.strip_prefix("/dev/") == Some(t.disk)
    }) {
        return Err(format!("{} is in use: {used}", t.disk).into());
    }
    if one("table") == "yes" && !t.erase {
        return Err(format!(
            "{} holds a partition table ({}); --erase destroys it",
            t.disk,
            all("label").join(", ")
        )
        .into());
    }
    Ok(())
}

/// The guide's steps before and after the copy, as scripts for the
/// machine. Every value goes into a root shell, so each is held to a
/// plain word first.
fn remote_scripts(
    guide: &str,
    disk: &str,
    swap: &str,
    key: &str,
    password: bool,
) -> Result<[String; 2]> {
    for (what, value) in [("disk", disk), ("swap size", swap)] {
        if value.is_empty() || !value.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!("not a {what}: `{value}`").into());
        }
    }
    let plain = |b: u8| b.is_ascii_alphanumeric() || b" +/=@._-".contains(&b);
    if !(key.starts_with("ssh-") || key.starts_with("ecdsa-")) || !key.bytes().all(plain) {
        return Err(format!("not an OpenSSH public key: `{key}`").into());
    }
    let head = format!("set -eux\nDISK={disk}\nSWAPSIZE={swap}\n");
    let mut scripts = [head.clone(), head];
    let mut at = 0;
    for block in install_blocks(guide)? {
        if block.copy {
            at = 1;
            continue;
        }
        for line in block.text.lines() {
            if !password && line.contains("usermod root -h 0") {
                continue;
            }
            if line.starts_with("umount ") {
                // The guide's optional step, which a test machine needs.
                scripts[at].push_str(&format!(
                    "mkdir -p -m 700 /mnt/abyss/root/.ssh\n\
                     echo '{key}' > /mnt/abyss/root/.ssh/authorized_keys\n\
                     chmod 600 /mnt/abyss/root/.ssh/authorized_keys\n\
                     echo 'sshd_flags=\"-o PermitRootLogin=prohibit-password\"' >> /mnt/abyss/etc/rc.conf\n"
                ));
            }
            scripts[at].push_str(line);
            scripts[at].push('\n');
        }
    }
    Ok(scripts)
}

/// Runs `script` on the machine, with `input` on its standard input.
fn run_script(t: &OverSsh<'_>, script: &str, input: Option<&str>) -> Result<()> {
    let mut child = (t.ssh)(&format!("sh -c {}", crate::remote::quote(script)))?
        .stdin(Stdio::piped())
        .spawn()?;
    if let (Some(mut stdin), Some(input)) = (child.stdin.take(), input) {
        writeln!(stdin, "{input}")?;
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("the guide's install steps failed on the machine ({status})").into());
    }
    Ok(())
}

/// Writes the bytes of `range` in the image to `device` on the machine.
fn send(t: &OverSsh<'_>, range: &std::ops::Range<u64>, device: &str) -> Result<()> {
    let mut file = fs::File::open(t.image)?;
    file.seek(SeekFrom::Start(range.start))?;
    let len = range.end - range.start;
    println!("install: {} MiB to {device}", len >> 20);
    // `ssh` gives short reads: the output block size makes whole ones.
    let mut child = (t.ssh)(&format!("dd of={device} ibs=64k obs=1m"))?
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = match child.stdin.take() {
        Some(mut stdin) => std::io::copy(&mut file.take(len), &mut stdin),
        None => Ok(0),
    };
    let status = child.wait()?;
    if !status.success() || sent? != len {
        return Err(format!("copying to {device} failed ({status})").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{install_blocks, remote_scripts};

    /// What a machine on a stick runs: the guide's steps but the copy, the
    /// password only when one is given, and the key before the root is
    /// unmounted.
    #[test]
    fn the_sticks_steps() {
        let guide =
            std::fs::read_to_string(crate::util::root().join("docs/system/installing.md")).unwrap();
        let [before, after] =
            remote_scripts(&guide, "nda0", "8g", "ssh-ed25519 AAAA me", false).unwrap();
        assert!(before.contains("DISK=nda0\n") && before.contains("gpart create -s gpt $DISK"));
        assert!(!before.contains("$IMAGE") && !after.contains("$IMAGE"));
        assert!(!after.contains("usermod root"));
        assert!(after.find("authorized_keys").unwrap() < after.rfind("umount").unwrap());
        let [_, after] = remote_scripts(&guide, "nda0", "8g", "ssh-ed25519 AAAA me", true).unwrap();
        assert!(after.contains("usermod root -h 0"));
        assert!(remote_scripts(&guide, "nda0; reboot", "8g", "ssh-ed25519 A", false).is_err());
        assert!(remote_scripts(&guide, "nda0", "8g", "ssh-ed25519 A'; x", false).is_err());
    }

    #[test]
    fn the_guides_steps() {
        let guide =
            std::fs::read_to_string(crate::util::root().join("docs/system/installing.md")).unwrap();
        let blocks = install_blocks(&guide).unwrap();
        // The stick's install puts its own copy where the guide's is.
        assert_eq!(blocks.iter().filter(|b| b.copy).count(), 1);
        assert!(blocks[1].copy && blocks[1].text.contains("$IMAGE"));
        let steps: String = blocks.into_iter().map(|b| b.text).collect();
        assert!(steps.starts_with("gpart create -s gpt $DISK\n"));
        assert!(steps.ends_with("umount /mnt/abyss\n"));
        // The step that destroys a table is the reader's, not the test's.
        assert!(!steps.contains("gpart destroy"));
    }

    #[test]
    fn another_disk_is_refused() {
        assert!(install_blocks("```sh install\ndd of=/dev/nda0\n```\n").is_err());
        assert!(install_blocks("```sh\ndd of=/dev/nda0\n```\n").is_err());
    }
}
