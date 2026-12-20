// SPDX-License-Identifier: BSD-2-Clause
//! The `<arch>-installer` boot case (docs/INSTALLER.md §5.6): the installer's
//! medium boots from USB beside a blank NVMe disk; `abyss-install` refuses
//! what it must, and through its socket (§5.7), for the one user it serves,
//! installs the Otorongo desktop onto the blank disk from
//! the medium alone (its default route deleted first, so a fetch would fail). The disk then
//! boots alone to Otorongo's login screen, and on the console the account
//! it made logs in and becomes root with `doas`.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::arch::Arch;
use crate::expect::Session;
use crate::net::{self, Lab};
use crate::qemu::{Vm, Vmm};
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
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>disk</key><dict><key>device</key><string>{device}</string><key>serial</key><string>{serial}</string><key>bytes</key><integer>{bytes}</integer></dict>
<key>erase</key><array/>
<key>layout</key><string>ufs</string>
<key>swapMiB</key><integer>512</integer>
<key>hostname</key><string>abyss</string>
<key>keymap</key><string>us</string>
<key>timezone</key><string>America/Chicago</string>
<key>account</key><dict><key>login</key><string>{LOGIN}</string><key>fullName</key><string>Kim Doe</string><key>passwordHash</key><string>{HASH}</string></dict>
<key>desktop</key><string>otorongo</string>
</dict></plist>
"#
    )
}

pub(crate) fn boot_case(arch: Arch, release: bool) -> Result<std::result::Result<(), String>> {
    let opts = build::Options {
        release,
        ktest: false,
    };
    let dir = crate::util::root()
        .join("build")
        .join(arch.to_string())
        .join("installer");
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
        mem: "2G".into(),
        usb_boot: true,
        devices: vec![
            "-drive".into(),
            format!("if=none,id=own,format=raw,file={}", disk.display()),
            "-device".into(),
            format!("nvme,serial={SERIAL},drive=own"),
        ],
        ..Vm::new(Vmm::Qemu, arch, medium)
    })?;
    let mut session = Session::start(vm, &dir.join("medium.log"))?;
    let result = wait_for_ssh(&mut session, &lab, &key).and_then(|()| {
        install(&lab, &key)?;
        net::guest_ssh(&lab, &key, "shutdown -p now")?.output()?;
        Ok(())
    });
    let exited = session.finish(Duration::from_secs(300));
    let verdict = match (result, exited) {
        (Err(e), _) | (_, Err(e)) => Err(e.to_string()),
        (Ok(()), Ok(false)) => Err("the medium did not power off".into()),
        (Ok(()), Ok(true)) => boot_installed(arch, &disk, &dir.join("installed.log"))
            .and_then(|()| install::check_disk(&disk).map(|_| ()))
            .map_err(|e| format!("the installed disk: {e}")),
    };
    if verdict.is_err() {
        println!("{arch}-installer: serial logs in {}", dir.display());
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
        let (ok, text) = run(
            lab,
            key,
            &format!("cat > /root/{name} <<'PLAN'\n{plan}PLAN"),
        )?;
        if !ok {
            return Err(format!("writing {name}: {text}").into());
        }
        Ok(())
    };
    let refused = |what: &str, name: &str, why: &str| -> Result<()> {
        let (ok, text) = run(lab, key, &format!("abyss-install /root/{name}"))?;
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
    let (ok, text) = run(lab, key, "abyss-install --dry-run /root/plan.plist")?;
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
    // Through the socket (§5.7), as the live session's user would: another
    // account is turned away, the named one installs.
    let (ok, text) = run(
        lab,
        key,
        "pw useradd live -m && pw useradd other -m && install -m 644 /root/plan.plist /var/tmp/plan.plist && \
         daemon -f -o /var/log/abyss-install.log /usr/local/sbin/abyss-install --serve --user live && \
         for i in $(jot 50); do [ -S /var/run/abyss-install.sock ] && break; sleep 0.2; done; \
         [ -S /var/run/abyss-install.sock ] || { ps -ax | grep abyss; cat /var/log/abyss-install.log; false; }",
    )?;
    if !ok {
        return Err(format!("starting abyss-install --serve: {text}").into());
    }
    let connect = |user: &str| {
        format!("su -m {user} -c '/usr/local/sbin/abyss-install --connect /var/tmp/plan.plist'")
    };
    let (ok, text) = run(lab, key, &connect("other"))?;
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
    let (ok, text) = run(lab, key, &connect("live"))?;
    if !ok || !text.contains("done: nda0 holds the new system") {
        return Err(format!("the install: {text}").into());
    }
    if text.contains(HASH) {
        return Err("the install printed the password hash".into());
    }
    Ok(())
}

/// Boots the installed disk alone; the account logs in on the console and
/// becomes root with `doas`.
fn boot_installed(arch: Arch, disk: &Path, log: &Path) -> Result<()> {
    // A display, as the D3 guests had: virtio-gpu, its keyboard and mouse
    // (`gpu0`: on aarch64 `video0` is the firmware's ramfb).
    let vm = Vm {
        nvme: true,
        no_vga: true,
        smp: 4,
        mem: "4G".into(),
        devices: [
            "-device",
            "virtio-gpu-pci,id=gpu0",
            "-device",
            "virtio-keyboard-pci,id=vkbd,display=gpu0",
            "-device",
            "virtio-mouse-pci,id=vmouse,display=gpu0",
        ]
        .map(String::from)
        .to_vec(),
        ..Vm::new(Vmm::Qemu, arch, disk.to_path_buf())
    };
    let minute = Duration::from_secs(60);
    let mut s = Session::start(vm, log)?;
    s.expect("login: ", 10 * minute)?;
    s.send(&format!("{LOGIN}\n"))?;
    s.expect("Password:", minute)?;
    s.send(&format!("{}\n", install::PASSWORD))?;
    // The prompt first: the account's `.profile` runs `resizewin`, which
    // reads the terminal, and would take a command typed before it.
    s.expect(&format!("{LOGIN}@abyss:~ $ "), minute)?;
    // A command's answer, with its newline before it so the echo of the
    // command (which has `$((6*7))`, not 42) cannot match.
    let checks: &[(&str, &str)] = &[
        ("echo ready-$((6*7))\n", "\nready-42\r\n"),
        ("uname -v | cut -d' ' -f1\n", "\nAbyssBSD\r\n"),
        (
            "id -Gn | tr ' ' '\\n' | grep -c -E '^(wheel|operator|video)$'\n",
            "\n3\r\n",
        ),
        ("hostname\n", "\nabyss\r\n"),
        ("cat /var/db/zoneinfo\n", "\nAmerica/Chicago\r\n"),
        ("swapinfo | grep -c '^/dev/gpt/abyssswap '\n", "\n1\r\n"),
        (
            "mount | grep -q ' on / .*journaled soft-updates' && echo suj-$((6*7))\n",
            "\nsuj-42\r\n",
        ),
        (
            "[ $(df -k / | awk 'NR == 2 { print $2 }') -gt 5000000 ] && echo grown-$((6*7))\n",
            "\ngrown-42\r\n",
        ),
        (
            "pkg info -e doas && pkg info -e pkg && echo packages-$((6*7))\n",
            "\npackages-42\r\n",
        ),
        ("[ -d /home/kim ] && echo home-$((6*7))\n", "\nhome-42\r\n"),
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
    ];
    for (command, answer) in checks {
        s.send(command)?;
        s.expect(answer, 5 * minute)?;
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
