# Installing AbyssBSD

Status: built

This puts AbyssBSD on a disk of its own: the FreeBSD 15.2 base system as FreeBSD's installer leaves
it, with AbyssBSD's loader and kernel in place of FreeBSD's.

There are two ways:

- **The graphical installer**, on a medium that boots the machine to be installed
  ([installer.md](installer.md)). There is no medium to download yet: it comes with Release 2.
  [Section 10](#10-the-graphical-installer) says what it does and how a developer makes the medium.
- **By hand**, from a running FreeBSD system: sections 1 to 9. This gives a UFS (Unix File System)
  root and no desktop.

`cargo xtask --remote install-test` runs the commands in the blocks marked `sh install` below, in
order, against an empty disk, and then boots it. A change to a step here is a change to what is
tested.

## 1. What you need

- **A machine to install on:** 64-bit x86 or Arm with UEFI and ACPI, and no BIOS compatibility
  mode. Turn Secure Boot off. See [supported hardware](../hardware/supported.md).
- **A disk you can erase.** Everything on it is lost.
- **A running FreeBSD 15.2 system** to build and install from, as root, with the target disk
  attached. It can be on the target machine (installing to a second disk) or on another (installing
  to a disk in a USB enclosure).

## 2. Build the image

As root, once:

```sh
pkg install rustup-init git
```

Then as your own user (`sh` or `bash`; the tree pins its own toolchain):

```sh
rustup-init -y --default-toolchain none
. "$HOME/.cargo/env"
git clone --recurse-submodules https://github.com/JamesKane/AbyssBSD.git abyss
cd abyss
cargo xtask image --arch x86_64 --release --root release
```

For an Arm machine, use `--arch aarch64`. The build downloads FreeBSD's `base.txz`, checks it, and
writes `build/<arch>/disk-release.img`. It prints the path.

### 2.1 Building on AbyssBSD

The same steps build the tree on AbyssBSD itself. The toolchain `rust-toolchain.toml` pins is installed by
FreeBSD's `rustup-init` package, with its targets, and is downloaded from the Rust project. FreeBSD's `rust`
package does not build the tree: it is a different version and carries no standard library for the bare-metal
and UEFI targets, and building that would need `-Zbuild-std`, which the project does not use. The `rust`
package should still work as an application. Rust's 1.99.0 manifest lists `rustc` and `cargo` for
`x86_64-unknown-freebsd` and `aarch64-unknown-freebsd`.

## 3. Choose the disk

Everything from here is run as root, from the tree's directory (`su` keeps you there).

```sh
geom disk list          # names, sizes, and serial numbers
gpart show -l           # what is on each
```

Set these for the steps below. `DISK` is the whole disk (`nda1`, `ada1`, `da0`), never a partition.
**Check it against its serial number.** `SWAPSIZE` is the swap partition's size.

```sh
DISK=nda1
IMAGE=$PWD/build/x86_64/disk-release.img
SWAPSIZE=8g
```

If the disk already holds a partition table, destroy it. This is the step that loses its data:

```sh
gpart destroy -F $DISK
```

## 4. Partition it

A 512 MiB EFI system partition, swap, and the root in the rest of the disk:

```sh install
gpart create -s gpt $DISK
gpart add -a 1m -t efi -s 512m -l abyssefi $DISK
gpart add -a 1m -t freebsd-swap -s $SWAPSIZE -l abyssswap $DISK
gpart add -a 1m -t freebsd-ufs -l abyssroot $DISK
```

The labels `abyssefi` and `abyssroot` are what the installed `/etc/fstab` names. They differ from
FreeBSD's own (`efiboot0`, `rootfs0`), so the two can share a machine.

## 5. Copy the system onto it

The image's two partitions go into the first and third. The root then grows to fill its partition,
is brought up to date by a full check (the image's maker records no directory depths), and gets
soft-updates journaling, which FreeBSD's installer turns on too:

```sh install copy
md=$(mdconfig -a -t vnode -o readonly -f $IMAGE)
dd if=/dev/${md}p1 of=/dev/${DISK}p1 bs=1m
dd if=/dev/${md}p2 of=/dev/${DISK}p3 bs=1m
mdconfig -d -u $md
```

```sh install
growfs -y /dev/${DISK}p3
fsck_ffs -f -p /dev/${DISK}p3
tunefs -j enable /dev/${DISK}p3
```

## 6. Configure it

Mount the new root:

```sh install
mkdir -p /mnt/abyss
mount /dev/${DISK}p3 /mnt/abyss
```

Give root a password. The base system's root has none. `pw` asks for it:

```sh install
pw -R /mnt/abyss usermod root -h 0
```

The host's name, DHCP on every network interface, and `sshd`. Change what you want otherwise. These
are FreeBSD's `rc.conf` variables:

```sh install
sysrc -f /mnt/abyss/etc/rc.conf hostname=abyss ifconfig_DEFAULT=DHCP sshd_enable=YES
echo "/dev/gpt/abyssswap	none	swap	sw	0	0" >> /mnt/abyss/etc/fstab
```

Optional:

- **Time zone** (UTC otherwise): `cp /mnt/abyss/usr/share/zoneinfo/Europe/London /mnt/abyss/etc/localtime`
- **An ssh key for root** (`sshd` refuses root's password):

  ```sh
  mkdir -m 700 /mnt/abyss/root/.ssh
  cp /home/you/.ssh/id_ed25519.pub /mnt/abyss/root/.ssh/authorized_keys
  chmod 600 /mnt/abyss/root/.ssh/authorized_keys
  echo 'sshd_flags="-o PermitRootLogin=prohibit-password"' >> /mnt/abyss/etc/rc.conf
  ```

- **A user of your own:** `pw -R /mnt/abyss useradd -n you -m -G wheel -h 0`

Then:

```sh install
umount /mnt/abyss
```

## 7. Boot it

**If it is the machine's only system,** move the disk in (or leave it) and power on. The firmware
starts `EFI/BOOT/BOOTX64.EFI` (`BOOTAA64.EFI` on Arm) from the new partition.

**If another system stays on the machine,** add a boot entry and try it once with `BootNext`, so
that a failure falls back to what booted before. From FreeBSD on that machine:

```sh
efibootmgr                                   # note BootOrder
mount -t msdosfs /dev/${DISK}p1 /mnt/abyss
efibootmgr -c -a -L AbyssBSD -l /mnt/abyss/EFI/BOOT/BOOTX64.EFI
umount /mnt/abyss
efibootmgr -o <the BootOrder you noted>      # -c may have put the new entry first
efibootmgr -n -b <the new entry's number>
shutdown -r now
```

Log in as root. `uname -s` says `FreeBSD`, so that FreeBSD's software runs; `uname -v` says
`AbyssBSD`.

## 8. After installing

- **Packages:** `pkg` works as on FreeBSD 15.2, against FreeBSD's repositories.
- **Boot options** are one line in `/boot/efi/EFI/ABYSS/CMDLINE`. The image's is
  `boot_multicons=YES boot_serial=YES` (the screen and the first serial port).
- **A new kernel** and its modules go in a directory of their own, such as `/boot/kernel.test`.
  `nextboot -k kernel.test` tries it once, and the reset after that starts `/boot/kernel.ABYSSBSD` again
  ([build and test](../dev/build-and-test.md)). There is no boot menu: if `/boot/kernel.ABYSSBSD` itself does not
  start, mount the root from another system and put the old one back.
- **Where AbyssBSD differs from FreeBSD:** [deviations](../overview/deviations.md).

## 9. When it does not boot

- **A machine with no serial port:** the loader saves the previous boot's kernel messages to
  `EFI/ABYSS/PREVLOG.TXT` on the EFI partition. Read it from the other system.
- **A black screen or a reset on a machine with a recent Radeon card:** add
  `hw.drmn.kms=0 hw.drmn.debug=0` to the command line. The display driver was written for
  the integrated 610M, the RX 6750 XT and the 2013 Mac Pro's FirePro D700s only.
- **The root is not found:** the kernel mounts what `/etc/fstab` on the root names for `/`. Check
  that the label there matches the partition's (`gpart show -l`).

## 10. The graphical installer

The medium boots to a live session with the installer open. It asks for a disk, a desktop
(Otorongo, Sway or none), a layout (UFS, ZFS, or encrypted ZFS) and an account,
shows what will be erased, and installs without a network. The account is the administrator: root has no
password, and `doas` takes its place. With encrypted ZFS the account's password also unlocks the disk
at each start. All three layouts are tested in QEMU on both architectures and boot on the X870E. Sway has been
installed in QEMU only ([Sway](../designs/sway.md)).

Making the medium needs the build server ([build and test](../dev/build-and-test.md)) with Otorongo's
packages built on it:

```sh
installer/tools/medium-inputs amd64            # the installer and its offline packages, on the server
cargo xtask --remote image --arch x86_64 --release --root medium
```

For an Arm machine, use `aarch64` in both.

## 11. Test machines: a USB stick and one-shot kernels

A test machine needs no FreeBSD partition for bring-up or for trying kernels.

| Task | How |
|---|---|
| Make a stick image (DHCP, `sshd`, a key, its own partition labels) | `cargo xtask image --root stick --authorized-key <public key>` |
| Write the image to a stick | `tools/stick/write.sh IMAGE /dev/sdX --serial S` (Linux; `--list` shows serials, `--dry-run` stops after the checks); `tools/stick/write-macos.sh` on macOS |
| Install on the machine started from the stick | `cargo xtask install --arch A --image FILE --host H --disk D --serial S [--erase] [--swap SIZE] [--authorized-key K] [--password-file F]` |
| Try a kernel once | `nextboot -k kernel.test`, or `cargo xtask deploy` ([build and test](../dev/build-and-test.md)) |
| Capture a machine's ground truth | `tools/capture/` |

`cargo xtask install` runs the `sh install` steps above over `ssh`. It writes nothing unless the machine runs
AbyssBSD from a stick, has the right architecture, the disk has the serial number given and nothing on it in
use, and (without `--erase`) no partition table. It is a developer's tool, not a second installer. The
`<arch>-stick` and `<arch>-nextboot` boot cases test both.

The loader switches `/boot/nextboot.conf` off on the disk before using it, so a kernel that hangs or panics is
followed by the normal one. The loader cannot write ZFS: on a ZFS root, one-time settings go in
`EFI/ABYSS/NEXTBOOT` on the EFI partition, which it removes as it reads ([installer.md](installer.md) §2.2).

A second system to fall back to is designed and not built: see [installer.md](installer.md) §6.

Stock FreeBSD is still needed on a test machine for performance comparisons
([performance](../dev/performance.md)). The build server stays on FreeBSD: it runs `makefs`, bhyve and the
reference side of comparisons.
