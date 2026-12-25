// SPDX-License-Identifier: BSD-2-Clause
//! `cargo xtask deploy --machine x870e|opi6p [--kernel FILE] [--host H] [--reboot] [--keep]
//! [--loader] [--dry-run]`: tries a kernel on a reference machine's AbyssBSD disk for one boot, and
//! makes it the machine's kernel.
//!
//! The machine must be running AbyssBSD from its designated disk. Before anything is written:
//!
//! - `kern.version` says AbyssBSD;
//! - `/` is mounted from `gpt/abyssroot`, and `gpt/abyssroot` and `gpt/abyssefi` are partitions
//!   of one disk (`kern.geom.conftxt`);
//! - that disk's serial number (`camcontrol identify`) is the machine's designated one
//!   (docs/hardware/platforms.md: the X870E's media NVMe, the Orange Pi's Samsung 990 PRO);
//! - the machine's AbyssBSD boot entry points at that disk's `abyssefi` partition (its
//!   `efibootmgr -v` device path names the partition's GPT UUID);
//! - the loader that entry starts reads `nextboot.conf`.
//!
//! Then the kernel and the modules beside its file, if any (they load only into the kernel of their
//! own build, docs/drivers/modules.md §5.3), go to `/boot/kernel.test`, their SHA-256s checked, and
//! `nextboot(8)` has the loader boot that directory once; BootNext is set to the AbyssBSD entry
//! (the firmware's default boots another system on both machines). The machine's own kernel is not touched:
//! whatever becomes of the new kernel, the boot after it is the old one's. With `--reboot` the
//! machine restarts, and the command waits for it to come back on the new kernel: not on the old
//! one, which the loader takes when the new one does not load and which follows a panic.
//!
//! `--keep` makes it the machine's kernel, after `--reboot` or on its own later. It takes only the
//! files the running kernel was started from: `nextboot` gave that boot their digest
//! (`abyss.deploy`). The kernel's directory is
//! `/boot/kernel.ABYSSBSD`, or `/boot/kernel` on a system installed before there was one
//! (docs/designs/pkgbase.md §2); the old one is kept as `/boot/kernel.old`.
//!
//! The loader on the machine must know `nextboot.conf`. `--loader` replaces it with this tree's,
//! keeping the old one as `.prev` beside it. `--dry-run` runs the checks only.
//!
//! The kernel is `--kernel FILE`, else a release build for the machine's architecture.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::arch::Arch;
use crate::build::{self, Options};
use crate::cli::Args;
use crate::util::{self, Result};

/// A reference machine AbyssBSD may be deployed to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Machine<'a> {
    pub(crate) name: &'a str,
    pub(crate) arch: Arch,
    /// The last known address (DHCP: it moves; `--host` or `ABYSS_<NAME>_HOST` overrides it), as in
    /// `.claude/skills/hardware-run/references/machines.md`.
    pub(crate) host: &'a str,
    /// The serial number of the one disk AbyssBSD may write.
    pub(crate) serial: &'a str,
    /// The firmware boot entry of AbyssBSD on that disk.
    pub(crate) boot_entry: &'a str,
}

const MACHINES: &[Machine<'static>] = &[
    Machine {
        name: "x870e",
        arch: Arch::X86_64,
        host: "192.168.0.34",
        // WD PC SN740 256 GB, the media NVMe (docs/hardware/platforms.md §5).
        serial: "24413C804394",
        boot_entry: "0003",
    },
    Machine {
        name: "opi6p",
        arch: Arch::Aarch64,
        host: "192.168.0.9",
        // Samsung 990 PRO 1 TB (docs/hardware/platforms.md §4); the Crucial boot NVMe is never written.
        serial: "S7LANU0Y715456L",
        // Since 2026-12-20 (Boot0007 now starts another project's system).
        boot_entry: "000C",
    },
];

const ROOT_LABEL: &str = "gpt/abyssroot";
const ESP_LABEL: &str = "gpt/abyssefi";
/// Where the ESP is mounted.
const ESP: &str = "/boot/efi";

pub(crate) fn cmd(mut args: Args) -> Result<()> {
    let name = args
        .take_value("--machine")?
        .ok_or("--machine x870e|opi6p")?;
    let m = *MACHINES
        .iter()
        .find(|m| m.name == name)
        .ok_or_else(|| format!("unknown machine `{name}` (x870e, opi6p)"))?;
    let kernel = args.take_value("--kernel")?.map(PathBuf::from);
    let env_host = std::env::var(format!("ABYSS_{}_HOST", m.name.to_uppercase())).ok();
    let host = args
        .take_value("--host")?
        .or(env_host)
        .unwrap_or_else(|| m.host.to_owned());
    let known_hosts = args.take_value("--known-hosts")?.map_or_else(
        || {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".ssh/known_hosts.abyss")
        },
        PathBuf::from,
    );
    let what = What {
        kernel,
        reboot: args.take_flag("--reboot"),
        keep: args.take_flag("--keep"),
        loader: args.take_flag("--loader"),
        dry: args.take_flag("--dry-run"),
    };
    args.finish()?;
    let options = [
        "BatchMode=yes",
        "ConnectTimeout=10",
        "StrictHostKeyChecking=accept-new",
        &format!("UserKnownHostsFile={}", known_hosts.display()),
    ]
    .map(str::to_owned)
    .to_vec();
    deploy(&Target { host, options }, &m, &what)
}

/// What is asked of [`deploy`].
#[derive(Debug, Default)]
pub(crate) struct What {
    pub(crate) kernel: Option<PathBuf>,
    pub(crate) reboot: bool,
    pub(crate) keep: bool,
    pub(crate) loader: bool,
    pub(crate) dry: bool,
}

pub(crate) fn deploy(t: &Target, m: &Machine<'_>, what: &What) -> Result<()> {
    // On its own, it keeps what an earlier run tried.
    let only_keep = what.keep && !what.reboot;
    if only_keep && (what.kernel.is_some() || what.loader) {
        return Err(
            "--keep takes the kernel the machine is running: with --kernel or --loader, \
                    it needs --reboot, to run that one first"
                .into(),
        );
    }
    println!("deploy: checking {} at {}", m.name, t.host);
    let facts = preflight(t, m)?;
    println!(
        "deploy: AbyssBSD on {} (serial {}), root {}, ESP {} (Boot{} points at it)",
        facts.disk, m.serial, facts.root_part, facts.esp_part, m.boot_entry
    );
    if only_keep {
        let digest = running_the_trial(t)?;
        if what.dry {
            println!("deploy: dry run, nothing written");
            return Ok(());
        }
        return keep(t, &digest);
    }
    if !facts.one_shot && !what.loader {
        return Err(format!(
            "the loader on {} ({}) does not read nextboot.conf, so a kernel cannot be tried for \
             one boot: nothing written. --loader replaces it with this tree's",
            m.name, facts.loader
        )
        .into());
    }
    if what.dry {
        println!("deploy: dry run, nothing written");
        return Ok(());
    }

    let opts = Options {
        release: true,
        ktest: false,
    };
    let kernel = match &what.kernel {
        Some(k) => k.clone(),
        None => build::all(m.arch, opts)?.kernel,
    };
    if what.loader {
        install_loader(t, &build::loader(m.arch, opts)?, &facts.loader)?;
    }
    let digest = stage(t, &kernel, m.arch)?;
    t.out(&format!(
        "nextboot -k {TRIAL} -e {DIGEST}={digest} -e {PANIC_WAIT} > /dev/null && sync && \
         efibootmgr -n -b {} > /dev/null",
        m.boot_entry
    ))?;
    println!(
        "deploy: the next boot alone takes /boot/{TRIAL}; BootNext = Boot{}",
        m.boot_entry
    );
    let then = format!("cargo xtask deploy --machine {} --keep", m.name);
    if !what.reboot {
        println!("deploy: once it runs that kernel, `{then}` makes it the machine's");
        return Ok(());
    }
    reboot(t)?;
    if running_the_trial(t)? != digest {
        return Err("the machine runs another kernel than the one just copied".into());
    }
    if what.keep {
        return keep(t, &digest);
    }
    println!(
        "deploy: the boot after this one takes the machine's own kernel again; `{then}` keeps this kernel"
    );
    Ok(())
}

/// Where a kernel is tried from, in `/boot`.
const TRIAL: &str = "kernel.test";
/// The kernel environment's name for the digest of the files being tried.
const DIGEST: &str = "abyss.deploy";
/// A panic resets the machine, whatever its own settings say: nobody is watching.
const PANIC_WAIT: &str = "kern.panic_reboot_wait_time=15";

/// Restarts the machine, and waits until it answers again.
pub(crate) fn reboot(t: &Target) -> Result<()> {
    let before = t.out("sysctl -n kern.boottime")?;
    // The connection may drop before the command returns.
    let _ = t
        .ssh("shutdown -r now")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!("deploy: rebooting");
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(10));
        if let Ok(now) = t.out("sysctl -n kern.boottime")
            && now != before
        {
            break;
        }
        if start.elapsed() > Duration::from_secs(600) {
            return Err(
                "the machine did not come back within 10 minutes. Its next boot of AbyssBSD \
                 takes the old kernel"
                    .into(),
            );
        }
    }
    println!("deploy: back after {} s", start.elapsed().as_secs());
    Ok(())
}

/// Checks that the machine runs the kernel in `/boot/kernel.test`, and that the files there are
/// still those it was started from; their digest.
fn running_the_trial(t: &Target) -> Result<String> {
    let said = t.out(&format!(
        "sysctl -n kern.version | head -1; sysctl -n kern.bootfile; \
         kenv -q {DIGEST} || echo none; {} || echo none",
        digest_of(&format!("/boot/{TRIAL}"))
    ))?;
    println!("deploy: running {}", said.lines().next().unwrap_or(""));
    tried(&said)
}

/// The digest in what [`running_the_trial`] asked: a version, the kernel's file, the digest the
/// boot was given, and that of the files now.
fn tried(said: &str) -> Result<String> {
    let mut lines = said.lines().map(str::trim);
    let mut next = || lines.next().unwrap_or("");
    let (version, file, given, now) = (next(), next(), next(), next());
    if !version.contains("AbyssBSD") {
        return Err(format!("the machine runs another system: `{version}`").into());
    }
    if file != format!("/boot/{TRIAL}/kernel") {
        return Err(format!(
            "the machine runs {file}, not the kernel in /boot/{TRIAL}: that one did not load, \
             did not stay up, or was not booted. The machine's own kernel is as it was"
        )
        .into());
    }
    if given.len() != 64 || given != now {
        return Err(format!(
            "the files in /boot/{TRIAL} are not those the running kernel was started from"
        )
        .into());
    }
    Ok(now.to_owned())
}

/// The shell for one SHA-256 of all the files in `dir`, their names included.
fn digest_of(dir: &str) -> String {
    format!("{{ cd {dir} && sha256 * | sha256 -q; }} 2> /dev/null")
}

/// The directory of the machine's own kernel, in `/boot`: the one its loader takes first of those
/// there are.
fn own_kernel(t: &Target) -> Result<String> {
    let own = bootproto::KERNEL_DIR;
    let dir = t.out(&format!(
        "for d in {own} /boot/kernel; do test -f $d/kernel && {{ echo ${{d#/boot/}}; break; }}; done"
    ))?;
    match dir.trim() {
        "" => Err(format!("no kernel in {own} or /boot/kernel").into()),
        d => Ok(d.to_owned()),
    }
}

/// Makes the files in `/boot/kernel.test` those of the machine's own kernel ([`own_kernel`]), and
/// what was there `/boot/kernel.old`. At every moment its directory holds a whole kernel, as the loader needs:
/// so each file is moved into place, the kernel last. They stay in `/boot/kernel.test` too, where
/// the running kernel still loads its modules from. All of it is by links, which take no room: a
/// disk too full for it would leave neither the old kernel nor the new.
fn keep(t: &Target, digest: &str) -> Result<()> {
    let own = own_kernel(t)?;
    let of_kernel = digest_of(&format!("/boot/{own}"));
    // Again would lose the old one.
    if t.out(&of_kernel)?.trim() == digest {
        println!("deploy: /boot/{own} is this kernel already");
        return Ok(());
    }
    let kept = t.out(&format!(
        "set -e; cd /boot; rm -rf kernel.old; cp -Rpl {own} kernel.old; sync; \
         cd {TRIAL}; \
         for f in *; do ln -f $f ../{own}/$f.new; done; sync; \
         for f in *; do test $f = kernel || mv -f ../{own}/$f.new ../{own}/$f; done; \
         mv -f ../{own}/kernel.new ../{own}/kernel; \
         cd ../{own}; for f in *; do test -e ../{TRIAL}/$f || rm -rf $f; done; sync; \
         rm -f /boot/abyss/upgrading; {of_kernel}"
    ))?;
    if kept.trim() != digest {
        return Err(format!(
            "/boot/{own} is not what /boot/{TRIAL} is: look at it before the next reset \
             (the old one is /boot/kernel.old)"
        )
        .into());
    }
    println!("deploy: kept: /boot/{own} is this kernel, /boot/kernel.old the one before it");
    Ok(())
}

/// Puts `kernel` and the modules beside it into `/boot/kernel.test`, each file checked; the
/// digest of them all.
fn stage(t: &Target, kernel: &Path, arch: Arch) -> Result<String> {
    // `--kernel` may name the file anything; what boots is `kernel`.
    let mut files = vec![(kernel.to_path_buf(), "kernel".to_owned())];
    let modules = modules_beside(kernel, arch);
    if modules.is_empty() {
        println!("deploy: no modules beside the kernel: it will have none");
    } else {
        // With which of them `devmatch` loads for which device.
        let hints = kernel.with_file_name(crate::module::HINTS);
        for file in modules.into_iter().chain([hints]) {
            let name = file.file_name().and_then(|n| n.to_str());
            let name = name.ok_or("a module's name is not text")?.to_owned();
            files.push((file, name));
        }
    }
    let new = format!("/boot/{TRIAL}.new");
    t.out(&format!("rm -rf {new} && mkdir {new}"))?;
    for (file, name) in &files {
        copy(t, file, &format!("{new}/{name}"))?;
    }
    let digest = t.out(&format!(
        "set -e; cd /boot; rm -rf {TRIAL}; mv {new} {TRIAL}; sync; {}",
        digest_of(&format!("/boot/{TRIAL}"))
    ))?;
    Ok(digest.trim().to_owned())
}

/// Copies `file` to `at`, and checks its SHA-256 there.
fn copy(t: &Target, file: &Path, at: &str) -> Result<()> {
    let hash = sha256_local(file)?;
    println!("deploy: {at} from {} ({hash})", file.display());
    util::run(t.scp(file, at).stdout(Stdio::null()))?;
    let there = t.out(&format!("sha256 -q {at}"))?;
    if there.trim() != hash {
        return Err(format!("{at} hashes to {}, not {hash}", there.trim()).into());
    }
    Ok(())
}

/// Replaces the loader `at`, keeping the old one beside it.
fn install_loader(t: &Target, file: &Path, at: &str) -> Result<()> {
    copy(t, file, &format!("{at}.new"))?;
    t.out(&format!(
        "set -e; cp -p {at} {at}.prev; sync; mv -f {at}.new {at}; sync"
    ))?;
    println!("deploy: the loader before it is {at}.prev");
    Ok(())
}

/// The modules of the build `kernel` came from: those for `arch`, the tests' aside, that are
/// files next to it.
fn modules_beside(kernel: &Path, arch: Arch) -> Vec<PathBuf> {
    crate::module::for_arch(arch)
        .filter(|m| !m.test)
        .map(|m| kernel.with_file_name(format!("{}.ko", m.name)))
        .filter(|p| p.is_file())
        .collect()
}

/// How to reach the machine: root, by key, never a password prompt.
#[derive(Debug)]
pub(crate) struct Target {
    pub(crate) host: String,
    /// `ssh`'s and `scp`'s `-o` options.
    pub(crate) options: Vec<String>,
}

impl Target {
    fn options(&self, c: &mut Command) {
        for o in &self.options {
            c.args(["-o", o]);
        }
    }

    fn ssh(&self, script: &str) -> Command {
        let mut c = Command::new("ssh");
        self.options(&mut c);
        c.arg(format!("root@{}", self.host)).arg(script);
        c.stdin(Stdio::null());
        c
    }

    pub(crate) fn out(&self, script: &str) -> Result<String> {
        util::output(&mut self.ssh(script))
    }

    fn scp(&self, local: &Path, remote: &str) -> Command {
        let mut c = Command::new("scp");
        self.options(&mut c);
        c.arg("-q")
            .arg(local)
            .arg(format!("root@{}:{remote}", self.host));
        c
    }
}

/// What the checks found.
#[derive(Debug, PartialEq)]
struct Facts {
    disk: String,
    root_part: String,
    esp_part: String,
    /// The loader the boot entry starts, by its path on the machine.
    loader: String,
    /// That loader reads `nextboot.conf`.
    one_shot: bool,
}

fn preflight(t: &Target, m: &Machine<'_>) -> Result<Facts> {
    let version = t.out("sysctl -n kern.version")?;
    if !version.contains("AbyssBSD") {
        return Err(format!(
            "{} is not running AbyssBSD (`{}`): boot it first",
            m.name,
            version.lines().next().unwrap_or("")
        )
        .into());
    }
    let root_dev = t.out("df / | tail -1 | cut -d' ' -f1")?;
    if root_dev.trim() != format!("/dev/{ROOT_LABEL}") {
        return Err(format!(
            "/ is mounted from {}, not /dev/{ROOT_LABEL}",
            root_dev.trim()
        )
        .into());
    }
    let conftxt = t.out("sysctl -n kern.geom.conftxt")?;
    let (disk, root_part) = labelled(&conftxt, ROOT_LABEL)
        .ok_or_else(|| format!("no partition labelled {ROOT_LABEL}"))?;
    let (esp_disk, esp_part) = labelled(&conftxt, ESP_LABEL)
        .ok_or_else(|| format!("no partition labelled {ESP_LABEL}"))?;
    if esp_disk != disk {
        return Err(format!("{ROOT_LABEL} is on {disk} but {ESP_LABEL} on {esp_disk}").into());
    }
    let ident = t.out(&format!("camcontrol identify {disk}"))?;
    let got = serial(&ident).ok_or_else(|| format!("no serial number for {disk}"))?;
    if got != m.serial {
        return Err(format!(
            "{disk} has serial {got}, not {} ({}'s AbyssBSD disk): nothing written",
            m.serial, m.name
        )
        .into());
    }
    let list = t.out(&format!("gpart list {disk}"))?;
    let uuid = rawuuid(&list, &esp_part).ok_or_else(|| format!("no GPT UUID for {esp_part}"))?;
    let entries = t.out("efibootmgr -v")?;
    let entry = boot_entry(&entries, m.boot_entry)
        .ok_or_else(|| format!("no Boot{} entry", m.boot_entry))?;
    if !entry.to_lowercase().contains(&uuid.to_lowercase()) {
        return Err(format!(
            "Boot{} does not point at {esp_part} ({uuid}): `{entry}`",
            m.boot_entry
        )
        .into());
    }
    let loader = format!(
        "{ESP}{}",
        entry_file(&entry)
            .ok_or_else(|| format!("Boot{} names no file: `{entry}`", m.boot_entry))?
    );
    let mounted = t.out(&format!("df {ESP} | tail -1 | cut -d' ' -f1"))?;
    if ![format!("/dev/{ESP_LABEL}"), format!("/dev/{esp_part}")]
        .contains(&mounted.trim().to_owned())
    {
        return Err(format!("{esp_part} is not mounted on {ESP}").into());
    }
    let one_shot = t
        .out(&format!(
            "test -f {loader} && {{ grep -c /boot/nextboot.conf {loader} || :; }}"
        ))
        .map_err(|e| format!("no loader {loader}: {e}"))?;
    Ok(Facts {
        disk,
        root_part,
        esp_part,
        loader,
        one_shot: one_shot.trim() != "0",
    })
}

/// The disk and partition carrying GEOM label `label`, from `kern.geom.conftxt` (a depth-0
/// `DISK`, its depth-1 `PART`s, each with its depth-2 `LABEL`s).
fn labelled(conftxt: &str, label: &str) -> Option<(String, String)> {
    let (mut disk, mut part) = (None, None);
    for line in conftxt.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.as_slice() {
            ["0", "DISK", name, ..] => {
                disk = Some(*name);
                part = None;
            }
            ["1", "PART", name, ..] => part = Some(*name),
            ["2", "LABEL", name, ..] if *name == label => {
                return Some((disk?.to_owned(), part?.to_owned()));
            }
            _ => {}
        }
    }
    None
}

/// The serial number in `camcontrol identify`'s output.
fn serial(ident: &str) -> Option<String> {
    ident.lines().find_map(|l| {
        let l = l.trim();
        let rest = l
            .strip_prefix("Serial Number:")
            .or_else(|| l.strip_prefix("serial number"))?;
        let s = rest.trim();
        (!s.is_empty()).then(|| s.to_owned())
    })
}

/// Partition `part`'s `rawuuid` in `gpart list`'s output.
fn rawuuid(list: &str, part: &str) -> Option<String> {
    let mut current = None;
    for l in list.lines() {
        let l = l.trim();
        if let Some(name) = l.split_once("Name: ").map(|(_, n)| n.trim()) {
            current = Some(name.to_owned());
        } else if let Some(u) = l.strip_prefix("rawuuid: ")
            && current.as_deref() == Some(part)
        {
            return Some(u.trim().to_owned());
        }
    }
    None
}

/// `efibootmgr -v`'s line for entry `num` (`0003`).
fn boot_entry(out: &str, num: &str) -> Option<String> {
    let key = format!("Boot{num}");
    out.lines()
        .map(|l| l.trim_start_matches(['+', ' ']))
        .find(|l| l.starts_with(&key))
        .map(str::to_owned)
}

/// The file a boot entry's line starts (`.../File(\\EFI\\BOOT\\BOOTX64.EFI)`), as a path below the
/// ESP. A name with anything but plain characters is none: it goes into a shell command.
fn entry_file(line: &str) -> Option<String> {
    let (_, rest) = line.split_once("File(")?;
    let (file, _) = rest.split_once(')')?;
    let path = file.replace('\\', "/");
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-');
    (path.starts_with('/') && path.chars().all(plain)).then_some(path)
}

fn sha256_local(p: &Path) -> Result<String> {
    let out = util::output(Command::new("sha256sum").arg(p))?;
    out.split_whitespace()
        .next()
        .map(str::to_owned)
        .ok_or_else(|| format!("no hash for {}", p.display()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modules_beside_a_kernel_are_its_architectures_and_not_the_tests() {
        let dir = util::root().join("target/deploy-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in [
            "amdgpu.ko",
            "linlondp.ko",
            "ktest_edu.ko",
            "amdgpu.ko.debug",
        ] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let names = |a| {
            modules_beside(&dir.join("kernel"), a)
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Arch::X86_64), ["amdgpu.ko"]);
        assert_eq!(names(Arch::Aarch64), ["amdgpu.ko", "linlondp.ko"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // From the Orange Pi 6 Plus under AbyssBSD (2026-11-25), cut down.
    const CONFTXT: &str = "0 DISK nda1 1000204886016 512 hd 0 sc 0
1 PART nda1p2 273804165120 512 i 2 o 537919488 ty freebsd-ufs xs GPT xt 516e7cb6
2 LABEL gptid/07f64321-dd0e-11f1-a3fd-c0742bf94234 273804165120 512 i 0 o 0
2 LABEL gpt/abyssroot 273804165120 512 i 0 o 0
1 PART nda1p1 536870912 512 i 1 o 1048576 ty efi xs GPT xt c12a7328
2 LABEL gpt/abyssefi 536870912 512 i 0 o 0
0 DISK nda0 500107862016 512 hd 0 sc 0
1 PART nda0p3 8589934592 512 i 3 o 0 ty freebsd-swap xs GPT xt 516e7cb5
2 LABEL gpt/swap0 8589934592 512 i 0 o 0
";

    #[test]
    fn labels_find_their_disk_and_partition() {
        assert_eq!(
            labelled(CONFTXT, "gpt/abyssroot"),
            Some(("nda1".into(), "nda1p2".into()))
        );
        assert_eq!(
            labelled(CONFTXT, "gpt/abyssefi"),
            Some(("nda1".into(), "nda1p1".into()))
        );
        assert_eq!(
            labelled(CONFTXT, "gpt/swap0"),
            Some(("nda0".into(), "nda0p3".into()))
        );
        assert_eq!(labelled(CONFTXT, "gpt/nothing"), None);
    }

    #[test]
    fn serial_numbers_are_read() {
        let ident =
            "pass1: <Samsung SSD 990 PRO 1TB> NVMe\nSerial Number:               S7LANU0Y715456L\n";
        assert_eq!(serial(ident).as_deref(), Some("S7LANU0Y715456L"));
        let ata = "protocol              ACS-2\nserial number         BTDA3330088F2403GN\n";
        assert_eq!(serial(ata).as_deref(), Some("BTDA3330088F2403GN"));
        assert_eq!(serial("Serial Number:   \n"), None);
    }

    #[test]
    fn partition_uuids_are_read() {
        let list = "Geom name: nda1
Providers:
1. Name: nda1p1
   rawuuid: 07f3125d-dd0e-11f1-a3fd-c0742bf94234
   label: abyssefi
2. Name: nda1p2
   rawuuid: 07f64321-dd0e-11f1-a3fd-c0742bf94234
";
        assert_eq!(
            rawuuid(list, "nda1p1").as_deref(),
            Some("07f3125d-dd0e-11f1-a3fd-c0742bf94234")
        );
        assert_eq!(
            rawuuid(list, "nda1p2").as_deref(),
            Some("07f64321-dd0e-11f1-a3fd-c0742bf94234")
        );
        assert_eq!(rawuuid(list, "nda1p9"), None);
    }

    #[test]
    fn boot_entries_are_found_with_or_without_the_bootnext_mark() {
        let out = "BootCurrent: 0007
 Boot0005* FreeBSD HD(1,GPT,aaaa,0x800,0x82000)/File(\\EFI\\FREEBSD\\LOADER.EFI)
+Boot0007* AbyssBSD (Samsung) HD(1,GPT,07f3125d-dd0e-11f1-a3fd-c0742bf94234,0x800,0x100000)/File(\\EFI\\BOOT\\BOOTAA64.EFI)
";
        let e = boot_entry(out, "0007").unwrap();
        assert!(e.contains("07f3125d-dd0e-11f1-a3fd-c0742bf94234"));
        assert!(boot_entry(out, "0005").unwrap().starts_with("Boot0005"));
        assert_eq!(boot_entry(out, "0003"), None);
        assert_eq!(entry_file(&e).as_deref(), Some("/EFI/BOOT/BOOTAA64.EFI"));
        assert_eq!(entry_file("Boot0001* x HD(1)/File(\\a b)"), None);
        assert_eq!(entry_file("Boot0001* x HD(1)"), None);
    }

    #[test]
    fn only_the_kernel_tried_is_kept() {
        let (d, other) = ("a".repeat(64), "b".repeat(64));
        let said = |version: &str, file: &str, given: &str, now: &str| {
            tried(&format!("{version}\n{file}\n{given}\n{now}\n"))
        };
        let abyss = "AbyssBSD 0.0.0 (amd64, 15.1-RELEASE ABI)";
        let trial = "/boot/kernel.test/kernel";
        assert_eq!(said(abyss, trial, &d, &d).unwrap(), d);
        // The loader fell back, or the machine was reset again.
        assert!(said(abyss, "/boot/kernel/kernel", "none", &d).is_err());
        assert!(said("FreeBSD 15.2-RELEASE", "/boot/kernel/kernel", "none", "").is_err());
        // Others copied there since, or booted by hand.
        assert!(said(abyss, trial, &d, &other).is_err());
        assert!(said(abyss, trial, "none", &d).is_err());
        assert!(tried("").is_err());
    }
}
