---
name: hardware-run
description: Run, boot, deploy to or probe AbyssBSD's physical machines safely (X870E, Orange Pi 6 Plus, Dell OptiPlex, Mac Pro, and the build server). Use it before any ssh to a lab machine, cargo xtask deploy, nextboot, efibootmgr, reboot, kernel install, display or sound test on real hardware, when a machine does not answer or has changed address, and when waiting for a machine to come back. It holds which machines need permission, which disks must never be written, and a wait script that works.
---

# Work on a physical machine

A mistake here costs the owner a walk to the machine, or their data. Read the machine's part of
[references/machines.md](references/machines.md) first: access, disks, boot entries and known traps.

## 1. May you use it?

- The machines are shared with other projects and sessions. **Ask before the first use in a session**, even for
  ssh, unless the owner has just offered the machine. Permission given in an earlier session has lapsed. The
  build server is the exception: it is there for `--remote` runs.
- What the owner approved is what you run. A step beyond it that can blank a display, restart, hang or write a
  disk needs its own question.
- One such command at a time. Never put a harmless pre-check and the step it checks in one command line.
- On any FreeBSD here: no `/dev/mem` and no driver debugfs (`lindebugfs`). They have reset machines. `pciconf`,
  `devinfo`, `dmesg`, `sysctl` and `acpidump` are the tools; `tools/capture/` has a ground-truth script.

## 2. Is it the right machine?

Addresses come from DHCP and move; another machine may hold the old one. The host key is the identity. Give ssh the
known-hosts file or `HostKeyAlias` from `machines.md`, with `BatchMode=yes` and `ConnectTimeout`. Do not turn host
key checking off, and do not try a range of addresses. If the last address fails, ask the owner for the new one,
then update `machines.md`.

`uname -s` prints `FreeBSD` on AbyssBSD too. Use `uname -v`: only ours contains `AbyssBSD`.

## 3. Try a kernel for one boot

Never overwrite the machine's own kernel (`/boot/kernel.ABYSSBSD`, or `/boot/kernel` on older installs) to try something. With a one-shot boot, a bad kernel costs one reset.

**X870E and Orange Pi**, running AbyssBSD from their designated disk:

```sh
cargo xtask deploy --machine x870e --host ADDR --dry-run   # the checks only
cargo xtask deploy --machine x870e --host ADDR --reboot    # copy, boot once, wait, confirm the new kernel
cargo xtask deploy --machine x870e --host ADDR --keep      # only when it has proved itself
```

Pass `--host` if the address built into the command (`xtask/src/deploy.rs`) is not the one in `machines.md`. `deploy` checks the disk's serial number and the boot
entry, and sets BootNext. If it refuses, find out why; do not go round it by hand. `--keep` deletes the previous
`/boot/kernel.old`, so see first whether someone keeps something there. `--loader` is **not** one-shot.

**Anything else** (`docs/dev/build-and-test.md`, "Trying a kernel for one boot"): put the kernel, its `*.ko` and
`linker.hints` in `/boot/kernel.test`, then `nextboot -k kernel.test`. Modules load only into the kernel of their
own build. Check the copies' SHA-256.

One good start does not prove what runs at start-up: a race with firmware can show once in ten. Start the test kernel
several times before it replaces the default (the Dragon lost its sound that way).

Before every restart, answer two questions:

- **Which system will the firmware start?** Often not the one running. Read `efibootmgr`, then set BootNext
  (`efibootmgr -n -b NNNN` on FreeBSD). Do not change the boot order.
- **What brings it back if this kernel hangs?** A panic resets by itself; a hang needs a watchdog or a person. If
  it is a person, tell the owner before, not after.

A loader and kernel from different trees can hang silently after "exiting boot services". If the boot protocol
changed, install them as a pair, with the owner's agreement.

## 4. Wait for it yourself

Do not ask "is it up?". Record the boot time before the restart, so the wait cannot match the system going down:

```sh
W=.claude/skills/hardware-run/scripts/wait-boot.sh
T=$(ssh OPTIONS root@ADDR sysctl -n kern.boottime | sed 's/.*sec = \([0-9]*\),.*/\1/')
# restart, then, as a background command:
$W --after "$T" --timeout 300 abyss -- ssh OPTIONS root@ADDR
```

It takes `abyss` or `freebsd`, prints what answered, and on expiry prints the last thing it saw. An address or host
key can differ between the systems on one machine. If a wait expires, suspect the pattern, the address or the key
before the machine, and check with one plain command. No answer does not show that it hung.

Then confirm the kernel under test is the one running: `sysctl kern.bootfile` and `uname -v`. A failed copy or a
panic brings back the old kernel, and its results look like yours.

Run the programs of `tests/user` over ssh under `set -m` and without `timeout`, or some fail on stock too: the group of a
shell without a terminal is orphaned, so `SIGTSTP` is ignored, and `timeout` is the reaper of what they leave.

## 5. Read before you ask

- `dmesg`, `/var/log/messages`, and the serial log where there is a cable (one reader on the port at a time).
- After scripted restarts, search the serial log for `panic:`. A panic during shutdown resets the machine, which then
  comes back as if nothing had happened.
- After a hang or panic: `EFI/ABYSS/PREVLOG.TXT` and `LOGRING.TXT` on the ESP; whether `/boot/nextboot.conf` was
  consumed says whether the boot reached our loader.
- If a failure is silent, add the log line first, so that the next restart answers the question.

Ask the owner only for what needs eyes, ears or hands. Say exactly what to look for, and use a script that
runs on a timer: they may be at another screen, or that screen may be the one going blank.

## 6. Hand it back

Leave the machine as the owner expects to find it: its usual system running, BootNext and `nextboot` not armed,
no test load running. Report what ran, on which kernel, what you saw as opposed to inferred, and what you left
on the machine. Update `machines.md` if an address, key, boot entry or trap changed.
