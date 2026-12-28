# The machines

What is needed to reach and restart each one. Board facts are in `docs/hardware/platforms.md`; this file is for what changes.
**Dates matter:** an entry is what was true then. Correct it when you find otherwise. No passwords here.

Contents: [Build server](#build-server) · [X870E](#x870e) · [Orange Pi 6 Plus](#orange-pi-6-plus) ·
[Radxa Dragon Q8B](#radxa-dragon-q8b) · [Dell OptiPlex 3060](#dell-optiplex-3060) · [Mac Pro](#mac-pro-late-2013)

## Build server

- **Access:** `ssh abyss-build`, at 192.168.0.8 (2026-12-25, key checked by `HostKeyAlias 192.168.0.5`). If
  `~/.ssh/config` still has another address, ask the owner to change it. `doas` works.
- **System:** FreeBSD 15.2, the oracle for stock behavior. Everyone's `--remote` runs share it: a reset costs all of
  them. Never load graphics drivers, read `/dev/mem` or mount `lindebugfs` there.
- **If ssh drops mid-run,** the lease may have moved; the run goes on there, with its log under `~/abyss/src/build`.
- It can also boot AbyssBSD from its SSD (`tools/z690a`). That takes the server away from everyone: ask.

## X870E

Ryzen 9 7900X, Gigabyte X870E AORUS ELITE WIFI7. `docs/hardware/platforms.md` §5.

- **Address:** 192.168.0.34 (2026-12-22, stock FreeBSD and the stick).
- **Host key:** stock's at that address is the one below, checked 2026-12-25. `~/.ssh/known_hosts.abyss` has none for
  AbyssBSD there, and `deploy` accepts a new one without asking: compare or have the owner confirm it first.
- **May write:** only the WD PC SN740, `nda1`, serial `24413C804394`. The Samsung 980 PRO is Fedora's system
  disk, and the WD 8 TB and HGST 6 TB disks hold the owner's data: never touch those, Fedora's ESP or its entry.
- **Stock FreeBSD** is reached as `root` (key `SHA256:fBePh/ZhY/vl3wOnQnJJfBBK1Lvb7P7Rpv0RhjqtFyY`); `jkane` is refused
  (2026-12-25). The live stick makes a new host key at every boot.
- **Firmware entries** (2026-12-25): `0002` stock FreeBSD (first in the order), `0001` Fedora, `0003` AbyssBSD on
  `nda1`, `0004` the USB stick. The stick's number changes: read `efibootmgr`. After the stick is plugged in, the first
  restart lists only `UEFI:Removable Device`; BootNext to that entry starts the stick, which then has its own entry.
- **Restart:** a plain restart goes to stock FreeBSD, unattended since 2026-12-23. For AbyssBSD set BootNext `0003`.
  Getting back from Fedora needs the owner's password; there the syntax is `sudo efibootmgr -n 0003`, without `-b`.
- **Its installed AbyssBSD root is encrypted** (2026-12-23): every boot of `nda1` waits for the owner's
  passphrase. For unattended work use the live stick: from stock, mount its root (`/dev/da0p2`), put the kernel in a
  directory of its own in `/boot`, name it in `/boot/nextboot.conf`, set BootNext to the stick's entry. A random file
  put beside the kernel proves which machine answers, as the live system's host key is new each time.
- **No serial port.** Framebuffer, the loader's log on the ESP, and the watchdog.

## Orange Pi 6 Plus

CIX Sky1, arm64. `docs/hardware/platforms.md` §4, `docs/hardware/orangepi-6-plus/`. **Ask every time, even for ssh:** it is
lent back and forth with another project, which has partitions and boot entries on the same disk.

- **Address:** 192.168.0.9 on 2026-12-24, which is the Dell's since 2026-12-28: ask for the new one. FreeBSD: `ssh -o HostKeyAlias=192.168.0.20 jkane@ADDR`, then `su`.
  AbyssBSD: `ssh -o UserKnownHostsFile=~/.ssh/known_hosts.abyss -o HostKeyAlias=192.168.0.20 root@ADDR`.
- **May write:** only `nda1p1` (`abyssefi`) and `nda1p2` (`abyssroot`) of the Samsung 990 PRO, serial
  `S7LANU0Y715456L`. Never the Crucial P3 (ESP, Ubuntu, FreeBSD).
- **Boot:** FreeBSD is the default and stays so. AbyssBSD is `Boot000C`, by BootNext; only `efibootmgr -v` lists it.
  `Boot0007` belongs to the other project.
- **It sometimes jams on a software restart** (about 5 in 150 by 2026-12-23): no serial output, and only a power
  cycle helps. That is the board, not your kernel. BootNext survives it. Keep restarts few.
- **Serial:** `/dev/ttyUSB0` at 115200 when the cable is in; it often is not.
- Never read `/dev/mem` under FreeBSD: it panics. Stock FreeBSD's graphics driver resets the board.

## Radxa Dragon Q8B

SC8280XP. Read `docs/hardware/radxa-dragon-q8b/lessons.md` first; booting is in its `firmware-acpi-boot.md` §6.

- **Address:** 192.168.0.18 with the cable in `tcx0`, 192.168.0.22 in `tcx1` (2026-12-27; now `tcx0`):
  `ssh -o StrictHostKeyChecking=yes -o HostKeyAlias=192.168.0.22 -o UserKnownHostsFile=~/.ssh/known_hosts.abyss-stick-dragon
  root@ADDR`; the key is recorded under that address only. A newly written stick makes a new host key: compare it with the one printed on serial at its first boot.
- **After moving the cable while it runs**, the old port keeps its address and the route, as on FreeBSD, and nothing
  answers: over serial, `ifconfig tcxN inet OLDADDR delete`, or restart.
- **Serial:** `/dev/ttyUSB0` at 115200 (the cable is shared with the Orange Pi, so ask which board it is on). Root logs
  in without a password.
- **AbyssBSD runs from a USB stick only.** The NVMe holds Ubuntu and FreeBSD: only read it.
- **To try a kernel**, copy it to `/boot/kernel.test` on the stick and use `nextboot`; the root has room for one more.
  A new stick image is written by the owner (`tools/stick/write.sh`).
- **It starts the stick by itself** after power-on and after a restart. After a chip reset it can stop with a dark
  screen: the owner has to hold the power button.
- Never connect serial to the 3-pin header near USB-C: it carries 12-20 V.

## Dell OptiPlex 3060

Intel UHD 630, RTL8168H. A test bench without a screen most of the time. `docs/hardware/platforms.md` §10.

- **AbyssBSD is its only system** (2026-12-28), on the internal SSD `ada0`, LITEON 128 GB, serial
  `TW059X3VLOH0091N0E3D`: `abyssefi`, `abyssswap` (8 GB), `abyssroot` (UFS). There is no FreeBSD to go back to.
- **Address:** 192.168.0.9 (2026-12-28; the Orange Pi had it on 2026-12-24, so check the host key):
  `ssh -o StrictHostKeyChecking=yes -o HostKeyAlias=192.168.0.9 -o UserKnownHostsFile=~/.ssh/known_hosts.abyss-dell root@ADDR`,
  key `SHA256:GJDWIE5MXp1yeV4JgKZ8Udl5b41yyc9i1k3bwohrH7I`. Root has no password on the console.
- **Restart:** with no stick in, the SSD is the only entry. With the stick in, the firmware puts the stick first; set
  BootNext to the SSD's entry (`0003` on 2026-12-28). The firmware makes these entries itself and renumbers them: read
  `efibootmgr`.
- **To try a kernel**, `/boot/kernel.test` and `nextboot`. `deploy` does not know this machine; `~/.cache/stick/dell-bench/try.sh
  OUT-DIRECTORY` on the workstation does it.
- **A panic restarts it after 15 s; a hang needs the power button.** It has no watchdog (`isa: no Cannon Lake watchdog timer`).
- **The way back in** is the stick (`abyss-stick`, F12), which has a host key of its own.

## Mac Pro (Late 2013)

Two FirePro D700. `docs/hardware/macpro.md`.

- **Address:** 192.168.0.21 (2026-12-23), root by key; its known hosts are in `~/.cache/macpro/known_hosts`.
- **May write:** only the OWC Express 1M2 USB enclosure, serial `260626A80869`. The internal Apple SSD holds
  macOS: never write it.
- **Never `shutdown -r`:** the firmware starts macOS. Use `shutdown -p`; the owner starts it with Option held.
- **Its disk hangs on the KVM's hub** (2026-12-26): switching to another machine moves the enclosure there too. The owner
  powers the Mac down first; plan a test on another machine so that they can.
- **Heat:** one fan cools the CPU and both GPUs. Watch the temperatures under any combined load, and read
  `docs/hardware/macpro.md` before one.
