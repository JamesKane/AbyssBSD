# Boot loader, live medium, installer and login

Status: partly built

How AbyssBSD boots an installed disk, what the live medium is, and how the graphical installer works. The
installer and the loader's kernel loading, ZFS boot and disk unlocking are built. The loader's splash, boot
menu and one-password login are designed and not built.

## 1. Overview

| Piece | Where | What |
|---|---|---|
| `boot/loader-efi` | UEFI | The loader: kernel, modules, settings, ZFS boot environment, disk unlock, saved log |
| `boot/loader-conf` | `no_std`, pure | `loader.conf` syntax, boot options, module names and paths, `nextboot.conf` |
| `boot/bootproto` | `no_std`, pure | The handoff from loader to kernel, `BootInfo` |
| `lib/fs/zfs-boot` | `no_std` | Read-only ZFS for the loader |
| `lib/fs/geli` | `no_std` | GELI (FreeBSD's disk encryption) metadata, keys and sectors, shared with the kernel |
| `installer/` | Swift | `InstallKit`, `abyss-install` and the `Installer` window |

FreeBSD's `loader.efi` is not used. What the installer writes is FreeBSD's own layout and configuration, so
FreeBSD's tools manage an installed system.

Rules the design holds to:

| Rule | Consequence |
|---|---|
| One mode set, no flicker | The loader keeps the firmware's native display mode and hands it on |
| Silent unless asked (not built) | No countdown; a menu appears only on a held key or after a crash |
| FreeBSD's configuration, read as FreeBSD reads it | `loader.conf` names and meanings are FreeBSD's |
| Crash evidence reachable | On a machine with no serial port the previous boot's log is saved to the EFI partition |
| Plan, then act | The installer changes nothing until the plan is complete and confirmed; its root service checks the plan itself |
| No surprise erasure | Data on a disk is named before it is erased, and the plan must name what is lost |

Not goals: legacy BIOS or MBR boot; Forth or Lua menus; resizing another system's partitions; network installs
(everything comes from the medium).

## 2. The boot loader

`boot/loader-efi` boots installed systems and media on `x86_64` and `aarch64`. It needs ACPI 2.0 or later.
It loads the kernel at a random 2 MiB-aligned slide (`kaslr=0` turns that off), builds the first page tables,
exits boot services and jumps. It disables the firmware watchdog. When booting fails it says why and returns
to the firmware after 10 seconds, so the boot manager tries the next option.

### 2.1 Which kernel

| Order | Source | Kernel | Root |
|---|---|---|---|
| 1 | UFS2 (Unix File System) partition on the loader's disk | `/boot/kernel.ABYSSBSD/kernel`, else `/boot/kernel/kernel`, else `/boot/kernel.old/kernel`; memory disk `/boot/abyss/md` | The one `vfs.root.mountfrom` names (by GPT label or GUID) first, else the first with a kernel |
| 2 | ZFS pool on the loader's disk | the same three, in the boot environment | `zfs:DATASET` |
| 3 | The EFI partition | `EFI/ABYSS/KERNEL`, memory disk `EFI/ABYSS/MD` | from the command line |

- `/boot/kernel` belongs to FreeBSD's kernel package and `freebsd-update`; installs made before our kernel had a directory
  of its own keep ours there. A kernel says whose it is and which handoff it takes in an ELF note
  (`bootproto::KernelNote`). The loader passes over one it cannot start, says why, and tries the next.
- While the kernel's package is being upgraded, `/boot/abyss/upgrading` names a directory with a whole kernel, and that comes
  first ([pkgbase](../designs/pkgbase.md) §3.3).
- With `vfs.root.mountfrom=zfs:…` the pool is tried before UFS. The installer appends the root to
  `EFI/ABYSS/CMDLINE`, because a disk may carry another FreeBSD whose UFS root would otherwise be found first.
- The command line is the text of `EFI/ABYSS/CMDLINE`. Boot flags (`-s`, `-v`, `-m`, `-h`, `-D` and the
  rest) and `name=value` words stand for the same variables as on FreeBSD.
- A UFS root with no `vfs.root.mountfrom` set gets one naming its own partition.

### 2.2 One-time settings

| File | Used for | How it is consumed |
|---|---|---|
| `/boot/nextboot.conf` | UFS root; written by `nextboot(8)` | Switched off on the disk before anything in it is used. If it cannot be switched off it is ignored |
| `EFI/ABYSS/NEXTBOOT` | Any root, ZFS included (the loader cannot write ZFS) | Deleted as it is read; follows the command line, so its settings win |

A `kernel` setting names the directory under `/boot`; if that kernel does not load, the normal one boots. The
files are untrusted: values are printable ASCII, and a line that is not a setting is counted and left out.

### 2.3 ZFS boot environments and `loader.conf`

The loader reads the pool itself: the four vdev labels, the newest valid uberblock, the meta object set and the
dataset tree (`lz4`, `zstd` or uncompressed). The boot environment is the one `vfs.root.mountfrom` names, else
the pool's `bootfs`, else `POOL/ROOT/default`. Kernels are read from the pool, as FreeBSD's loader reads them,
so `bectl` creates an environment with no step on the EFI partition.

From a ZFS boot environment it reads `/boot/loader.conf` then `/boot/loader.conf.local`. Each `name_load="YES"`
module is read from `module_path` (at most `MAX_MODULES`, 8) and handed to the kernel to load before the root
is mounted. `zfs.ko` is loaded unless `zfs_load` says no. A UFS root's `loader.conf` is not read by the loader.

### 2.4 Encrypted disks

Encryption is FreeBSD's GELI, laid out as `bsdinstall`'s encrypted ZFS install does (`geli init -b -g`:
attached at boot, readable by the loader).

- The loader asks `GELI Passphrase for disk0p3` (three tries per provider; the passphrase is tried first on the
  next provider), derives the keys, reads the pool through them and wipes the passphrase.
- The keys go to the kernel in `BootInfo::geli_keys`, in boot data apart from `BootInfo` (FreeBSD's
  `MODINFOMD_KEYBUF`). The kernel's ELI class (`kernel/src/geom_eli.rs`) attaches every provider marked for
  boot before the root is mounted, then wipes the keys.
- `lib/fs/geli` reads and writes what FreeBSD 15's `geli init` writes: version 7 metadata (MD5 checked), the
  passphrase key (PKCS #5 v2 with HMAC-SHA-512), the master key and per-sector AES-XTS keys. It is tested
  against images made by FreeBSD's `geli`.
- The kernel answers `geli(8)`'s `attach`, `detach` and `onetime`, and reports providers in
  `kern.geom.confxml`, so `geli status` and `geli list` work. Sectors use the CPU's AES instructions where it
  has them; constant-time software AES (about 10 MB/s) is too slow for a desktop's disk. The loader decrypts
  in software.
- The dump device may lie under the ELI class, as `dumpdev=AUTO` puts it on the swap partition.

Not built: data authentication, ciphers other than AES-XTS, `setkey`, `delkey`, `kill`, `resize`, `suspend`,
key files, a passphrase prompt on the kernel console, detach on last close (`-d`).

### 2.5 Handover

`bootproto` version 6. `BootInfo` carries the kernel image, memory map, early serial console, GOP (Graphics
Output Protocol) framebuffer, firmware tables, command line, environment, symbols, entropy, the log ring, the
memory disk, the loader's partition GUID (the kernel mounts that EFI partition on `/boot/efi`), preloaded
modules and GELI keys. A kernel rejects a handoff whose version or size it does not know. The loader never
sets a video mode: the kernel and the display drivers inherit the firmware's.

### 2.6 The persistent log

The loader keeps a 256 KiB log ring at an address it records in the `AbyssLogRing` EFI variable. After a panic
or reset it saves the previous ring to `EFI/ABYSS/PREVLOG.TXT` and writes what it found to
`EFI/ABYSS/LOGRING.TXT`.

### 2.7 Not built

| Item | Design |
|---|---|
| Native mode | From a legacy 640×480 or 800×600 mode only, switch once to the highest native mode |
| Silence and splash | On a quiet boot write nothing to `ConOut` unless booting fails or `V` is pressed; draw the splash ([boot splash](boot-splash.md)) |
| Quiet console | A `BootFlags::SPLASH_QUIET` in the handoff: the kernel buffers console text without drawing it; a panic, an `init` failure, `Esc` or `F1` shows it. Also flags for live media and single user |
| Boot menu | With `autoboot_delay="0"`, check the keyboard once; `Space`, `Esc`, `Shift` or a recovered log opens a menu: boot environments (the active one first), single user, verbose, view the previous log, firmware setup. `-1` waits; `NO` never shows it |
| `loader.conf` | `loader.conf.d/*.conf` in FreeBSD's order, and `loader.conf` on UFS roots. `*_load` for a module built into the kernel is accepted silently; unknown ones are logged. `compat.linuxkpi.*` tunables are passed through and ignored. A `splash_image` variable (an AbyssBSD addition) |
| `riscv64` | The loader for it |

## 3. The live medium

`cargo xtask image --root medium` builds it, from the kernel and loader, `abyss-install`, the window, the
Otorongo desktop and offline package repositories. `installer/tools/medium-inputs` makes the inputs on the build server
(into `~/abyss/installer-inputs/<arch>/`: `abyss-install` with its Swift libraries found by `$ORIGIN`, the
`Installer.app`, the package repository and the firmware package list).

- The root is read-only; `/etc` and `/var` are memory file systems (`/etc/diskless`, `conf/base/etc`).
- The session account `live` is made at each boot, logged in, with `Installer` open.
- `abyss-install --serve` runs from `rc(8)` (`abyss_install_enable`, `abyss_install_user`).
- The system to install is packages: a mirror of FreeBSD's signed base repository, with the sets an install gets and
  what they need, and a repository of ours ([pkgbase](../designs/pkgbase.md)). The mirror also has the base package
  a desktop's packages need (`FreeBSD-clibs-lib32`).
- A third repository holds `pkg` and `doas`, each desktop's packages with their FreeBSD dependencies, and the
  firmware packages for the GPUs the kernel drives. The medium has all that firmware installed, so its own GPU
  works. `pkg-static` is used, because base's `pkg(7)` would fetch.
- On amd64 that repository's `mesa-libs` is FreeBSD's with a fix of ours for AMD's GPUs (`tools/mesa`), one revision
  up. Until our repository is public ([pkgbase](../designs/pkgbase.md) §3.4), a newer version from FreeBSD's replaces it
  on an installed system, and the fix is gone there.
- `zfs.ko` is a module on the medium.

Not built:

- **Persistence.** On first boot from a stick with spare space, make a UFS partition labelled
  `abyss-persist` there and mount it every boot, for live-session settings, files and hardware captures. A
  stick without spare space keeps nothing.
- Capturing a new board's ground truth from the medium (`acpidump -dt`, `devinfo -rv`, `pciconf -lv`, EDIDs)
  into `tests/corpus/<board>/`.

## 4. The installer

A SwiftPM package in `installer/`, over Otorongo's packages by path (`otorongo-platform` for processes,
`otorongo-ipc` for the wire, `otorongo-appkit` for the window). It follows Otorongo's rules: Swift 6.4,
swift-testing, tests under a second, green on Linux and FreeBSD, formats parsed as bytes, BSD-2-Clause. It
lives outside `desktop/otorongo/` because it installs this kernel, loader and `CMDLINE`, which the portable
desktop knows nothing of. `installer/tools/dev` runs its tests.

### 4.1 Parts

| Target | What | Privilege |
|---|---|---|
| `InstallKit` | The plan, validation, disk inventory, safety check, step list, wire protocol. No input or output of its own: a `Machine` protocol supplies the facts, so tests pass captured fixtures | none |
| `abyss-install` | The root service: reads a plan, takes the inventory itself (`kern.geom.confxml`; access counts mark a disk in use), refuses what is unsafe, runs the steps and reports progress. A command (`abyss-install [--dry-run] PLAN`) or `--serve` | root, on the medium only |
| `Installer` (`installer/window/`) | The window: builds a plan and sends it | the live session's user |

### 4.2 The plan

A property list describing one install. Every field is checked before any step exists.

| Field | Value | Check |
|---|---|---|
| `disk` | device name, serial number, size in bytes | The disk exists with that serial and size when `abyss-install` runs; a whole disk, not a partition |
| `erase` | what the person was told is on the disk (partition types and labels, file systems, any exported ZFS pool a partition holds) | Equal to what is there now. Absent only for a disk with no partition table |
| `partitionsOnly` | optional; `erase` then names only the partitions replaced, and the rest are kept | A GPT disk; each named partition present as shown; side by side; together big enough for EFI, swap and root. An EFI partition that comes first among them is kept and rewritten, so its GUID, which the firmware's boot entry names, stays; the others are deleted and swap and root added in their space at explicit sectors and indexes |
| `layout` | `ufs`, `zfs`, `encrypted-zfs` | ZFS only where `zfs.ko` is on the medium |
| `diskPassphrase` | GELI passphrase (the account password), `encrypted-zfs` only | One line, not empty, at most 255 bytes, no NUL; never printed |
| `swap` | MiB | The disk holds the EFI partition, swap and a root of at least 8 GiB |
| `hostname` | RFC 1123 | Labels of letters, digits and `-`, none empty, over 63, or edged by `-` |
| `keymap` | a name in `/usr/share/vt/keymaps` | A name, not a path |
| `timezone` | a zoneinfo name | No `..`, no leading `/`, exists on the medium |
| `hardwareClock` | optional, `utc` or `local` | `local` writes `/etc/wall_cmos_clock`; absent is UTC. The window asks, unticked (local) by default, as `tzsetup` advises when unsure |
| `account` | login, full name, password hash (SHA-512 `crypt`) | `pw`'s name rule (`pw_checkname`) plus backquote; full name without `:` or control characters; a hash only |
| `desktop` | `otorongo`, `sway`, `none` | Its packages are on the medium |

The account is the administrator, in `wheel`, `operator` and `video`. Root is locked, and `wheel` uses `doas`
with the administrator's own password.

### 4.3 The safety check

`abyss-install` refuses, with a sentence a person can act on, a disk that:

- is mounted, holds the running root or the medium, or is part of an imported ZFS pool;
- differs from the plan in serial or size;
- holds anything not listed in `erase`;
- is too small;
- or when another disk already carries a label it would write (`abyssefi`, `abyssswap`, `abyssroot`), since
  `fstab` names partitions by label.

An exported pool's partition may be erased once its pool's name has been shown and is in `erase`
(`zpool import` is read). While exported pools cannot be read (no ZFS on the medium, or a pool device that
cannot be placed, such as a whole disk or a `diskid/` name), a `freebsd-zfs` partition is refused as one that
may hold any pool. New swap and system partitions have old ZFS labels cleared (`zpool labelclear -f`, failure
ignored), because a pool's last labels lie at the partition's end.

With `partitionsOnly` the same rules apply to the replaced partitions; kept ones may be in use and must not
carry those labels. The refusal happens while the plan is compiled, so no step list exists for a plan that
should not run.

With `gpart add -a`, the best-fitting free stretch at or after `-b` is taken, so the steps align positions
themselves and pass no `-a`. `abyss-install` sets umask 022 so that a restrictive caller cannot make a home
directory its account cannot enter.

### 4.4 Layouts

All are GPT with an EFI partition, as [the guide](installing.md) makes them.

| Layout | Partitions | Root |
|---|---|---|
| `ufs` | `efi` 512 MiB `abyssefi`, `freebsd-swap` `abyssswap`, `freebsd-ufs` `abyssroot` | `newfs -U -j`: soft updates with their journal, as `bsdinstall` makes it |
| `zfs` | `efi`, `freebsd-swap`, `freebsd-zfs` | `bsdinstall`'s datasets: `zroot/ROOT/default` as `bootfs`, `zroot/home`, `zroot/tmp`, `zroot/usr/{ports,src}`, `zroot/var/{audit,crash,log,mail,tmp}` |
| `encrypted-zfs` | as `zfs` | The pool on `gpt/abyssroot.eli` (`geli init -b -g`, AES-XTS 256, 4 KiB sectors, the account password); swap on a one-time GELI provider |

### 4.5 What it writes

1. The partition table and labels.
2. The EFI partition, from the medium's image of it, and the system, by `pkg -r <root>`: `FreeBSD-set-minimal`,
   `FreeBSD-set-base`, `pkg` and `AbyssBSD-kernel`, as `bsdinstall`'s `pkgbase` does it, without FreeBSD's kernel. The
   keys go to the new root first, where `pkg` looks for them, and it checks the base repository's signature. The loader
   on the EFI partition and the kernel's package are of one build. `/usr/local/etc/pkg/repos/FreeBSD.conf` enables
   `FreeBSD-base`, so `pkg upgrade` brings FreeBSD's updates; our own repository has no public place yet.
3. The desktop's packages from the medium's offline repository (a configuration names
   only the medium's), then the firmware packages `fwget -n -q` names for the machine among those the medium
   carries (FreeBSD's `gpu-firmware-amd-kmod-*`, whose modules the kernel reads images from).
4. The account with `pw -R <root> useradd … -H 0`, the hash on standard input, never in an argument (every
   process can read arguments). Root locked (`pw usermod root -h -`). `doas` on every install, with
   `/usr/local/etc/doas.conf` saying `permit :wheel`.
5. `rc.conf` (host name, `keymap`, `ifconfig_DEFAULT=DHCP`, `dumpdev=AUTO`; for Otorongo `seatd_enable`,
   `otorongo_session_enable`, `otorongo_session_user`, `otorongo_settings_helper_enable`,
   `otorongo_authd_enable`), `/etc/localtime`, `fstab` by GPT label, `etc/pam.d/otorongo`.
6. `CMDLINE` on the EFI partition, with the root appended (`ufs:/dev/gpt/abyssroot` or
   `zfs:zroot/ROOT/default`); a UEFI boot entry only when asked (`efibootmgr`). Files are written with
   `open(2)`, mode 0644.

A password never appears in a log, an argument list, a listing or a progress event. `--dry-run` prints the step
list, which tests compare with golden lists.

### 4.6 The socket and the window

**Socket.** `abyss-install --serve` listens on `/var/run/abyss-install.sock`, a `SOCK_STREAM` socket carrying
frames (a four-byte length, then the message; a stream is used because the time zones alone exceed FreeBSD's
`SOCK_SEQPACKET` record limit, `net.local.seqpacket.maxseqpacket`, 8 KiB). It checks the peer on every request
from the kernel's `LOCAL_PEERCRED`, never from anything sent: root or the one user `abyss_install_user` names.
A request is one message read as bytes (`InstallKit/Wire.swift`).

| Request | Answer |
|---|---|
| `machine` | Each disk (device, serial, model, size, contents as `erase` would name them, why it cannot be chosen), the keymaps, time zones, desktops and layouts on the medium |
| `check(plan)` | `refused(sentence)` or the step purposes, compiled as `install` would |
| `install(plan)` | `step(index, count, purpose)` events, then `done(device)`, `refused(sentence)` or `failed(index, purpose, output)`. One install at a time; a second is `busy` |
| `restart` | `restarting`, then `shutdown -r now`; refused until an install has finished |

The plan is compiled against the service's own inventory taken when the request arrives, so nothing the window
believed is trusted. A failed step's output has any secret it was given replaced. `abyss-install --connect PLAN`
makes the same request from a command line.

**Window.** An Otorongo AppKit application in the style of Mac OS X 10.2's Installer: 620×440, the step list
on the left, a title, a content box and Go Back / Continue. The large X watermark is Apple's artwork and is not
drawn. Comparisons and recorded deviations are in `installer/refcheck/`.

| Step | Shows |
|---|---|
| Introduction | What will happen |
| Read Me | The release notes on the medium |
| License | BSD-2-Clause, FreeBSD's and the packages' licences, with Agree / Disagree |
| Select Destination | The disks as icons with sizes; an unusable one is dimmed with its reason; choosing a disk with data names what will be erased |
| Installation Type | Desktop (Otorongo, Sway, none) and layout (UFS; ZFS when the medium has it) |
| Your Account | Name, short name, password twice, computer name, time zone, keyboard |
| Installing | The step's purpose and a determinate bar |
| Finish Up | Success or the failure text; Restart |

The window hashes the password itself (`crypt(3)`, `$6$` with 16 random salt characters) and keeps only the
hash. Nothing is written before Installing; Continue on Your Account first sends `check`.

### 4.7 Tests

The `<arch>-installer`, `-installer-zfs`, `-installer-encrypted` and `-installer-replace` boot cases
(`cargo xtask --remote test --tier boot --case x86_64-installer`) boot the medium in QEMU with an empty disk,
drive the window in the live session, power off, and boot the installed disk alone. They pass when the
desktop's login screen is up and `uname -v` names AbyssBSD. `-installer` also checks that another user is
refused, that a wrong serial is refused, that a dry run writes nothing, and that the install runs with no
default route.

`-installer-sway` installs the Sway desktop instead and uses it by its keys ([Sway](../designs/sway.md) §8).

The medium installs and the disk boots on the X870E in all three layouts. There, writes are allowed only to the
second NVMe, named by its serial; that is the test's plan, not a rule in the installer. Its stock FreeBSD
partitions are kept (`partitionsOnly`; golden list
`installer/Tests/InstallKitTests/Fixtures/x870e-replace-otorongo.steps`).

## 5. Login

An installed Otorongo system logs in through Otorongo's `loginwindow` and greeter
(`desktop/otorongo/docs/`). The design of the deferred Scoria desktop has its own greeter
([desktop-scoria.md](../designs/desktop-scoria.md)).

Designed, not built: **one password** unlocks the disk and the session on an encrypted install.

- The installer already uses the account password as the GELI passphrase.
- The loader, having unlocked the root disk, sets `abyss.boot.unlocked_root=1` in the kernel environment (an
  AbyssBSD addition, to record in [deviations](../overview/deviations.md)).
- The login service then logs the owner in once per boot without asking. A logout, the lock screen and other
  accounts still ask. Nothing else logs in automatically.
- Changing the owner's password re-keys the disk in the same step (`geli setkey` on each boot provider; if it
  fails, the account password is changed back). Only the owner's own session may ask. `passwd(1)` changes only
  the account, so the next boot needs the old passphrase and skips the automatic login.

## 6. A rescue system

Designed, not built. The firmware's default boot entry is a known-good AbyssBSD with the network, `sshd` and
disk tools; the system under test is started once with `BootNext`, so a hang becomes a watchdog reset back to
rescue. A second small root on the disk, with its own EFI partition, holds it; the loader must then be told
which root is its own, as FreeBSD reads `rootdev` from `/efi/freebsd/loader.env`. Until then a USB stick left
plugged in serves.

## 7. Open

- **Updates** into a new boot environment (`abyss update`); needs a ZFS root.
- Several users at once: needs a `vt` and a seat per session.
- Whether a PAM module should re-key the disk on any password change, so `passwd` keeps one password too.
- Whether packages should be copied from the live image's installed set instead of an offline repository.
- Which languages and keyboard layouts the greeter and installer offer.
- Signed updates of kernel, loader and desktop ([pkgbase](../designs/pkgbase.md)).
