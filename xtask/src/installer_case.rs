// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-installer` boot case (docs/system/installer.md §4.7): the installer's
//! medium boots from USB beside a blank NVMe disk; `abyss-install` refuses
//! what it must, and through its socket (§4.6), for the one user it serves,
//! installs the Otorongo desktop onto the blank disk from
//! the medium alone (its default route deleted first, so a fetch would fail). The disk then
//! boots alone to Otorongo's login screen, and on the console the account
//! it made logs in and becomes root with `doas`.
//!
//! `<arch>-installer-replace` installs in place of an earlier system's two
//! partitions on a disk that keeps two others, as on the X870E's second NVMe.
//!
//! `<arch>-installer-sway` installs the Sway desktop (docs/designs/sway.md §8) and uses it by its keys.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::arch::Arch;
use crate::expect::Session;
use crate::net::{self, Lab};
use crate::qemu::{Vm, Vmm};
use crate::qmp::{Ppm, Qmp};
use crate::util::Result;
use crate::{build, image, install};

/// The machine's own disk, blank: room for the release root's 8 GiB.
const DISK_BYTES: u64 = 16 << 30;
const SERIAL: &str = "abyssown";
/// Room past the image, as on a real stick.
const STICK_SPARE: u64 = 1 << 30;
/// The account the plan makes, and its password's SHA-512 hash
/// (`openssl passwd -6 -salt abyssinstallsalt install-test`).
const LOGIN: &str = "kim";
const HASH: &str = "$6$abyssinstallsalt$rvoMbdixgmHLacETGf6ZEJpgqLNCpqqVBt7elT4xxuXS2Z3ucM0ZOMxTNEciifDvExwNaES3hQK9Kat92hLmj/";

/// A plan, as the window will send it: a property list.
fn plan(device: &str, serial: &str, bytes: u64) -> String {
    plan_in(device, serial, bytes, Layout::Ufs)
}

/// [`plan`] in `layout`.
fn plan_in(device: &str, serial: &str, bytes: u64, layout: Layout) -> String {
    plan_replacing(device, serial, bytes, layout, "<key>erase</key><array/>")
}

/// [`plan_in`] with `erase` (its key and value) as given.
fn plan_replacing(device: &str, serial: &str, bytes: u64, layout: Layout, erase: &str) -> String {
    // The encrypted disk's passphrase is the account's password (docs/system/installer.md §2.4).
    let passphrase = if layout == Layout::EncryptedZfs {
        format!(
            "<key>diskPassphrase</key><string>{}</string>\n",
            install::PASSWORD
        )
    } else {
        String::new()
    };
    let desktop = if layout == Layout::Sway {
        "sway"
    } else {
        "otorongo"
    };
    let layout = layout.name();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>disk</key><dict><key>device</key><string>{device}</string><key>serial</key><string>{serial}</string><key>bytes</key><integer>{bytes}</integer></dict>
{erase}
<key>layout</key><string>{layout}</string>
<key>swapMiB</key><integer>512</integer>
<key>hostname</key><string>abyss</string>
<key>keymap</key><string>us</string>
<key>timezone</key><string>America/Chicago</string>
<key>account</key><dict><key>login</key><string>{LOGIN}</string><key>fullName</key><string>Kim Doe</string><key>passwordHash</key><string>{HASH}</string></dict>
<key>desktop</key><string>{desktop}</string>
{passphrase}</dict></plist>
"#
    )
}

/// The system's file system the case installs (docs/system/installer.md §4.4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// Through the live session's window, after the refusals and a dry run.
    Ufs,
    /// From the live medium's command line as root (I.4e3).
    Zfs,
    /// As `Zfs`, on GELI: the passphrase typed at the loader (I.4e4).
    EncryptedZfs,
    /// UFS from the command line, in place of an earlier system's partitions only.
    Replace,
    /// UFS from the command line, with the Sway desktop.
    Sway,
}

impl Layout {
    fn name(self) -> &'static str {
        match self {
            Layout::Ufs | Layout::Replace | Layout::Sway => "ufs",
            Layout::Zfs => "zfs",
            Layout::EncryptedZfs => "encrypted-zfs",
        }
    }
}

/// `<arch>-installer`: the UFS layout through the window.
pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run_case(arch, release, Layout::Ufs)
}

/// `<arch>-installer-zfs`: the ZFS layout; the disk boots its pool's `ROOT/default`.
pub(crate) fn zfs_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run_case(arch, release, Layout::Zfs)
}

/// `<arch>-installer-replace`: partitions only; the others and the ESP's GUID are kept.
pub(crate) fn replace_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run_case(arch, release, Layout::Replace)
}

/// `<arch>-installer-encrypted`: the encrypted ZFS layout; the loader asks for the passphrase once.
pub(crate) fn encrypted_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run_case(arch, release, Layout::EncryptedZfs)
}

/// `<arch>-installer-sway`: the Sway desktop, used by its keys.
pub(crate) fn sway_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    run_case(arch, release, Layout::Sway)
}

fn run_case(arch: Arch, release: bool, layout: Layout) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join(match layout {
            Layout::Ufs => "installer",
            Layout::Zfs => "installer-zfs",
            Layout::EncryptedZfs => "installer-encrypted",
            Layout::Replace => "installer-replace",
            Layout::Sway => "installer-sway",
        });
    fs::create_dir_all(&dir)?;
    let (key, public) = net::new_key(&dir)?;
    let cmdline = "boot_multicons=YES boot_serial=YES";
    let medium = dir.join("medium.img");
    {
        let _lock = image::lock()?;
        fs::copy(
            image::build_medium_root(arch, opts, cmdline, &public)?,
            &medium,
        )?;
    }
    let file = fs::OpenOptions::new().write(true).open(&medium)?;
    file.set_len(file.metadata()?.len() + STICK_SPARE)?;
    let disk = dir.join("disk.img");
    let _ = fs::remove_file(&disk);
    fs::File::create(&disk)?.set_len(DISK_BYTES)?;

    let (vm, lab) = net::networked(Vm {
        smp: 4,
        // The live session (Otorongo, the Installer) and the memory file systems.
        mem: "4G".into(),
        usb_boot: true,
        no_vga: true,
        devices: vec![
            "-drive".into(),
            format!("if=none,id=own,format=raw,file={}", disk.display()),
            "-device".into(),
            format!("nvme,serial={SERIAL},drive=own"),
            // The live session's display, as the installed disk's (`gpu0`).
            "-device".into(),
            "virtio-gpu-pci,id=gpu0".into(),
            "-device".into(),
            "virtio-keyboard-pci,id=vkbd,display=gpu0".into(),
            "-device".into(),
            "virtio-mouse-pci,id=vmouse,display=gpu0".into(),
        ],
        ..Vm::new(Vmm::Qemu, arch, medium)
    })?;
    let mut session = Session::start(vm, &dir.join("medium.log"))?;
    let result = wait_for_ssh(&mut session, &lab, &key).and_then(|()| {
        match layout {
            Layout::Ufs => install(&lab, &key)?,
            Layout::Zfs | Layout::EncryptedZfs | Layout::Sway => {
                install_from_command(&lab, &key, layout)?
            }
            Layout::Replace => install_replacing(&lab, &key)?,
        }
        net::guest_ssh(&lab, &key, "shutdown -p now")?.output()?;
        Ok(())
    });
    let exited = session.finish(Duration::from_secs(300));
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the medium did not power off".into()),
        (Ok(()), Ok(true)) => boot_installed(arch, &disk, &dir.join("installed.log"), layout)
            .and_then(|()| match layout {
                Layout::Ufs | Layout::Sway => install::check_disk(&disk).map(|_| ()),
                // Checked in the guests: the root is not p3.
                Layout::Zfs | Layout::EncryptedZfs | Layout::Replace => Ok(()),
            })
            .map_err(|e| format!("the installed disk: {e}")),
    };
    if verdict.is_err() {
        println!("serial logs in {}", dir.display());
    }
    Ok(verdict)
}

fn wait_for_ssh(session: &mut Session, lab: &Lab, key: &Path) -> Result<()> {
    let patterns = ["login: ", "panic:", "mountroot>", "(no init)"];
    let hit = session.expect_any(&patterns, Duration::from_secs(900))?;
    if hit > 0 {
        return Err(format!("{:?} before a login prompt", patterns[hit]).into());
    }
    let until = Instant::now() + Duration::from_secs(120);
    while !net::guest_ssh(lab, key, "true")?.output()?.status.success() {
        if Instant::now() > until {
            return Err("no ssh login within two minutes of the login prompt".into());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}

/// Runs `command` on the medium; its status and what it printed (both
/// streams).
fn run(lab: &Lab, key: &Path, command: &str) -> Result<(bool, String)> {
    use std::io::Read;
    // Every command has a limit: one that never returns (a daemon holding the
    // session's pipes open, a hung install) fails the case instead of waiting
    // for ever. The install under emulation is the longest, well inside it.
    let limit = Duration::from_secs(45 * 60);
    let mut child = net::guest_ssh(lab, key, command)?
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{command:?} did not return in {} minutes",
                limit.as_secs() / 60
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.join().unwrap_or_default()),
        String::from_utf8_lossy(&err.join().unwrap_or_default())
    );
    Ok((status.success(), text))
}

/// The refusals that must leave every disk alone, a dry run, then the
/// install.
fn install(lab: &Lab, key: &Path) -> Result<()> {
    let write = |name: &str, plan: &str| -> Result<()> {
        let (ok, text) = run(lab, key, &format!("cat > /tmp/{name} <<'PLAN'\n{plan}PLAN"))?;
        if !ok {
            return Err(format!("writing {name}: {text}").into());
        }
        Ok(())
    };
    let refused = |what: &str, name: &str, why: &str| -> Result<()> {
        let (ok, text) = run(lab, key, &format!("abyss-install /tmp/{name}"))?;
        if ok || !text.contains(why) {
            return Err(format!("{what}: not refused with {why:?}: {text}").into());
        }
        Ok(())
    };
    // The medium itself, named as it is.
    let (_, size) = run(lab, key, "diskinfo da0 | cut -f3")?;
    let (_, serial) = run(lab, key, "diskinfo -s da0")?;
    write(
        "medium.plist",
        &plan("da0", serial.trim(), size.trim().parse().unwrap_or(0)),
    )?;
    refused(
        "the medium",
        "medium.plist",
        "holds the system that is running this installer",
    )?;
    write("other.plist", &plan("nda0", "other", DISK_BYTES))?;
    refused(
        "another serial number",
        "other.plist",
        "is not the disk that was chosen",
    )?;
    write("plan.plist", &plan("nda0", SERIAL, DISK_BYTES))?;
    let (ok, text) = run(lab, key, "abyss-install --dry-run /tmp/plan.plist")?;
    if !ok || !text.contains("gpart create -s gpt nda0") || text.contains(HASH) {
        return Err(format!("the dry run: {text}").into());
    }
    let (_, table) = run(lab, key, "gpart show nda0 2>&1 || true")?;
    if !table.contains("No such geom") {
        return Err(format!("a refusal or the dry run wrote to the disk: {table}").into());
    }
    // Offline: nothing beyond the host's forward to ssh (backlog I8).
    let (ok, text) = run(
        lab,
        key,
        "route -n delete default && ! fetch -T 5 -o /dev/null http://pkg.FreeBSD.org/ 2>/dev/null",
    )?;
    if !ok {
        return Err(format!("taking the medium off the network: {text}").into());
    }
    // The live session (§3): `rc` started the socket's service for `live`,
    // and Otorongo logged `live` in with the Installer open.
    let (ok, text) = run(
        lab,
        key,
        "for i in $(jot 600); do [ -S /var/run/abyss-install.sock ] && pgrep -U live -f Installer.app >/dev/null && break; \
         sleep 1; done; [ -S /var/run/abyss-install.sock ] && pgrep -U live -f Installer.app",
    )?;
    if !ok {
        let (_, why) = run(
            lab,
            key,
            "mount; ps -ax -o user,pid,command | grep -v '\\[' | tail -40; \
             tail -20 /var/log/abyss-install.log /var/log/otorongo_session.log",
        )?;
        return Err(format!("no live session with the Installer open: {text}\n{why}").into());
    }
    let window = text.trim().lines().next().unwrap_or_default().to_owned();
    // Through the socket (§4.6): another account is turned away.
    let (ok, text) = run(
        lab,
        key,
        "pw useradd other && install -m 644 /tmp/plan.plist /var/tmp/plan.plist",
    )?;
    if !ok {
        return Err(format!("adding another account: {text}").into());
    }
    let connect = "su -m other -c '/usr/local/sbin/abyss-install --connect /var/tmp/plan.plist'";
    let (ok, text) = run(lab, key, connect)?;
    if ok || !text.contains("this account may not install") {
        // What the client's system calls answered, for the report.
        let (_, calls) = run(
            lab,
            key,
            "su -m other -c 'truss -f -o /var/tmp/connect.truss /usr/local/sbin/abyss-install --connect /var/tmp/plan.plist'; \
             grep -v -E 'mmap|munmap|mprotect|sigprocmask|issetugid|elf_aux|__sysctl' /var/tmp/connect.truss | tail -40",
        )?;
        return Err(format!("another user was not turned away: {text}\n{calls}").into());
    }
    // The window, driven as a person would click it (`InstallerDriver`): the
    // session's copy gives way to one started in the same session with a script.
    write(
        "drive.plist",
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
             <key>disk</key><string>nda0</string><key>fullName</key><string>Kim Doe</string>\
             <key>shortName</key><string>{LOGIN}</string><key>password</key><string>{}</string>\
             <key>timezone</key><string>America/Chicago</string><key>swapMiB</key><integer>512</integer></dict></plist>\n",
            crate::install::PASSWORD
        ),
    )?;
    let (ok, text) = run(
        lab,
        key,
        &format!(
            "chmod 644 /tmp/drive.plist && \
             vars=$(procstat -e {window} | tail -1 | tr ' ' '\\n' | \
                    grep -E '^(HOME|USER|LOGNAME|PATH|XDG_[A-Z_]*|WAYLAND_DISPLAY|DISPLAY|LIBSEAT_BACKEND|OTO_[A-Z_]*)=') && \
             kill {window} && \
             su -m live -c \"daemon -f -o /tmp/installer-drive.log env -i $(echo $vars) \
                 ABYSS_INSTALLER_DRIVE=/tmp/drive.plist /{app}/Contents/FreeBSD/Installer\" && \
             for i in $(jot 1500); do grep -q -E '^Installer: (done|stopped):' /tmp/installer-drive.log && break; \
             sleep 1; done; cat /tmp/installer-drive.log",
            app = crate::image::INSTALLER_APP,
        ),
    )?;
    if !ok || !text.contains("Installer: done: nda0") {
        let (_, log) = run(lab, key, "tail -30 /var/log/abyss-install.log")?;
        return Err(format!("the window's install: {text}\n{log}").into());
    }
    if text.contains(HASH) {
        return Err("the window's install printed the password hash".into());
    }
    Ok(())
}

/// An install from the live medium's command line, as root, offline.
fn install_from_command(lab: &Lab, key: &Path, layout: Layout) -> Result<()> {
    let (ok, text) = run(
        lab,
        key,
        &format!(
            "umask 077 && cat > /tmp/plan.plist <<'PLAN'\n{}PLAN\n\
             route -n delete default && abyss-install /tmp/plan.plist; s=$?; rm -f /tmp/plan.plist; exit $s",
            plan_in("nda0", SERIAL, DISK_BYTES, layout)
        ),
    )?;
    if !ok || !text.contains("done: nda0 holds the new system") {
        return Err(format!("the {} install: {text}", layout.name()).into());
    }
    if text.contains(HASH) {
        return Err("the install printed the password hash".into());
    }
    if text.contains(install::PASSWORD) {
        return Err("the install printed the password".into());
    }
    Ok(())
}

/// The disk as the X870E's second NVMe has it: an earlier system (`abyssefi`,
/// `abyssroot`), then partitions to keep. The install replaces the first two,
/// from the command line as root, offline; the kept ones keep their GUIDs and
/// data, and the ESP its GUID (the firmware's boot entry names it). The kept
/// UFS partition comes before the new root and has a `/boot/kernel/kernel`, as
/// the X870E's stock FreeBSD does: the loader must boot the root its command
/// line names, not the first with a kernel (I.4e5's first hardware boot).
fn install_replacing(lab: &Lab, key: &Path) -> Result<()> {
    let must = |what: &str, command: &str| -> Result<String> {
        let (ok, text) = run(lab, key, command)?;
        if !ok {
            return Err(format!("{what}: {text}").into());
        }
        Ok(text)
    };
    must(
        "laying out the earlier system",
        "gpart create -s gpt nda0 && \
         gpart add -a 1m -t efi -s 512m -l abyssefi nda0 && \
         gpart add -a 1m -t freebsd-ufs -s 13g -l abyssroot nda0 && \
         gpart add -a 1m -t freebsd-ufs -s 1g -l keepdata nda0 && \
         gpart add -a 1m -t freebsd-swap -s 256m -l keepswap nda0 && \
         newfs_msdos /dev/nda0p1 >/dev/null && newfs -U /dev/nda0p3 >/dev/null && \
         mount /dev/nda0p3 /mnt && echo kept-42 > /mnt/marker && \
         mkdir -p /mnt/boot/kernel && echo not-a-kernel > /mnt/boot/kernel/kernel && umount /mnt",
    )?;
    let uuids = "gpart list nda0 | awk '$2 == \"Name:\" { n = $3 } $1 == \"rawuuid:\" { print n, $2 }' | \
                 grep -E '^nda0p(1|3|4) ' | sort";
    let before = must("reading the partitions' GUIDs", uuids)?;
    let erase = "<key>partitionsOnly</key><true/>\n<key>erase</key><array>\
        <dict><key>index</key><integer>1</integer><key>type</key><string>efi</string><key>label</key><string>abyssefi</string></dict>\
        <dict><key>index</key><integer>2</integer><key>type</key><string>freebsd-ufs</string><key>label</key><string>abyssroot</string></dict>\
        </array>";
    let text = must(
        "the install",
        &format!(
            "umask 077 && cat > /tmp/replace.plist <<'PLAN'\n{}PLAN\n\
             route -n delete default && abyss-install --dry-run /tmp/replace.plist && \
             abyss-install /tmp/replace.plist; s=$?; rm -f /tmp/replace.plist; exit $s",
            plan_replacing("nda0", SERIAL, DISK_BYTES, Layout::Replace, erase)
        ),
    )?;
    if !text.contains("done: nda0 holds the new system") || text.contains("gpart destroy") {
        return Err(format!("the install: {text}").into());
    }
    if text.contains(HASH) {
        return Err("the install printed the password hash".into());
    }
    let after = must("reading the partitions' GUIDs again", uuids)?;
    if before.lines().count() != 3 || before != after {
        return Err(format!(
            "the kept partitions or the ESP changed: before\n{before}after\n{after}"
        )
        .into());
    }
    let table = must(
        "reading the table",
        "gpart show -l -p nda0 | awk 'NF >= 4 && $3 ~ /^nda0p/ { print $3, $4 }'",
    )?;
    // In the disk's order: the new swap and root in the replaced space, before the kept ones.
    let expected =
        "nda0p1 abyssefi\nnda0p2 abyssswap\nnda0p5 abyssroot\nnda0p3 keepdata\nnda0p4 keepswap\n";
    if table.lines().map(str::trim).ne(expected.lines()) {
        return Err(format!("the table after the install: {table:?}").into());
    }
    must(
        "the kept data",
        "mount -r /dev/gpt/keepdata /mnt && grep -qx kept-42 /mnt/marker; s=$?; umount /mnt; exit $s",
    )?;
    Ok(())
}

/// Boots the installed disk alone; the account logs in on the console and
/// becomes root with `doas`.
fn boot_installed(arch: Arch, disk: &Path, log: &Path, layout: Layout) -> Result<()> {
    // A display, as the D3 guests had: virtio-gpu, its keyboard and mouse
    // (`gpu0`: on aarch64 `video0` is the firmware's ramfb).
    // Sway's case types: a keyboard bound to no display gets what QEMU is sent.
    let qmp = (layout == Layout::Sway)
        .then(|| std::env::temp_dir().join(format!("abyss-{}-sway.qmp", std::process::id())));
    let keyboard = match layout {
        Layout::Sway => "virtio-keyboard-pci,id=vkbd",
        _ => "virtio-keyboard-pci,id=vkbd,display=gpu0",
    };
    let vm = Vm {
        qmp: qmp.clone(),
        nvme: true,
        no_vga: true,
        smp: 4,
        mem: "4G".into(),
        devices: [
            "-device",
            "virtio-gpu-pci,id=gpu0",
            "-device",
            keyboard,
            "-device",
            "virtio-mouse-pci,id=vmouse,display=gpu0",
        ]
        .map(String::from)
        .to_vec(),
        ..Vm::new(Vmm::Qemu, arch, disk.to_path_buf())
    };
    let minute = Duration::from_secs(60);
    let mut s = Session::start(vm, log)?;
    if layout == Layout::EncryptedZfs {
        // One prompt, the loader's; the kernel attaches with the keys it hands over (§2.4).
        // `diskNpM`: the firmware's numbering of the disk, which differs between machines.
        s.expect("GELI Passphrase for disk", 10 * minute)?;
        s.expect("p3 ", minute)?;
        s.send(&format!("{}\r", install::PASSWORD))?;
    }
    s.expect("login: ", 10 * minute)?;
    s.send(&format!("{LOGIN}\n"))?;
    s.expect("Password:", minute)?;
    s.send(&format!("{}\n", install::PASSWORD))?;
    // The prompt first: the account's `.profile` runs `resizewin`, which
    // reads the terminal, and would take a command typed before it.
    s.expect(&format!("{LOGIN}@abyss:~ $ "), minute)?;
    // A command's answer, with its newline before it so the echo of the
    // command (which has `$((6*7))`, not 42) cannot match.
    let mut checks: Vec<(&str, &str)> = vec![
        ("echo ready-$((6*7))\n", "\nready-42\r\n"),
        ("uname -v | cut -d' ' -f1\n", "\nAbyssBSD\r\n"),
        (
            "id -Gn | tr ' ' '\\n' | grep -c -E '^(wheel|operator|video)$'\n",
            "\n3\r\n",
        ),
        ("hostname\n", "\nabyss\r\n"),
        ("cat /var/db/zoneinfo\n", "\nAmerica/Chicago\r\n"),
        if layout == Layout::EncryptedZfs {
            // Swap on GELI with a one-time key, which swapon(8) attached.
            ("swapinfo | grep -c '^/dev/gpt/abyssswap.eli '\n", "\n1\r\n")
        } else {
            ("swapinfo | grep -c '^/dev/gpt/abyssswap '\n", "\n1\r\n")
        },
        (
            "pkg info -e doas && pkg info -e pkg && echo packages-$((6*7))\n",
            "\npackages-42\r\n",
        ),
        // The system is packages too, with FreeBSD's kernel not among them, and `pkg` can update it.
        (
            "pkg info -e FreeBSD-set-base AbyssBSD-kernel AbyssBSD-loader && ! pkg info -g 'FreeBSD-kernel-generic*' >/dev/null 2>&1 && \
             [ -z \"$(pkg check -dna 2>&1 | grep -i missing)\" ] && \
             pkg -vv | grep -A5 'FreeBSD-base: {' | grep -q 'enabled.*yes' && echo base-$((6*7))\n",
            "\nbase-42\r\n",
        ),
        // Directories that are datasets on a pool have the modes their package gives them. The answer is
        // one write: the kernel's messages share the console, and one can come between two writes.
        (
            "m=$(stat -f %Mp%Lp /tmp /var/tmp /var/audit /var/crash /var/mail | tr '\\n' ' '); echo \"$m\"; \
             [ \"$m\" = '1777 1777 0750 0750 0775 ' ] && echo modes-$((6*7))\n",
            "\nmodes-42\r\n",
        ),
        ("[ -d /home/kim ] && echo home-$((6*7))\n", "\nhome-42\r\n"),
        // The packages' triggers ran: without these no GTK program starts.
        (
            "cd /usr/local && [ -s share/mime/mime.cache ] && [ -s share/glib-2.0/schemas/gschemas.compiled ] && \
             [ -s share/icons/hicolor/icon-theme.cache ] && grep -q png lib/gdk-pixbuf-2.0/2.10.0/loaders.cache && \
             [ -z \"$(ls /var/db/pkg/triggers)\" ] && echo triggers-$((6*7)); cd\n",
            "\ntriggers-42\r\n",
        ),
    ];
    if layout == Layout::Sway {
        checks.push((
            "pkg info -e AbyssBSD-sway sway firefox && ! pkg info -e otorongo && echo desktop-$((6*7))\n",
            "\ndesktop-42\r\n",
        ));
    } else {
        checks.extend_from_slice(&[
            (
                "pkg info -e otorongo && echo desktop-$((6*7))\n",
                "\ndesktop-42\r\n",
            ),
            // The login screen: the session's login window, the WindowServer on
            // the card, and the greeter, within four minutes of the console's
            // (aarch64 is emulated on the build server).
            (
                "for i in $(jot 120); do pgrep -qx oto-greeter && grep -q 'on Virtual-1 (drm)' \
             /var/log/otorongo_session.log && break; sleep 2; done; pgrep -qx loginwindow && \
             pgrep -qx WindowServer && pgrep -qx oto-greeter && echo screen-$((6*7)) || \
             { ps -ax -o comm; tail -20 /var/log/otorongo_session.log; }\n",
                "\nscreen-42\r\n",
            ),
        ]);
    }
    if layout == Layout::Replace {
        // The kept partitions are still there, beside the new system's.
        checks.push((
            "gpart show -l nda0 | grep -c -E ' (keepdata|keepswap|abyssefi|abyssswap|abyssroot) '\n",
            "\n5\r\n",
        ));
    }
    checks.extend_from_slice(match layout {
        Layout::Ufs | Layout::Replace | Layout::Sway => &[
            (
                "mount | grep -q ' on / .*journaled soft-updates' && echo suj-$((6*7))\n",
                "\nsuj-42\r\n",
            ),
            (
                "[ $(df -k / | awk 'NR == 2 { print $2 }') -gt 5000000 ] && echo grown-$((6*7))\n",
                "\ngrown-42\r\n",
            ),
        ],
        // The root is the pool's boot environment, and bsdinstall's datasets are mounted.
        Layout::Zfs | Layout::EncryptedZfs => &[
            (
                "mount -p | awk '$2 == \"/\" { print $1 \"-\" $3 }'\n",
                "\nzroot/ROOT/default-zfs\r\n",
            ),
            (
                "mount -p | grep -c -E '^zroot/(home|tmp|usr/ports|usr/src|var/audit|var/crash|var/log|var/mail|var/tmp)[[:space:]]'\n",
                "\n9\r\n",
            ),
            (
                "[ $(zfs list -H -p -o avail zroot) -gt 5000000000 ] && echo roomy-$((6*7))\n",
                "\nroomy-42\r\n",
            ),
            // A mode set on an open file (install(1)'s fchmod) holds on a dataset.
            (
                "install -m 644 /etc/hosts /tmp/fchmod && stat -f %Lp /tmp/fchmod\n",
                "\n644\r\n",
            ),
        ],
    });
    if layout == Layout::EncryptedZfs {
        checks.extend_from_slice(&[
            // The pool is on the provider the kernel attached at boot, asking nothing.
            (
                "[ -c /dev/nda0p3.eli ] && zpool status zroot | grep -q -E 'ONLINE' && echo eli-$((6*7))\n",
                "\neli-42\r\n",
            ),
            (
                "dmesg | grep -c -E '^(GELI Passphrase|Enter passphrase)'\n",
                "\n0\r\n",
            ),
            // geli(8) sees both: the root's, and swap's one-time provider (the names right-aligned).
            (
                "geli status | grep -c -E '^ *(nda0p3|gpt/abyssswap)\\.eli +ACTIVE '\n",
                "\n2\r\n",
            ),
        ]);
    }
    for (command, answer) in checks {
        s.send(command)?;
        s.expect(answer, 5 * minute)?;
    }
    if let Some(sock) = &qmp {
        let used = use_sway(&mut s, sock, &log.with_extension("ppm"));
        let _ = fs::remove_file(sock);
        used?;
    }
    // Root: locked, and reached with doas and the account's own password.
    s.send("doas id -u\n")?;
    s.expect("Password:", minute)?;
    s.send(&format!("{}\n", install::PASSWORD))?;
    s.expect("\n0\r\n", minute)?;
    s.send("doas grep -c '^root:\\*:' /etc/master.passwd\n")?;
    s.expect("Password:", minute)?;
    s.send(&format!("{}\n", install::PASSWORD))?;
    s.expect("\n1\r\n", minute)?;
    s.send("doas shutdown -p now\n")?;
    s.expect("Password:", minute)?;
    s.send(&format!("{}\n", install::PASSWORD))?;
    if !s.finish(5 * minute)? {
        return Err("the installed system did not power off".into());
    }
    Ok(())
}

/// Logs in on the first console by its keyboard, which starts Sway, and uses the session by its
/// keys; what they did is asked on the serial console, `s`. `shot` is where a picture of the screen goes.
fn use_sway(s: &mut Session, sock: &Path, shot: &Path) -> Result<()> {
    let minute = Duration::from_secs(60);
    let mut q = Qmp::connect(sock)?;
    // Waits for `condition`, a shell's, four minutes at most (aarch64 is emulated).
    let mut until = |what: &str, condition: &str| -> Result<()> {
        s.send(&format!(
            "for i in $(jot 120); do {condition} && break; sleep 2; done; {condition} && echo yes-$((6*7)) || \
             {{ tail -20 ~/.local/state/abyss-sway.log; ps -ax -o tty,comm; echo no-$((6*7)); }}\n"
        ))?;
        match s.expect_any(&["\nyes-42\r\n", "\nno-42\r\n"], 6 * minute)? {
            0 => Ok(()),
            _ => Err(format!("Sway: {what}").into()),
        }
    };
    let settle = || std::thread::sleep(Duration::from_secs(5));
    q.type_text(&format!("{LOGIN}\n"), None)?;
    until("no login on the console", "pgrep -q -t ttyv0 -x login")?;
    settle();
    q.type_text(&format!("{}\n", install::PASSWORD), None)?;
    until(
        "the session did not start",
        "pgrep -qx sway && pgrep -qx waybar && pgrep -qx mako && pgrep -qx pulseaudio",
    )?;
    settle();
    q.send_keys("meta_l-ret")?;
    until("no terminal opened by its key", "pgrep -qx foot")?;
    settle();
    q.type_text("touch typed\n", None)?;
    until("the terminal takes no keys", "[ -e ~/typed ]")?;
    // The bar, the terminal and its text: more than one colour.
    q.screendump_of("gpu0", shot)?;
    let screen = Ppm::parse(&fs::read(shot)?)?;
    let colours: std::collections::HashSet<_> = screen.rgb.as_chunks::<3>().0.iter().collect();
    if colours.len() < 8 {
        return Err(format!("Sway: the screen has {} colours", colours.len()).into());
    }
    q.send_keys("print")?;
    until(
        "no screenshot by its key",
        "[ -s \"$(ls ~/Pictures/Screenshot-*.png 2>/dev/null)\" ]",
    )?;
    // As when idle and back. wlroots before 0.20.3 failed the first commit after it.
    until(
        "the screen does not come on again",
        "{ export SWAYSOCK=$(ls /var/run/xdg/$USER/sway-ipc.*); swaymsg -q 'output * power off'; sleep 2; \
         swaymsg -q 'output * power on'; sleep 1; swaymsg -t get_outputs | grep -q '\"power\": true'; }",
    )?;
    q.send_keys("meta_l-shift-esc")?;
    until("the screen is not locked by its key", "pgrep -qx swaylock")?;
    settle();
    q.type_text("not-this-one\n", None)?;
    settle();
    until("a wrong password opened the lock", "pgrep -qx swaylock")?;
    q.type_text(&format!("{}\n", install::PASSWORD), None)?;
    until("the right password did not", "! pgrep -qx swaylock")?;
    // Its end gives the console back and leaves nothing running.
    until(
        "the session's end",
        "{ pkill -x sway; sleep 2; pgrep -q -f 'getty.*ttyv0'; } && ! pgrep -q -x 'sway|waybar|mako|pulseaudio|swayidle'",
    )
}
