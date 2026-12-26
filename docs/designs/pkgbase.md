# The packaged base system (`pkgbase`)

Status: partly built (§2, §3, and of §4 a test root and the installer)

How AbyssBSD lives with a base system that `pkg` or `freebsd-update` replaces under it: its kernel in a directory of its
own, its kernel and loader as packages, and images and installs made from FreeBSD's packages. The behavior reference is
FreeBSD `release/15.2.0`: `release/packages/`, `Makefile.inc1`, `usr.sbin/bsdinstall/scripts/pkgbase.in`,
`usr.sbin/freebsd-update/`, and the published repository `base_release_2` and update indexes.

## 1. What FreeBSD does

### 1.1 The packages

The 15.2 repository has 509 packages for amd64 and 501 for aarch64, all with prefix `/`.

| Package | Owns under `/boot` | Pulled in by |
|---|---|---|
| `FreeBSD-kernel-generic` | `/boot/kernel/*`: the kernel and every module (866 files on amd64, 729 on aarch64) | `FreeBSD-set-kernels` only; `bsdinstall` names it itself |
| `FreeBSD-bootloader` | `loader*`, `boot1.efi`, `lua/`, `defaults/`, `fonts/`, `device.hints` (a configuration file), and the directories `/boot/kernel`, `/boot/modules`, `/boot/efi` | `FreeBSD-set-minimal` |
| `FreeBSD-firmware-*` | `/boot/firmware/*` | sets |
| `FreeBSD-dtb` (aarch64) | `/boot/dtb/*` | sets |

- **No base set needs a kernel.** `FreeBSD-set-minimal` and `FreeBSD-set-base` do not depend on
  `FreeBSD-kernel-generic`, so a
  system without it is complete, and `pkg upgrade` does not add it.
- A further kernel `CONF` is the package `FreeBSD-kernel-conf` with the directory `/boot/kernel.CONF`
  (`INSTALLEXTRAKERNELS`).
- No base package writes the EFI partition. An installed `loader.efi` there grows old until someone copies the new one.
- 18 files carry `schg` (libc, `libthr`, `libsys`, `ld-elf32`, `init`, `login`, `passwd`, `su` and others). `pkg` clears
  the flag, replaces the file and sets it again.
- Four base packages have scripts: `runtime`, `utilities` and `caroot`, and `pkg` itself.
- The `FreeBSD-base` repository is defined in `/etc/pkg/FreeBSD.conf` and disabled. An install enables it in
  `/usr/local/etc/pkg/repos/FreeBSD.conf`.

### 1.2 `freebsd-update`

It refuses to run where `/usr/bin/uname` belongs to a package. On an install from `base.txz`, with AbyssBSD's kernel in
`/boot/kernel`:

| Command | Effect on our kernel |
|---|---|
| `freebsd-update fetch install` | **Replaces it.** The index lists `/boot/kernel/kernel` and the modules by those paths. `uname -i` (`ABYSSBSD`) is only used to rename `/boot/ABYSSBSD`, which is not in the index, and `UpdateIfUnmodified` does not cover `/boot`. So the first patch that touches the kernel puts FreeBSD's kernel, and its copy of any module we have too (`zfs.ko`), over ours |
| `freebsd-update -r … upgrade` | None. It drops the component `kernel/generic`, as less than half its files are there, and says the kernel is to be updated by hand |

The first row comes from running the script's own filters over the published index of 15.1's patches. The old kernel is
kept in `/boot/kernel.old`, but our loader has no menu to choose it, and FreeBSD's kernel does not start from our
loader.
FreeBSD's userland patches are wanted and work.

## 2. Our kernel's own directory

AbyssBSD's kernel, modules and `linker.hints` move to **`/boot/kernel.ABYSSBSD/`**, FreeBSD's own place for a kernel
configuration that is not the default. No FreeBSD package or index names it, so neither tool can touch it, and FreeBSD's
kernel may be installed beside it.

- **Loader:** it looks for `/boot/kernel.ABYSSBSD/kernel`, then `/boot/kernel/kernel`. The second serves installs made
  before the move. It checks that the file is AbyssBSD's (an ELF note, §3.2) and passes over one that is not, saying so.
- `kernelname` and `module_path` name the directory used, so `kern.bootfile`, `kern.module_path`, `kldload`, `devmatch`,
  `kldxref`, `freebsd-update`'s backup and `crashinfo` follow without change. Two places name `/boot/kernel` outright
  and
  must not: the defaults in `kernel/src/mib.rs` and the preloaded modules' paths in `kernel/src/syscall/kld.rs`.
- `nextboot -k kernel.test` and `cargo xtask deploy` keep their meaning; `deploy` replaces the directory in use.
- Our build of `zfs.ko` and the like live there and never in `/boot/modules`, where packages of drivers built for
  FreeBSD's kernel go. Those do not load on ours.

The alternatives are worse. A locked or conflicting package that claims `/boot/kernel` stops `pkg`, but not
`freebsd-update`, and makes every base upgrade an argument with the solver. `IgnorePaths /boot/kernel` in
`freebsd-update.conf` works only until the file is merged or replaced.

**Installs that exist** need `Components src world` in `/etc/freebsd-update.conf` until they have moved. To
move: replace the loader on the EFI partition first (`cargo xtask deploy --loader`), then link the kernel's directory
(`cp -Rpl /boot/kernel /boot/kernel.ABYSSBSD`). `deploy` uses the new directory once it is there. A new install needs no
setting, as `freebsd-update` leaves out files that are not installed.

## 3. Our packages

### 3.1 What they hold

| Package | Files | Notes |
|---|---|---|
| `AbyssBSD-kernel` | `/boot/kernel.ABYSSBSD/*` | `vital`, so `pkg autoremove` and a careless `pkg delete` leave it |
| `AbyssBSD-loader` | `/boot/abyss/loader.efi`, and the script that copies it to the EFI partition | `vital`; `AbyssBSD-kernel` depends on it |
| `AbyssBSD-kernel-dbg` | Symbols | Optional |
| `AbyssBSD-sway` | The Sway desktop's configuration and scripts | Optional; depends on FreeBSD's packages ([sway](sway.md) §3) |
| `AbyssBSD-repository` | `/etc/pkg/AbyssBSD.conf` and the repository's key in `/usr/share/keys/abyssbsd` | Made only when there is a public key (§3.4) |

They come from a repository of our own, `AbyssBSD`, with its own key (the owner's) and the ABI strings of the
FreeBSD release they are for
(`FreeBSD:15:amd64`). No package of ours has a `FreeBSD-` name or a file of FreeBSD's.

`cargo xtask package [--arch A] [--version V] [--key FILE] [--with DIR]` stages the files under `build/<arch>/packages`, with a
manifest and a file list for each package, and `create.sh`, which makes the packages and the repository with `pkg`. On
FreeBSD the command runs it; elsewhere the directory is copied to a FreeBSD of any architecture. The version is the
FreeBSD release and the time in minutes, so a later build is a later version. The packaged kernel keeps its symbol table;
its debug information is in `-dbg`, in `/usr/lib/debug`.

### 3.2 Loader and kernel together

A kernel accepts one version of `BootInfo` (`bootproto::VERSION`). Upgraded separately, or with an older boot
environment
started by a newer loader, the machine would not boot. So:

- The kernel carries an ELF note with its name and the handoff version it takes. The loader reads it before loading.
- The loader can write every version from the one the first packaged kernel takes. A loader is therefore never too new.
- `AbyssBSD-loader` is installed before the kernel that needs it, which the dependency states. A kernel that is too
  new for
  the loader is refused with a message, and the next choice is tried.

`/boot/abyss/install-loader` copies the loader to the EFI partition, after each upgrade or by hand. It replaces a file
only if that is AbyssBSD's loader, writes and checks the new one beside it first, and keeps the old one as
`BOOTX64.OLD`. If no EFI partition is mounted on `/boot/efi`, or no loader there is ours, it changes nothing and says
what to do. FAT cannot replace a file in one step, so for a moment only the copies are there: a power cut then needs the
firmware's boot menu or a stick.

A power cut while the partition is written leaves it dirty, and `fsck_msdosfs -p` reports failure the first time even when
it repairs everything, which stops FreeBSD's boot. The `fstab` of images and installs therefore has `failok` on
`/boot/efi`.

### 3.3 The previous kernel, and an upgrade cut short

`pkg` keeps no old kernel, and replaces files one after another: each is unlinked, then the new one renamed to its place.
Cut short, that leaves a kernel and modules of different builds. So the kernel's package has two scripts:

- **Before:** it links the running kernel's directory to `/boot/kernel.old` (or moves it, on the first install over files no
  package owns), then writes that name to `/boot/abyss/upgrading`. If it cannot, `pkg` stops with nothing changed.
- **After:** it removes `/boot/abyss/upgrading`.

The loader looks first in the directory that `/boot/abyss/upgrading` names, on UFS and ZFS. Running the upgrade again
finishes it. A second upgrade without a restart between keeps `/boot/kernel.old`, as that is the kernel that runs. The
scripts do nothing in a jail, under another root (`pkg -r`, `pkg -c`) or under another kernel.

The loader's last choice is `/boot/kernel.old`, when the others do not load. Choosing it at boot needs the menu designed
in [installer](../system/installer.md) §2.7. On a ZFS root, an upgrade into a new boot environment is the better way back.

### 3.4 The published repository

One repository for each major release and architecture, `AbyssBSD`, holds the packages of §3.1, the Otorongo desktop
(`otorongo`, `swift-runtime`), and those of FreeBSD's that we have changed, such as `mesa-libs` (`tools/mesa`).
`installer/tools/medium-inputs` leaves the last two kinds in `~/abyss/installer-inputs/<arch>/ours`, the same files as
the medium has, and `--with` adds that directory.

- **Ours before FreeBSD's.** The repository has priority 10, above FreeBSD's 0. Where both have a package, `pkg`
  installs ours, and keeps it when FreeBSD's version is higher. An upgrade also puts ours in place of a package from the
  installer's medium, where without the priority a newer FreeBSD version replaces it. It does not for a package that came
  from FreeBSD's repository, as `pkg` leaves a package with its repository while that is configured:
  `pkg install -r AbyssBSD mesa-libs`, once, changes that. So we must follow FreeBSD's versions: until we do,
  a system stays at our older one, security fixes included. A package that we no longer publish goes back to FreeBSD's
  at its next higher version.
- **Signature.** `tools/package/sign.sh DIR KEY` signs with an RSA key as FreeBSD does, and systems check the
  key's fingerprint. It runs on any machine with `openssl`, `tar` and `zstd`: the repository is made on FreeBSD without a
  key, copied to where the key is, signed and published from there. `--key FILE` does it at once, for a trial. A new key reaches them as an upgrade of `AbyssBSD-repository`, signed with the old one. `pkg update`
  says that a catalogue has no trusted key, goes on with the one it has, and exits with 0.
- **The public key** is `tools/package/repository.pub`. While that file is missing, `AbyssBSD-repository` is not made and
  the installer sets up FreeBSD's repositories only. `--public FILE` and `--url URL` name others, for a trial.
- **Place.** GitHub Releases, one release with the tag `packages-15-amd64` and so on, whose files are the repository.
  `tools/package/publish.sh` puts them there: packages first, the catalogue last. It refuses an unsigned
  catalogue, and other contents under a name that is taken. A release has no directories and GitHub renames files with a comma, so a
  package with an epoch gets a full stop there in its file's name; the version in the catalogue is unchanged.

The boot case `<arch>-repository` shows this against a web server that answers as GitHub does.

## 4. Images and installs from packages

- `cargo xtask fetch-base --packages` fetches a set and what it depends on (by default all of base, and `pkg`: 213 packages
  and 183 MiB on amd64), on any host. It checks the catalogue's signature against the fingerprints of
  FreeBSD's two keys, that the catalogue is of this architecture and release, and each package against the catalogue.
  It keeps a mirror that `pkg` can use, the unpacked files, and an `mtree` specification with their owners, modes and
  flags for `makefs`. The mirror also has `FreeBSD-clibs-lib32`, which none of the sets needs but `llvm19` does, and so
  every desktop with Mesa. The signature is an RSA one of the catalogue's SHA-256 written as hexadecimal text.
  15.1's catalogue has no lists of files: they come from each package's own manifest.
- `FreeBSD-set-base` against `base.txz` on amd64: the files both have are the same, byte for byte, with the same owners,
  modes and flags. The packages lack what is made at an install (`/etc/passwd` and the password databases, the links in
  `/etc/ssl/certs`), `etcupdate`'s copy of `/etc`, 404 files of `FreeBSD-tests` and 3 of the 32-bit libraries.
- The root is made by `pkg --rootdir` on a FreeBSD host, as `bsdinstall` does, from the mirror (whose signature `pkg`
  checks too) and our own repository, in seconds and without privileges (`INSTALL_AS_USER`). The install scripts run,
  and `/var/db/pkg/local.sqlite` is there. Owners, modes and flags come from the catalogue; what is in no FreeBSD
  package is root's. `pkg`'s own record of them (`METALOG`, which FreeBSD's image build uses) also names directories
  such as `/root` with mode 0755 before it names them with their own.
- The boot case `<arch>-pkgbase` starts such a system: the multi-user checks, then `pkg` finds every dependency and
  every file as packaged. FreeBSD's kernel is not installed, and `/boot/kernel` is empty.
- Tests move over one root at a time. `base.txz` stays until 16.0 no longer has it.
- The installer's medium carries the mirror and our repository, and the installer runs `pkg -r` on the new disk
  ([installer](../system/installer.md) §4.5). It leaves `FreeBSD-kernel-generic` out and enables `FreeBSD-base`. It
  installs `AbyssBSD-repository` too, once that exists (§3.4).
- The medium's own root, and the release image that is copied to a disk by hand, are made from `base.txz`.
- An install from `base.txz` can become a packaged one. Whatever tool does it may put FreeBSD's kernel in
  `/boot/kernel`,
  which is harmless after §2.

## 5. What must be shown

| Check | Where |
|---|---|
| `freebsd-update fetch install` with a patch that has a kernel leaves `kern.bootfile` ours and the machine boots | QEMU, a 15.1 root |
| Install from packages; `pkg upgrade` 15.1 to 15.2 of the whole base while running, `schg` files and libc among them; reboot into our kernel | QEMU, both architectures, UFS and ZFS roots |
| The same with `FreeBSD-kernel-generic` installed | QEMU |
| An upgrade of our two packages; one cut short at each step still boots | QEMU |
| An older boot environment starts under the newer loader | QEMU |
| `pkg check -s` on the installed base finds nothing changed | QEMU |
| The published repository: ours before FreeBSD's, a foreign signature refused (§3.4) | QEMU |

`pkg` goes by the release of the userland that runs: it asks before it takes packages of a newer one, and stops when nobody
answers. A move from 15.1 to 15.2 is therefore something an administrator starts, with `pkg -o IGNORE_OSVERSION=yes` for
`update` and `upgrade`. The boot cases `<arch>-upgrade` and `<arch>-upgrade-zfs` do the second and third rows, from a system `pkg` installed on the
build host. `<arch>-update` does the first: FreeBSD's patched kernel arrives in `/boot/kernel`, and ours is unchanged and starts.

The first four rows on both architectures are the Release 2 exit ([roadmap](../overview/roadmap.md) §2.4).

## 6. Order of work

1. The kernel's directory, and the ELF note the loader chooses by (built).
2. The loader's older handoff versions, when there is a second one.
3. `cargo xtask package`, the packages, their scripts and the EFI partition script (built); upgrade tests in `xtask` (built).
4. Roots from packages in `xtask` (built, for one boot case), and the installer (built).
5. The exit runs, and a trial against 16.0's packages.

Step 1 needs no packages, and protects installs from `freebsd-update`.

## 7. Open

- **The first publication, deferred by the owner.** Until it, no build makes `AbyssBSD-repository`, and an installed system gets
  no updates of our packages. A medium made after step 1 is not given out before step 5. In order:
  1. The owner makes an RSA key with a password, outside the repository and off the build server, and puts its public half in
     `tools/package/repository.pub`, which is committed. From then on builds and media name the repository.
  2. `installer/tools/medium-inputs` for each architecture, which leaves our packages in `ours`; Mesa's follows FreeBSD's
     current version.
  3. `cargo xtask --remote package --arch A --with .../ours` for each, without `--key`, and a copy of both to where the key is.
  4. The owner signs each with `tools/package/sign.sh`.
  5. `tools/package/publish.sh -n` shows what goes up; the owner agrees; then without `-n`. It has not run against GitHub.
  6. An install from the medium, then `pkg update` and `pkg upgrade` on it from the public place.
- Whether our `osreldate` may stay behind a newer userland's, as after an upgrade to 16.0: `pkg` compares it for ports
  packages and may refuse or ask.
- How `pkg` treats a base upgrade cut off by a power failure on our UFS and ZFS; FreeBSD gives no promise either.
