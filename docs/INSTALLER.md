# Live media, graphical boot loader (`loader-efi`), and installer

> **Superseded in part, 2026-12-18.** [ADR-0041](adr/0041-otorongo-is-the-desktop.md) makes **Otorongo**
> the desktop, deprecates ADE and defers Scoria; the installer is built **in this repository**, with
> Otorongo's AppKit as its interface, on amd64 and aarch64. Everything below that names `scoria-install`,
> `scoria-greetd`, `scoria-greet`, `scoriad`, `desk/`, ADE or the monorepo's installer is history until the
> installer's design restarts from this document (backlog I1, I2). **Still current:** the loader,
> boot environments, the live medium's boot path, the handover (§3.5, with the greeter being Otorongo's),
> what the installer writes (§5), and the layouts. The login design (§6, §7) is replaced by
> Otorongo's `loginwindow` and greeter ([RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) D7).

- Status: **Draft**. A forward design for installing and booting AbyssBSD: the graphical UEFI boot
  loader (`boot/loader-efi`), boot environments, the live medium, the installer, and the login
  path from the loader's splash to a Scoria session
- Date: 2026-10-28; revised 2026-10-29 for ADR-0018; revised 2026-11-23 for
  [ADR-0026](adr/0026-desktop-scoria.md): the monorepo desktop's installer, login window, and
  medium recipe are replaced by `scoria-install`, `scoria-greetd`, and `cargo xtask live-image`,
  all in this workspace
- Revised 2026-12-14 for [ADR-0039](adr/0039-installer-from-the-monorepo.md): the installer and
  the medium are the monorepo's, and the desktop choice is ADE or tiling (Sway, then Scoria)
- Inputs: [ADR-0006](adr/0006-uefi-acpi-only-own-loader-and-acpi.md),
  [ADR-0007](adr/0007-license-and-clean-implementation.md),
  [ADR-0026](adr/0026-desktop-scoria.md), [DESKTOP.md](DESKTOP.md) (§2.4, §4, §7, §8.2, M-D.5),
  [GRAPHICS.md](GRAPHICS.md) (§7.5, §7.6), [BOOTSPLASH.md](BOOTSPLASH.md), FreeBSD's
  `bsdinstall` (its ZFS and encrypted layouts) and `bectl(8)` as the behavioral reference, and the
  monorepo desktop's installer (`de/install`, `de/installrun`, `abyss/mk/live-image.sh` in
  `https://github.com/JamesKane/AbyssBSD`) for the lessons it learned

The short version: **boot silently from the power button to a login screen with one mode set,
show a boot-environment and crash-log menu only when asked, and install from a live session with a
graphical installer whose privileged half trusts nothing the interface sends it.**
FreeBSD's Forth/Lua `loader.efi` is not used (ADR-0006). `boot/loader-efi` grows a splash screen,
a boot menu, boot environments read from ZFS, and FreeBSD's `loader.conf`. The installer and the
medium are the monorepo's (ADR-0039). Scoria, when installed, logs in through `scoria-greetd`
(root) and `scoria-greet` (unprivileged), components in `desk/`. What the installer writes is
FreeBSD's own layout and configuration, so an installed system is one FreeBSD tools understand.

---

## 1. Goals and non-goals

### 1.1 Patterns adopted

| Peer system | Pattern | Verdict | Why |
|---|---|---|---|
| **macOS / Fedora: BGRT, early kernel mode setting, compositor handover** | Firmware sets the panel's native mode; the loader keeps it; the kernel's display driver inherits the running scanout (`FirmwareState::LeftRunning`) | **Adopt**, without Plymouth or an initramfs | No resolution jumps or black frames between firmware and the greeter |
| **`systemd-boot` / Limine** | Silent boot by default; a held key shows the menu | **Adopt** | The menu appears when asked, when `BootNext` says so, or after an unclean reset |
| **FreeBSD `bsdinstall` (auto ZFS), `bectl(8)`** | `zroot/ROOT/<be>` with `bootfs`, separate `/home` and `/var/*`; GELI with `-b -g` for encryption | **Adopt** | FreeBSD's tools then manage what the installer made, unchanged |
| **FreeBSD's `loader.conf`** | `key="value"` tunables into the kernel environment; `autoboot_delay`, `boot_single`, `boot_verbose` | **Adopt** | FreeBSD is the reference for its names and meaning |
| **greetd** | A small privileged daemon that runs PAM and starts sessions, and an unprivileged greeter that only collects input | **Adopt** | The greeter, a Wayland client with fonts and images, never runs as root; no setuid helper is needed to log in |
| **Anaconda, the monorepo installer** | An unprivileged interface builds a plan; a root service validates and carries it out | **Adopt** | The interface is the large, untrusted part; the part that writes disks is small and checks everything again |

### 1.2 Principles

| # | Principle | Consequence |
|---|---|---|
| B1 | **One mode set, no flicker** | `loader-efi` keeps the firmware's native mode and hands it to the kernel and the compositor without a text-mode reset (§3.5) |
| B2 | **Silent unless asked** | No countdown. The menu appears on a held key, after a crash, or when `autoboot_delay` says so (§3.3) |
| B3 | **FreeBSD's configuration, read as FreeBSD reads it** | `/boot/loader.conf`, `loader.conf.local`, and `loader.conf.d/*.conf` give tunables and loader variables with FreeBSD's names. `*_load` lines for modules built into the kernel are accepted (ADR-0005) |
| B4 | **Crash evidence on screen** | On machines with no serial port, the saved `LogRing` is readable from the menu (§3.3) |
| B5 | **Plan, then act** | The installer changes nothing until the plan is complete and confirmed; `abyss-install` validates the plan itself, and can print the commands it would run instead of running them (§5.1) |
| B6 | **No surprise erasure** | Data on a disk is named before it is erased, and erasing needs a confirmation that names what would be lost (§5.3) |

### 1.3 Non-goals

- Legacy BIOS, CSM, or MBR boot (ADR-0006).
- Forth or Lua menus, `loader.rc`, or loading kernel modules (the kernel is static).
- Resizing another system's partitions. The installer takes a whole disk, or (`partitionsOnly`,
  §5.2) partitions side by side that it replaces, keeping the disk's others as they are.
- Network installs. Sets and packages come from the medium.
- An update tool. Updating into a new boot environment is §10 question 1.

---

## 2. Who builds what

Everything is in this workspace except the installer and the live medium (ADR-0039).

| Piece | Where | Kind | Purpose |
|---|---|---|---|
| `boot/bootproto` | `boot/` | `no_std`, pure | `BootInfo` v3: `SplashState` and `BootFlags` (§3.5), and the GELI key buffer (§3.4) |
| `boot/loader-efi` | `boot/` | UEFI | Splash, boot menu, boot environments, GELI unlock, `loader.conf`, `PREVLOG.TXT` viewer |
| `lib/loaderconf` | `lib/` | `no_std`, pure, fuzzed | FreeBSD `loader.conf` syntax: variables, `*_load` lines, includes, and the `loader.conf.d` order |
| `lib/qoi` | `lib/` | `no_std`, pure, fuzzed | QOI decoder for the splash image |
| `lib/zfs-boot` | `lib/` | `no_std`, pure, fuzzed | Read-only ZFS: vdev labels, uberblocks, the MOS, DSL under `zroot/ROOT/*`, and ZPL files (`lz4`, `zstd`, uncompressed) |
| Installer and live medium | `https://github.com/JamesKane/AbyssBSD/tree/7fd8e016698e/desktop` | Swift | `Installer`, `abyss-install`, `abyss/mk/live-image.sh` (ADR-0039) |
| `scoria-greetd` | `desk/greetd/` | Rust, root, from `rc(8)` | PAM, sessions, automatic login, the owner's password and disk key (§6, §7) |
| `scoria-greet` | `desk/greet/` | Rust, `scoria-ui` | The greeter's interface, in a restricted `scoriad` session |

---

## 3. The boot loader (`boot/loader-efi`)

`boot/loader-efi` boots installed systems and live media on `amd64`, `aarch64`, and later
`riscv64`. Today it reads `\EFI\ABYSS\KERNEL` and `\EFI\ABYSS\CMDLINE`, or `/boot/kernel/kernel` from
a UFS2 root. This section adds to it.

### 3.1 Configuration

`loader-efi` reads FreeBSD's files from the root it boots: `/boot/loader.conf`, then
`/boot/loader.conf.d/*.conf`, then `/boot/loader.conf.local`, as FreeBSD's loader orders them.

- **Tunables** (`kern.*`, `hw.*`, `vfs.root.mountfrom`, …) go into the kernel environment.
- **Loader variables** it acts on: `autoboot_delay` (`-1` waits, `0` silent with the menu on a
  held key, `NO` never shows it), `boot_single`, `boot_verbose`, `boot_serial`, `console`,
  `vfs.root.mountfrom`, `kernel`, `splash_image` (an AbyssBSD addition naming a QOI file).
- **`*_load="YES"`** for a module built into the kernel is accepted silently; for any other module
  it is logged, and the boot continues. Tunables naming LinuxKPI (`compat.linuxkpi.*`) are passed
  through and ignored by the kernel.
- `\EFI\ABYSS\CMDLINE` stays as an override for development.

Anything else `loader.conf` can say is recorded in compat-deviations.md when it first matters.

### 3.2 Splash and silence

1. **Native mode.** If firmware left the display in a native mode (at least 1024×768, 32-bit
   linear), `loader-efi` never calls `SetMode`. Only from a legacy 640×480 or 800×600 mode does it
   switch once, to the highest native mode.
2. **Silence.** `ConOut->OutputString` stamps firmware text over the framebuffer, so on a quiet
   boot `loader-efi` writes nothing to `ConOut` unless the boot fails or `V` is pressed. Its log
   still goes to the UART (`SPCR`/`DBG2`) and the `LogRing`.
3. **Splash.** Drawn offscreen and copied to the framebuffer once: the OEM ACPI `BGRT` image when
   valid, else `splash_image` (default `\EFI\ABYSS\SPLASH.QOI`), and a thin progress bar.
   [BOOTSPLASH.md](BOOTSPLASH.md) carries it on through the kernel's boot.

### 3.3 Boot menu, boot environments, crash log

With `autoboot_delay="0"`, `loader-efi` checks the keyboard once (`SimpleTextInputEx`) before
loading the kernel. With no key held and a clean previous boot, the kernel loads at once. `Space`,
`Esc`, or `Shift` held, or `LogRing.recovered > 0`, opens the menu over the splash:

```
┌──────────────────────────────────────────────────────────────────────────────┐
│                                   AbyssBSD                                   │
│                                                                              │
│      ⚠ Previous boot ended with a kernel panic (saved to PREVLOG.TXT)        │
│      ┌────────────────────────────────────────────────────────────────┐      │
│      │ ▸ AbyssBSD (zroot/ROOT/default)                         Active │      │
│      │   AbyssBSD (zroot/ROOT/update-2026-10-28)         Boot Env     │      │
│      │   AbyssBSD: single user (boot -s)                              │      │
│      │   AbyssBSD: verbose                                            │      │
│      │   View previous boot's log (\EFI\ABYSS\PREVLOG.TXT)            │      │
│      │   Reboot into firmware setup                                   │      │
│      └────────────────────────────────────────────────────────────────┘      │
│       ↑/↓ Select   Enter Boot   V Verbose                                    │
└──────────────────────────────────────────────────────────────────────────────┘
```

- **Boot environments** (`lib/zfs-boot`). `loader-efi` scans GPT partitions of type
  `freebsd-zfs`, reads the four vdev labels, picks the newest valid uberblock, walks the MOS and
  the DSL directory under `zroot/ROOT`, and lists each boot environment, the pool's `bootfs` first.
  Choosing one loads its `/boot/kernel/kernel` and `loader.conf` from that dataset and sets
  `vfs.root.mountfrom=zfs:zroot/ROOT/<be>`. This is FreeBSD's way: its `loader.efi` reads kernels
  from the pool, so `bectl` creates an environment with no step on the ESP, and an update that
  does not boot falls back to the previous environment. Kernels are not copied to the ESP
  (decided 2026-10-29).
- **Crash log.** On a machine with no serial port (the X870E, HARDWARE.md §5), after a panic or a
  watchdog reset, `loader-efi` saves the `LogRing` to `\EFI\ABYSS\PREVLOG.TXT` (as it does now) and
  offers it in the menu.

### 3.4 Encrypted disks and one password

Encryption is FreeBSD's: the pool sits on GELI providers, laid out as `bsdinstall`'s encrypted ZFS
install does (`geli init -b -g`: boot-time attach, readable by the loader). Decided 2026-10-29: one
password unlocks the disk and the session.

- **One prompt.** `loader-efi` finds GELI providers flagged for boot, asks for the passphrase once
  over the splash, decrypts them (AES-XTS, the key derived with PKCS #5 v2 as GELI records it), and
  reads the pool through them. It hands the keys to the kernel in the boot key buffer, as FreeBSD's
  loader does (`MODINFOMD_KEYBUF`), so the kernel attaches the providers without asking again.
  The passphrase itself is wiped once the keys are derived and is never passed on.
- **One password.** The installer uses the owner's account password as the GELI passphrase. When
  the loader unlocked the root disk at this boot, it says so in the kernel environment
  (`abyss.boot.unlocked_root=1`, an AbyssBSD addition recorded in compat-deviations.md), and
  `scoria-greetd` logs the owner in without asking, once per boot (§6.3). Unlocking the disk was
  the authentication. The lock screen, a logout, and every other account still ask.
- **Staying one password.** Changing the owner's password through Scoria re-keys the disk in the
  same step (§7).
- **Kernel side** (backlog N4, built 2026-12-20). `lib/fs/geli` reads and writes what FreeBSD
  15's `geli init` writes: version 7 metadata (its MD5 checked), the passphrase's key (PKCS #5 v2
  with HMAC-SHA-512), the master key, and each sector's AES-XTS under its run's key; it is tested
  against images FreeBSD's `geli` made on the build server, both key lengths. `lib/data/crypto`
  gained AES-XTS, PBKDF2 and MD5 for it. The loader asks `GELI Passphrase for disk0p3` (three
  tries, the passphrase tried first on the next provider, as FreeBSD's loader does), reads the pool
  through the decryption, and hands the keys over in `BootInfo::geli_keys` (handoff version 6), in
  boot data apart from `BootInfo`. The kernel's ELI class (`kernel/src/geom_eli.rs`) attaches
  every provider marked for boot with those keys before the root is mounted, then wipes them, and
  answers geli(8)'s `attach`, `detach` and `onetime` (encrypted swap), with `g_eli_str2ealgo`'s
  algorithm names (`aes` is geli's default). Each attached provider is in `kern.geom.confxml` as
  `g_eli_dumpconf` writes it, so `geli status` and `geli list` read it. Sectors are encrypted on
  the CPU's AES instructions where it has them (`kcrypto::Xts`, from the ECB and CBC routines TLS
  uses, one FP/SIMD section per sector; "accelerated software", as FreeBSD's `aesni` and
  `armv8crypto`); the constant-time software AES, at about 10 MB/s, is too slow for a desktop's
  disk. The loader still decrypts in software. The ELI class's claim lets the dump device lie
  under it, as `dumpdev=AUTO` puts it on the swap partition GELI then layers on. Not done: data
  authentication, ciphers other than AES-XTS, `setkey`/`delkey`/`kill`/`resize`/`suspend`, key
  files, the kernel's console prompt (the loader asks instead), and detaching on last close
  (`-d`). The `abyss.boot.unlocked_root` handover to the login is still to be done.

### 3.5 Handover (`bootproto` v3 → `sys/vt` → `gop-kms` → `scoriad`)

1. **`BootInfo` v3** carries the splash:
   ```rust
   #[repr(transparent)]
   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub struct BootFlags(u32);

   impl BootFlags {
       /// Keep the splash on screen; buffer console text in memory.
       pub const SPLASH_QUIET: Self = Self(1 << 0);
       /// Booted from read-only live media.
       pub const LIVE_MEDIA: Self = Self(1 << 1);
       /// `boot -s` (`RB_SINGLE`).
       pub const SINGLE_USER: Self = Self(1 << 2);
   }

   #[repr(C)]
   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub struct SplashState {
       pub flags: BootFlags,
       pub progress_rect: [u16; 4], // x, y, width, height in framebuffer pixels
   }
   ```
2. **Quiet console.** With `SPLASH_QUIET`, `fb-console` and `sys/vt` keep console output in
   `ttyv0`'s buffer, `/dev/klog`, and the `LogRing` without drawing it. Boot milestones (ACPI,
   PCIe, storage, USB, root mount, `rc`) advance the progress bar. A panic, an `init` failure, or
   `Esc`/`F1` drops quiet mode and shows the buffered text.
3. **Display driver.** `gop-kms` and native display drivers attach with `FirmwareState::LeftRunning`
   and adopt the scanout buffer without blanking (GRAPHICS.md §7.5).
4. **The greeter.** `scoria-greetd` starts the greeter's `scoriad` through seatd. The mode it finds
   is the one the firmware set, so its first frame replaces the splash with no mode set, and it
   reads the splash's background color (BOOTSPLASH.md §5.7) so that frame matches. On an
   automatic login the greeter is skipped and the user's own `scoriad` takes the display the same
   way.

---

## 4. Live media

The monorepo's `abyss/mk/live-image.sh` builds the medium (ADR-0039), from FreeBSD 15.1's `base.txz`
and this workspace's kernel, modules, `linker.hints` and `loader-efi`, pinned to one commit. It
carries the packages of every desktop the installer offers, so an install needs no network. The
live session and the installer's interface are ADE.

**Persistence** (decided 2026-10-29; the monorepo's medium does not do this yet, nor the corpus
capture below). On its first boot from a stick with spare space beyond the
image, the medium creates a writable UFS partition in that space, labelled `abyss-persist`, and
mounts it on every later boot. It keeps the live session's settings and saved
files across boots, and corpus captures. A stick with no spare space boots as before, with nothing
kept.

On new hardware, the medium is also how a board's ground truth is captured (`acpidump -dt`,
`devinfo -rv`, `pciconf -lv`, EDIDs) into `tests/corpus/<board>/` (P8.0), onto `abyss-persist`.

---

## 5. The installer

Restarted 2026-12-20 under [ADR-0041](adr/0041-otorongo-is-the-desktop.md) and the rulings Q1 to Q3
([RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) §1): built here, its interface is Otorongo's AppKit, on
amd64 and arm64. Nothing is taken from ADE's code; its lessons are (backlog I2, I4, I5): the plan is a
value, it is refused before any step exists, the step list is golden-tested, and the test installs and
boots what it installed.

### 5.1 Where it lives, and its parts

A SwiftPM package at the repository root, **`installer/`** (owner, 2026-12-20; Swift is approved for userland
applications, root `CLAUDE.md`): it installs AbyssBSD
(this kernel, loader and `CMDLINE`), which the portable desktop in `desktop/otorongo/` knows nothing
of. It depends on Otorongo's packages by path (`otorongo-platform` for processes, `otorongo-ipc` for
the wire, `otorongo-appkit` for the window) and follows Otorongo's rules: Swift 6.4, swift-testing,
tests under a second, green on Linux and in the FreeBSD jail, formats parsed as bytes, BSD-2-Clause.

| Target | What | Privilege |
|---|---|---|
| `InstallKit` | The plan, its validation, the disk inventory (parsed from `geom disk list`, `gpart show -lp`, `mount -p`, `zpool import` output, as bytes), the safety check, and the step list. No input or output of its own: a `Machine` protocol supplies the facts, so tests pass fixtures captured from real machines | none |
| `abyss-install` | The root service: reads a plan, takes the inventory **itself**, refuses what is unsafe, expands the plan and runs the steps, reporting progress. Milestone 1 is a command (`abyss-install [--dry-run] PLAN`); milestone 2 adds a socket that admits only the live session's user | root, on the medium only |
| `Installer` | The window (milestone 2): Jaguar's Installer screens, building a plan and sending it | the live session's user |

### 5.2 The plan

A property list, one install:

| Field | Value | Checked (before any step exists) |
|---|---|---|
| `disk` | device name, **serial number and size in bytes** | The disk exists with that serial and size when `abyss-install` runs (not when the window was drawn); a whole disk, not a partition |
| `erase` | what the person was told is on the disk (partition types and labels, file systems, and the exported ZFS pool a partition holds) | Equal to what is there now: what was shown is what is lost. Absent only for a disk with no partition table |
| `partitionsOnly` | optional; true: `erase` names only the partitions the new system replaces, and the disk's others are kept | A GPT disk; each named partition there now as shown; side by side (no kept partition among them); together big enough for ESP, swap and root. An ESP that comes first among them is kept in place and rewritten, so its partition GUID, which the firmware's boot entry names, stays; the rest are deleted and the swap and root added in their space, at explicit sectors and indexes |
| `layout` | `ufs`, `zfs` or `encrypted-zfs` | Known; ZFS only where `zfs.ko` is on the medium |
| `diskPassphrase` | the GELI passphrase (the account password), `encrypted-zfs` only | One line, not empty, at most 255 bytes, no NUL; absent for the other layouts; never printed |
| `swap` | MiB | Whole MiB; the disk holds ESP, swap and a root of at least 8 GiB |
| `hostname` | RFC 1123 | Labels of letters, digits and `-`, none empty, over 63 or edged by `-` |
| `keymap` | a name in `/usr/share/vt/keymaps` | A name, not a path |
| `timezone` | a zoneinfo name | No `..`, no leading `/`, exists on the medium |
| `hardwareClock` | optional; `utc` or `local`: what the computer's clock keeps, as tzsetup(8) asks. `local` writes `/etc/wall_cmos_clock`. Absent is UTC, as `tzsetup -s` leaves it; the window asks, unticked (local) by default, as tzsetup advises when unsure | One of the two |
| `account` | login, full name, password **hash** (SHA-512 `crypt`) | `pw`'s name rule (`pw_checkname`) plus backquote; full name without `:` or control characters; the hash only, never a password |
| `desktop` | `otorongo`, `sway` or `none` (ruling Q5) | Its packages are on the medium |

The account is the administrator: in `wheel`, `operator` and `video`. Root is locked, as Jaguar had
no root login; the administrator acts as root with `doas` and their own password (decision 9).

### 5.3 The safety check

`abyss-install` refuses, with a sentence a person can act on, a disk that: is mounted; holds the
running root or the medium; is part of an imported ZFS pool; is not the plan's (serial or size
differ); holds anything not listed in the plan's `erase`; is too small. An exported pool's partition
is erased as any other partition holding data is: `zpool import` is read, and the pool's name is
shown with its partition (and is part of `erase`, so a plan that did not show it is refused). While
the exported pools cannot be read (no ZFS on the medium, or a pool device it cannot place, such as a
whole disk or a `diskid/` name), a `freebsd-zfs` partition is refused as one that may hold any pool.
As `bsdinstall` does, each new swap and system partition has old ZFS labels cleared
(`zpool labelclear -f`, its failure ignored): a partition where a pool's was would otherwise still
show that pool, whose last labels lie at the partition's end. It also refuses when another
disk already carries one of the labels it would write (`abyssefi`, `abyssswap`, `abyssroot`), since
`fstab` names partitions by label. With `partitionsOnly` the same rules apply to the partitions it
replaces (in use, a pool's, changed since they were shown); the kept ones may be in use, and must not
carry those labels either. The refusal happens while the plan is compiled, so **no step list
exists** for a plan that should not run (ADE's lesson). On the X870E only the second NVMe, named by
its serial, may be written (Q20); that is the test's plan, not a rule in the installer.

### 5.4 Layouts

All are GPT with an ESP, as the guide ([INSTALL.md](INSTALL.md)) makes them, so FreeBSD's tools
manage the result:

| Layout | Partitions | Root |
|---|---|---|
| **UFS** (milestone 1) | `efi` 512 MiB `abyssefi`, `freebsd-swap` `abyssswap`, `freebsd-ufs` `abyssroot` | The release image's root, grown (`growfs`), soft updates with journaling (`tunefs -j enable`) |
| **ZFS** (after UFS) | `efi`, `freebsd-swap`, `freebsd-zfs` | `bsdinstall`'s datasets: `zroot/ROOT/default` as `bootfs`, `zroot/home`, `zroot/tmp`, `zroot/usr/{ports,src}`, `zroot/var/{audit,crash,log,mail,tmp}` |
| **Encrypted ZFS** (`geom_eli`, N4) | as ZFS, swap encrypted with a one-time key | the pool on GELI with the owner's password (§3.4) |

### 5.5 What it writes

1. The partition table and labels of §5.4.
2. The medium's **system image** (the release image `cargo xtask image --root release` makes, kernel,
   modules, `linker.hints` and `loader-efi` from one build) copied to the ESP and the root, as the
   guide copies it; the root grown and journaled.
3. The chosen desktop's packages from the medium's **offline repository** (`pkg -r <root>` with a
   repository configuration naming only the medium; nothing is fetched, backlog I8). Then the
   firmware packages `fwget -n -q` names for the machine, of those the medium carries (its
   `firmware` list), as bsdinstall's firmware step installs what fwget(8) names: FreeBSD's
   `gpu-firmware-amd-kmod-*` for the AMD GPUs the kernel drives (owner, 2026-12-21), whose modules
   the kernel reads its firmware images from. The live medium has them all installed, for its own
   display.
4. The account with `pw -R <root> useradd … -H 0`, the hash on standard input, never in an argument
   (every process can read arguments). Root locked (`pw usermod root -h -`); `doas` installed on every
   install from the medium's repository, and `/usr/local/etc/doas.conf` saying `permit :wheel`.
5. `rc.conf`: host name, `keymap`, `ifconfig_DEFAULT=DHCP`, `dumpdev=AUTO`, and per desktop
   (Otorongo: `seatd_enable`, `otorongo_session_enable`, `otorongo_settings_helper_enable`,
   `otorongo_authd_enable`); `/etc/localtime`; `fstab` by GPT label; `etc/pam.d/otorongo`.
6. `CMDLINE` on the ESP as the release image has it; a UEFI boot entry only when asked
   (`efibootmgr`).

A password never appears in a log, an argument list, a listing or a progress event. `--dry-run`
prints the step list; tests compare it with golden lists.

### 5.6 The test

The `<arch>-installer` boot case (`cargo xtask --remote test --tier boot --case x86_64-installer`) boots the **medium** in QEMU with an empty disk beside it,
gives `abyss-install` a plan, powers off, boots the installed disk **alone**, and passes when the
chosen desktop's login screen is up (for Otorongo: `loginwindow` and the greeter running, the
WindowServer on the display) and `uname -v` names AbyssBSD. The medium of milestone 1 is the stick's
root (`--root stick`, which already boots machines with blank disks) plus the system image, the
offline repository, the Swift runtime and `abyss-install`; milestone 3 replaces it with the live
medium of §4 (read-only root over a memory file system, backlog I7).

### 5.7 The window and the socket (milestone 2)

**The socket.** `abyss-install --serve` (root, from `rc(8)` on the medium: `abyss_install_enable`,
`abyss_install_user`) listens on `/var/run/abyss-install.sock`, a `SOCK_STREAM` socket carrying frames (a
four-byte length, then the message: the time zones alone are larger than a local `SOCK_SEQPACKET` record may
be on FreeBSD, `net.local.seqpacket.maxseqpacket`, 8 KiB by default). Like Otorongo's
`settings-helper`, it checks the peer on **every** request from the identity the kernel reports
(`LOCAL_PEERCRED`), never from anything sent: root or the one user `abyss_install_user` names (the live
session's). A request is one message, read as bytes (`InstallKit/Wire.swift`):

| Request | Answer |
|---|---|
| `machine` | The facts the window offers: each disk (device, serial, model, size, what is on it as `erase` would name it, and why it cannot be chosen, if it cannot), the keymaps, time zones, desktops and layouts the medium carries |
| `check(plan)` | `refused(sentence)` or the step list's purposes (no arguments), compiled as `install` would |
| `install(plan)` | Events on the same connection: `step(index, count, purpose)` as each step starts, then `done(device)`, `refused(sentence)` or `failed(index, purpose, output)`; one install at a time, a second is answered `busy` |
| `restart` | `restarting`, then `shutdown -r now`; refused until an install has finished (Finish Up's **Restart**) |

The plan is the property list of §5.2, and `abyss-install` compiles it against **its own** inventory
taken when the request arrives, so nothing the window believed is trusted. A failed step's output is
returned to the session's user; the password hash is never in a step's arguments or output (§5.5).
`abyss-install --connect PLAN` is the same request from a command line, as any permitted user.

**The window** (`Installer`, an Otorongo AppKit application, the live session user's): Jaguar's
Installer, 620×440 with the step list on the left (bullets: blue for the current step, gray once passed,
dimmed text for steps ahead), a bold title, a framed content box and **Go Back** / **Continue**
(references `welcome`, `licence-1…3`, `copying-1…6`, `complete`; REFERENCE-SCREENS §4.6; records in
`installer/refcheck/`). The large X watermark is Apple's artwork and is not drawn (a recorded
deviation). The steps:

| Step | Shows | Jaguar |
|---|---|---|
| Introduction | What will happen | Introduction |
| Read Me | The release notes on the medium | Read Me |
| License | The licences (BSD-2-Clause, FreeBSD's, the packages'), with Agree / Disagree as a sheet | License |
| Select Destination | The disks from `machine`, as a row of icons with their size; one that cannot be chosen is shown dimmed with its reason below. Choosing a disk with data names what will be erased (B6) | Select Destination |
| Installation Type | The desktop (Otorongo, Sway, none) and the layout (UFS; ZFS when the medium has it) | Installation Type |
| Your Account | Name, short name, password twice, computer name, time zone, keyboard | Setup Assistant's *Create Your Account*, moved here because the plan needs it before the copy |
| Installing | The step's purpose and a determinate bar from `step` events | Installing |
| Finish Up | Success or the refusal/failure text; **Restart** | Finish Up |

The window hashes the password itself (`crypt(3)`, `$6$` with 16 random salt characters) and keeps only
the hash; the password is never sent. Nothing is written before Installing; Continue on Your Account first
sends `check`, and a refusal stays on that step as a sheet with its sentence. A failed step's output has any
secret it was given (the hash) replaced before it is sent.

## 6. Login: `scoria-greetd` and `scoria-greet`

### 6.1 Processes

| Process | Privilege | Does |
|---|---|---|
| `scoria-greetd` | root, from `rc(8)` (`scoria_greetd_enable`) | Starts the greeter, runs PAM, opens and closes sessions, automatic login, the owner's password change (§7). No graphics and no parsing beyond its socket's messages and `greet.ucl` |
| Greeter `scoriad` | `_scoriagreet` (an unprivileged system user), devices from seatd | A restricted session: one output layout, no IPC bus, no `exec` bindings, no clients but `scoria-greet` |
| `scoria-greet` | `_scoriagreet` | The interface: user list or name field, password, keyboard layout, power actions. It holds no secrets beyond the password it is typing |

The greeter shares `scoria-lock`'s look and the floors of DESKTOP.md §8.2: it never takes a mode
set (§3.5), its targets reach the edges, and its power actions use hold-to-confirm.

### 6.2 A login

1. `scoria-greetd` starts the greeter `scoriad` and `scoria-greet` as `_scoriagreet`, connected to
   it by a socket pair.
2. `scoria-greet` sends a user name and a password. `scoria-greetd` runs PAM as root
   (`/usr/local/etc/pam.d/scoria-greet`: `auth` and `account` from `system`, and `session` with
   `pam_xdg`), so the greeter needs no setuid helper.
3. On success it stops the greeter's processes (the seat returns to seatd), then forks the
   session: `setusercontext(LOGIN_SETALL)`, the user's `XDG_RUNTIME_DIR` from `pam_xdg`, and
   `scoria-sup`, which starts the user's `scoriad`. `scoria-greetd` holds the PAM session open for
   the session's life, which `pam_xdg` needs (DESKTOP.md §3).
4. When `scoria-sup` exits, `scoria-greetd` closes the PAM session and starts the greeter again.

### 6.3 Automatic login

- **After an unlock.** Once per boot, if the kernel environment has `abyss.boot.unlocked_root=1`
  and `greet.ucl` names an owner, `scoria-greetd` opens the owner's session without the greeter,
  using a separate PAM policy (`scoria-greet-autologin`: `account` and `session` only). A later
  logout returns to the greeter, which then asks.
- Nothing else logs in automatically. There is no configuration for automatic login without an
  unlocked disk.

---

## 7. The owner's password and the disk

On an encrypted install the owner's password is also the GELI passphrase (§3.4). To keep them one:

- `scoriactl account password` (and the quick-settings entry that runs it) asks for the old and new
  passwords and sends them to `scoria-greetd`, which accepts the request only from the owner's own
  session (`LOCAL_PEERCRED`). It verifies the old password with PAM, changes it with PAM's
  `chauthtok`, and runs `geli setkey` on each boot provider with the old and new passphrases. If
  re-keying fails, the account password is changed back and the error is shown.
- `passwd(1)` still works, as on FreeBSD, but changes only the account. The next boot then needs
  the old passphrase at the loader, and the automatic login is skipped because the unlock no
  longer matches the account (§10 question 3).

---

## 8. Phasing

| Step | Work | Needs | Exit |
|---|---|---|---|
| **I.1** | `lib/loaderconf`, `lib/qoi`, `bootproto` v3; splash, silence, and the boot menu in `loader-efi`; the quiet console in `fb-console` and `sys/vt` | — | QEMU boots silently through the splash on both arches; a held `Space` opens the menu; FreeBSD 15.1's `loader.conf` from a P6 image is honored |
| **I.2** | `lib/zfs-boot`, fuzzed against `zpool`-made images from the build server; GELI in `loader-efi` and the boot key buffer | M-Z's on-disk work, or images made on FreeBSD | `loader-efi` lists and boots `zroot/ROOT/*` from images FreeBSD wrote, including a GELI-encrypted one after one passphrase prompt |
| **I.3** | *Superseded (ADR-0041): Otorongo's `loginwindow` and greeter are the login; D3 to D5 run them on this kernel* | | |
| **I.4** | *Superseded 2026-12-20 by I.4a to I.4e* | | |
| **I.4a** | `installer/`: `InstallKit` (plan, validation, inventory parsers, safety, steps) and `abyss-install` as a command, `--dry-run`. **Done 2026-12-20**: inventory from `kern.geom.confxml` (access counts mark a disk in use), 19 tests green on Linux and in the FreeBSD jail (`installer/tools/dev`); fixture from the build server; the X870E, Orange Pi and QEMU fixtures and the run of `abyss-install` itself come with I.4b | — | Golden step lists and every refusal tested on Linux and FreeBSD; fixtures from the X870E, the Orange Pi and QEMU |
| **I.4b** | The milestone-1 medium (§5.6) and the `<arch>-installer` boot case, desktop `none`. **Done 2026-12-20** on amd64: `cargo xtask image --root medium` (inputs from `installer/tools/medium-inputs`: `abyss-install` with its Swift libraries by `$ORIGIN`, and an offline repository of `pkg` and `doas`; `pkg-static` on the medium, base's `pkg(7)` would fetch); `x86_64-installer` passes: the medium and a wrong serial refused, a dry run writes nothing, the install runs, the disk boots alone, the account logs in and is root through `doas`, both file systems check clean | I.4a | amd64: the medium installs to an empty disk in QEMU and the disk boots alone |
| **I.4c** | The offline repository and desktop `otorongo`. **Done 2026-12-20** on amd64: the medium's repository carries `otorongo` (built from the tree by Otorongo's `build-ports.sh -p`), `swift-runtime` and the 136 FreeBSD packages they need (468 MB), with `pkg` and `doas`; the plan sets `otorongo_session_user` to the account. `x86_64-installer` installs with the medium's default route deleted, and the disk boots to Otorongo's login screen (`loginwindow`, the WindowServer on the `virtio-gpu` card, the greeter) | I.4b, D8a | The installed disk boots to Otorongo's login screen, with no network during the install |
| **I.4d** | arm64. **Done 2026-12-20**: `abyss-install` cross-built (`medium-inputs aarch64`: `build-package.sh`, its libraries by their ELF NEEDED entries in the build and the Swift SDK); an aarch64 `otorongo` package (`tools/swift-cross/make-otorongo-pkg-aarch64.sh`: the cross-built stage, bundled on the server with `otorongo-bundle --architecture aarch64`, the amd64 package's manifest) beside `swift-runtime` 6.4.4 and FreeBSD's 136 aarch64 packages (453 MB). `aarch64-installer` passes as `x86_64-installer` does | I.4c | As I.4c in QEMU on arm64 |
| **I.4e** | *Split 2026-12-20 into I.4e1 to I.4e5* | | |
| **I.4e1** | The socket (`--serve`, `--connect`, the wire, the peer check) and the `Installer` window (§5.7), with refcheck records against the gallery's installer screens. **Done 2026-12-20**: `abyss-install --serve` and `--connect` (`InstallKit`'s `Wire` and `InstallServer`, 31 tests); the `installer/window` package (`Installer`, `installer-scene`, 10 tests), both green on Linux and in the FreeBSD jail (`installer/tools/dev`); the record `installer/refcheck/installer-window.md` (measured against `welcome`, `licence-2`, `copying-3`, `complete`; eight recorded deviations). `x86_64-installer` and `aarch64-installer` pass with the install through the socket: another user refused, `live` installs, the hash never printed. The window runs in the live session with I.4e2 | I.4d | Wire and server tests on Linux and FreeBSD; `<arch>-installer` installs through the socket as an ordinary permitted user, and another user is refused; the window's screens rendered and compared |
| **I.4e2** | The live medium (§4, milestone 3): read-only root over a memory file system, the live session logged in automatically with `Installer` open. **Done 2026-12-20**: the medium boots a read-only root with `/etc` and `/var` over memory file systems (`/etc/diskless`, `conf/base/etc`), logs `live` in, and opens `Installer`, which installs through the socket; `x86_64-installer` and `aarch64-installer` pass | I.4e1 | `<arch>-installer` drives the window in the live session to an install, and the disk boots to the login screen |
| **I.4e3** | The ZFS layout (§5.4): `bsdinstall`'s datasets, `bootfs`, kernels read from the pool. **Done 2026-12-20**: `zfs.ko` is a release module on the medium; the disk boots from `zroot/ROOT/default` with `bsdinstall`'s nine datasets mounted; `x86_64-installer-zfs` and `aarch64-installer-zfs` pass. `abyss-install` now writes files with open(2) (mode 0644, created when missing), as `>` and `>>` do | I.4e1, M-Z (Z4) | As I.4c with `layout` `zfs` on both architectures |
| **I.4e4** | The encrypted layout. **Done 2026-12-20**: `encrypted-zfs` puts the pool on `gpt/abyssroot.eli` (`geli init -b -g`, AES-XTS 256, 4 KiB sectors, the account password as the passphrase, never printed) and swap on a one-time GELI provider; the loader asks once and the kernel attaches with its keys; `x86_64-installer-encrypted` and `aarch64-installer-encrypted` pass (one prompt, `geli status`, encrypted swap, the login screen). GELI itself is N4 (§3.4) | I.4e3, N4 (`geom_eli`) | As I.4e3 with `encrypted-zfs`; one passphrase at the loader |
| **I.4e5** | The X870E's second NVMe, named by its serial (Q20), from a stick; asked of the owner first. That NVMe (`nda1`, 24413C804394) is not spare: it holds stock FreeBSD 15.1 (the performance baseline), an earlier AbyssBSD (`abyssefi`, `abyssroot`) and a ZFS test pool (`abyszfs`, pool `abzhw`). **The owner's choice (2026-12-20): replace the earlier AbyssBSD.** `abyss-install` gained `partitionsOnly` (§5.2): it replaces p1 and p2 and keeps p3 to p6; the golden list for that disk is `installer/Tests/InstallKitTests/Fixtures/x870e-replace-otorongo.steps`, and `x86_64-installer-replace` and `aarch64-installer-replace` pass: in QEMU, beside two kept partitions, their GUIDs and data and the ESP's GUID unchanged, swap and root in the replaced space, the disk boots to the login screen. Found on the way: with `-a`, `gpart add` takes the best-fitting free stretch at or after `-b`, so the steps align the places themselves and pass no `-a`; and `abyss-install` set no umask, so one started under `umask 077` made a home directory its account could not enter (it sets 022 now). **On the X870E (2026-12-21)** the UFS install from the stick replaced p1 and p2 in 139 s (swap p2, root p7, the ESP's GUID kept), but did not boot: the loader takes the first `freebsd-ufs` partition on its disk with a kernel, and that was stock FreeBSD's p4, before the new p7 (the old root, p2, had come first). It could not start that kernel, so the firmware fell back to stock FreeBSD's entry. Fixed: the loader boots the partition `vfs.root.mountfrom` names (by GPT label or GUID) first, as FreeBSD's boots a configured `rootdev`, and the installer appends the root to the ESP's `EFI/ABYSS/CMDLINE` (`ufs:/dev/gpt/abyssroot`, or `zfs:zroot/ROOT/default`, which a disk with another FreeBSD's UFS root needs too, since UFS is tried first); `x86_64-installer-replace` now puts a kernel on the kept UFS partition, which comes first. Then all three layouts installed from the stick and booted on the X870E (2026-12-21): UFS; ZFS in 119 s (after the kernel's address-space allocator stopped panicking with "kstack arena too fragmented" during the system copy: its array of free ranges, fixed at 1,024, now grows, since a free must never fail, as in FreeBSD's vmem); and encrypted ZFS in 130 s, the passphrase typed at the loader. The login window takes clicks and the session gets login.conf's PATH. Follow-ups: a crashed ZFS install left `freebsd-zfs` with an exported pool in the replaced space, which the installer then refused to erase (cleared by hand with `zpool labelclear` and `gpart modify`); now an exported pool's partition is erased once its pool's name was shown, and new partitions have old labels cleared (§5.3). The installer did not ask whether the hardware clock keeps local time, as tzsetup(8) does, and the X870E's does, so the installed clock was 6 hours off; now the plan's `hardwareClock` says, and the window asks (§5.2). After a boot through the firmware's boot menu (F12) the stick's screen stayed black: the medium had no AMD firmware, and the Radeon driver took the firmware's scaled 1024x768 picture for a native one. The medium now carries FreeBSD's firmware packages and the driver turns the scaling off (GRAPHICS.md §16.5): the installer shows at 1080p (X870E, 2026-12-21) | I.4e2 | RELEASE2 §5's exit |

---

## 9. Decisions

Decided 2026-10-29:

1. **Kernels are read from ZFS**, from each boot environment, as FreeBSD's loader reads them
   (§3.3). Nothing is staged on the ESP.
2. **One password** unlocks the disk at boot and logs the owner in (§3.4).
3. **The live medium keeps a persistence partition** in a stick's spare space (§4).

Decided 2026-11-23 (ADR-0026):

4. **The installer is Scoria's**: `scoria-install` and `scoria-installd` in `desk/`, an
   unprivileged interface and a root service that validates the plan itself (§5). *Superseded 2026-12-14 (ADR-0039): the installer is the monorepo's.*
5. **Login goes through a greeter**: `scoria-greetd` (root, PAM) and `scoria-greet` (unprivileged,
   in a restricted `scoriad`) (§6).
6. **The medium is built here**, by `cargo xtask live-image`, for testing and release alike (§4).
   *Superseded 2026-12-14 (ADR-0039): the monorepo's recipe builds it.*

Decided 2026-12-20 (the owner):

7. **The installer lives in `installer/`** at the repository root, a SwiftPM package over Otorongo's
   packages (§5.1).
8. **The engine and a boot test come first**, driven by a command; the window is milestone 2 (§8,
   I.4a to I.4e).
9. **No root password on an installed system**: root is locked, and `wheel` uses `doas` (the
   `security/doas` package, on every install) with the administrator's own password. The live medium's
   root has no password; it is not the installed system's.

## 10. Open questions

1. **Updates.** The monorepo plans `abyss update` (its `PHASE17.md`): update a new boot
   environment and reboot into it. It needs a ZFS root (M-Z, I.2).
2. **Several users at once.** The greeter serves one session at a time. Fast user switching needs
   a `vt` and a seat per session and `scoria-greetd` tracking them; later.
3. **`passwd(1)` on an encrypted install.** Should a PAM module (in `desk/`) re-key the disk on any
   password change, so `passwd` keeps the one password too, or is the Scoria path enough?
4. **Packages on the medium.** An offline repository duplicates what is installed in the image.
   Copying the live image's installed packages to the target is smaller but ties the target to the
   medium's exact state.
5. **Localization.** Which languages and keyboard layouts the greeter and installer offer in the
   first release.
