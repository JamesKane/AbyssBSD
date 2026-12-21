# One repository, one installer, and test machines without FreeBSD

- Status: **Superseded** (2026-12-18) by ADR-0041 and `MIGRATION-V2.md`, except §2 (forks) and §5 (test
  machines). Was **Proposed** (2026-12-16). Scope only: nothing has been moved, removed or pushed.
  [§7](#7-decisions-for-the-owner) lists what the owner has to decide.
  **Revised 2026-12-18:** §1 (the move) is superseded by the owner's migration plan, `MIGRATION-V2.md`:
  a new repository, not a merge into the monorepo (see the note at the top of §1). §2 and §5 stand.
  **§3 and §4 are void** where they rest on ADE or Scoria: ADE is deprecated and Scoria deferred
  ([ADR-0041](adr/0041-otorongo-is-the-desktop.md))
- Decision record: [ADR-0040](adr/0040-one-repository.md) (Proposed)
- Builds on: [ADR-0039](adr/0039-installer-from-the-monorepo.md),
  [ADR-0026](adr/0026-desktop-scoria.md), [INSTALLER.md](INSTALLER.md), and the monorepo's
  `desktop/docs/INSTALLER-STRATEGY.md` ("the strategy" below)

"The monorepo" is the old one, `../AbyssBSD` (a sibling checkout, archived at the move): ADE (the Swift desktop), its installer, a ports overlay, board
notes, and three FreeBSD forks as submodules. "This tree" is AbyssBSD-Rust.

The request has four parts:

1. Move this tree into the monorepo.
2. Remove the FreeBSD forks that are no longer needed.
3. Adopt ADE's installer, make ADE an optional, complete desktop in Release 2, and stop ADE and
   Scoria from each building the same thing.
4. Get our test medium to where a test machine needs no FreeBSD partition.

Parts 1, 2 and 4 can start now. Part 3's installer waits on two spikes that nobody has run: ADE
built on FreeBSD 15.x, and ADE running on this kernel.

## 1. The move

> **Superseded 2026-12-17 by `MIGRATION-V2.md`.** The plan builds a **new repository** (v2) with this tree
> at its root and Otorongo under `desktop/otorongo/`, instead of merging this tree into the old monorepo.
> Kept from this section: the root, not a subdirectory, for this tree (§1.1's reasoning), and the list of
> things that change (§1.2), now with a script for the path rewrites. Changed: the old monorepo's
> history is not part of v2, ADE is not imported, and only `docs/boards/` and the needed part of `ports/`
> come over. Rehearsed on clones 2026-12-18. The text below is the first proposal, kept for its evidence.

### 1.1 Recommendation: merge at the root, not into a subdirectory

This tree becomes the top level of the monorepo. `desktop/` and `ports/` sit beside `kernel/` and
`sys/`.

**Rehearsed 2026-12-16** in a throwaway clone (`git merge --allow-unrelated-histories`):

| Question | Result |
|---|---|
| Conflicts | Three files: `.gitignore`, `CLAUDE.md`, `README.md`. `docs/` merges without any |
| Commit IDs | All kept. The four checked (`dc057fda`, `13bb24f`, `feb26ffe`, `f3a8ba6f`) are ancestors of the result |
| Open work | `zfs-z2` merges onto the result without a conflict, as it does onto `main` today |
| Our checks | `cargo xtask policy` and `syscallgen --check` pass with `desktop/` present. No build or test was run there |
| Size | `.git` is 61 MB with both histories. The submodules' 4.3 GB are separate |

A subdirectory would be worse. Every path in our documents, scripts, server mirror and open branches
would change. The monorepo's own import method (`git filter-repo`) would also rewrite every commit
ID, and our documents, results and `exit/*` tags cite them by the hundred.

### 1.2 What has to change

| Item | Work |
|---|---|
| `CLAUDE.md` | Ours at the root, the desktop's rules in `desktop/CLAUDE.md`. Where they differ, ours is stricter on GPL code (never consulted) and should win |
| `README.md`, `LICENSE` | One README for the product. The monorepo has no licence file at its root, so ours should be confirmed to cover `desktop/` |
| `docs/` | `BUILDING.md` and `MIGRATION.md` describe the fork and go. `UPSTREAMING.md` moves to the FreeBSD fork's repository. `boards/` stays: it is our ground truth for two boards |
| `cargo xtask --remote` | Its `rsync` would copy `desktop/`, 536 MB with build output. Exclude it unless a command needs it. The desktop's own sync needs the reverse |
| Server CI | The `post-receive` hook should skip commits that touch only `desktop/` |
| Paths | `../AbyssBSD/desktop` becomes `desktop/`, in about a dozen files. `../freebsd-src` and `../chinese-wall` still resolve, as both checkouts are in `~/Projects/OS` |
| Scoria's directory | `desk/` beside `desktop/` invites mistakes. Use `scoria/` (nothing is written yet) |
| Worktrees | 15 checkouts are registered, 9 of them stale. Branches still wanted are fetched across |
| Claude's project memory | Stored by checkout path, so it has to be copied or it is lost |
| Issues, links, clones | `AbyssBSD-Rust` on GitHub becomes read-only, with a pointer. [INSTALL.md](INSTALL.md) names the new URL |

### 1.3 When

It does not have to wait for `zfs-z2`. The easiest moment is still just after that branch merges,
because its worktree is in this checkout. It should come **before** the switch to 15.2
([BASELINE-15.2.md](BASELINE-15.2.md), step B3), so that the installer, the medium and the kernel
read the release from one place. *(2026-12-18: that ordering has passed. B1 to B4 and B6 were done on
2026-12-17, and `zfs-z2` and the Z3 to Z5 work are merged. The plan now waits only on the desktop work in
flight and the pre-flight list in `MIGRATION-V2.md` §4.)*

## 2. The forks

| Piece | Used by today | Needed after the move? |
|---|---|---|
| `src/` (`freebsd-src`, `orangepi-6-plus`; 4.0 GB) | Orange Pi's and Radxa's FreeBSD; the Mac Pro's sensor and sound work; the release pipeline (the strategy drops `buildworld`) | **No.** One use remains: the Orange Pi's performance baseline is this branch at `f12c9f4ee6` |
| `kmod/drm` (`drm-kmod`, `sysfbdrm`) | The medium's GPU modules; a reference for our Radeon work (GRAPHICS.md §18) | **No.** LinuxKPI modules do not load on this kernel, and the reference only needs a commit |
| `firmware/` (`drm-kmod-firmware`, `qcom`) | The same modules, and the Radxa | **No.** FreeBSD's own `gpu-firmware-amd-kmod` packages, as FreeBSD ships them (owner, 2026-12-21): the kernel reads the image out of the package's module in `/boot/modules`, the medium carries the packages for the GPUs the kernel drives, and the installer adds those `fwget(8)` names (GRAPHICS.md §16) |
| `kmod/drm-msm` (in the tree, not a submodule) | The Radxa's display under FreeBSD | **No, and it should go first.** 264 of its files carry a licence tag naming the GPL, in a tree whose rule is never to consult GPL code |
| `ports/` | Poudriere overlay | **Partly.** Keep `x11/abyss-desktop`. Look at `libdrm` and `mesa-*` before deciding: the Orange Pi's GPU needs a `libdrm` change (RELEASE2.md §1). The rest serves LinuxKPI or Qualcomm |

**Remove the submodules, keep the repositories.** The forks stay on GitHub, archived. A tag goes on
each commit we cite: `f12c9f4ee6` in `freebsd-src` and `e90c912900` in `drm-kmod`. All three
submodule commits are already on GitHub (checked 2026-12-16), and the separate `drm-msm-kmod`
repository is documented as newer than the in-tree copy. Confirm that before deleting the copy.

**History stays as it is.** `kmod/drm-msm` would still be in old commits. Taking it out means
rewriting a published history with a forced push, and would break every commit ID for little gain.

**What is lost:** the Radxa Dragon Q8B has a working display only under the fork. It keeps running
from the fork's own repository until this kernel supports it.

## 3. The installer, and ADE as an option

ADR-0039 already makes the installer the monorepo's. Two things change:

- **ADE becomes optional.** The installer offers three choices: **ADE**, **tiling** (the Sway
  profile, later Scoria), and **no desktop**. The strategy has the first two, with ADE as the
  default.
- **The work moves here**, as the strategy's steps K.1 to K.5, with no pinning between two
  repositories. One commit gives the kernel, loader, modules, desktop and medium.

"Complete" should have a test. Proposed: on an installed machine with ADE chosen, a new user logs
in, and every pane and application either works on this kernel or says why it does not. Known gaps
from the strategy §1.4, to check again: frame timing without `mac_priority`, Wi-Fi, suspend, and
`abyss-jaild`'s devfs rules. It also lists sound, which has since landed here.

ADE stays on the medium whatever the user picks, because the graphical installer runs inside it.
So **ADE on this kernel is the risk**, and the strategy's spikes come first:

- **S1:** ADE builds and passes its tests on FreeBSD 15.x with the packaged Swift 6.4. On 15.2
  directly, since it has shipped.
- **S2:** `undertow`, the session and `abyss-install` run on this kernel in QEMU, on `gop-kms`.
- **S3:** a UFS install made by the installer's own steps boots here.

If S2 fails badly, `abyss-install` can still be driven without graphics through `installctl`.

RV64 is separate: Swift has no RV64 port, so neither ADE nor its installer can run there. RV64 in
Release 2 would install by the guide, with the tiling desktop or none.

## 4. ADE and Scoria: what to share

ADE has about 87,000 lines of Swift, working. Scoria has a design here and no code in this tree
(17,600 lines exist in the earlier Odin project). So sharing mostly means **Scoria not writing
what ADE already has**.

Swift and Rust can share a process boundary cheaply and a library only through C. The useful line is
between **services**, which do a job behind a socket, and the **desktop**, which the user sees.

| Service | ADE | Scoria's plan | Proposal |
|---|---|---|---|
| Installer | `Installer`, `abyss-install` | None (ADR-0039) | ADE's |
| Login daemon | `abyss_loginwindow`: root, PAM, sessions, "greetd's shape" | `scoria-greetd`, the same shape; `ly` for Sway | **One daemon**: ADE's, taught to start other session types. It starts only ADE's today |
| Login screen | `_loginwindow` | `scoria-greet` | ADE's for all. A Scoria look can come later |
| D-Bus bridge, portals | `dbusbridge`, `dbusportal`, `portal` | `scoria-dbus-bridge` (last step) | ADE's, with the file picker replaceable |
| Accounts and system settings | `settingsrun`, root | None named | ADE's |
| Application jails | `abyss-jaild` | Dropped by ADR-0026 | ADE's, available to both |
| Hardware facts, sound, network, power | `vents`, `fathom`, `systemfacts` | Collectors inside `scoria-bar` | ADE's service; Scoria's bar becomes a client |
| Message format | CurrentIPC (documented, with byte fixtures) | CBOR over `SOCK_SEQPACKET` | Shared services speak CurrentIPC; a small Rust codec goes in `lib/`. Scoria's internal bus can wait |
| Screen lock | `LockScreen`, a client of the standard session-lock protocol; a root daemon checks the password | `scoria-lock`, with a setuid helper | Share the daemon's password check, which removes the setuid helper. Each desktop draws its own lock |

**Keep apart:** compositor, renderer, toolkit, shell, window management, configuration and themes.
These are where the two differ on purpose: wlroots against a Vulkan-only compositor, and an Aqua
desktop against a tiling one.

**What this costs Scoria:** its plan is one package that runs on stock FreeBSD with no outside
services. Sharing means it depends on a second package, the common services, which must also run on
stock FreeBSD. ADE's run on 16-CURRENT today, and S1 tries them on 15.x.

**Language.** The services stay in Swift, as ruled on 2026-12-14. When RV64 needs one, it can be
taken from the `rust` branch, which has all of them ported at the same wire formats. That branch
uses the `libc` and `cc` crates, which ADR-0002 does not allow, so it cannot be merged as it is.

None of this blocks Release 2 except the login daemon, which decides whether the Sway profile ships
with `ly`.

## 5. Test machines without a FreeBSD partition

### 5.1 What FreeBSD does on them today

| Job | Already done without it? |
|---|---|
| Update the kernel and modules | **Yes.** `cargo xtask deploy` works from a running AbyssBSD |
| Partition and install a blank disk | **In QEMU, yes** (T2, 2026-12-16): `cargo xtask install` runs [INSTALL.md](INSTALL.md)'s steps on AbyssBSD, started from a stick. Not yet on a machine |
| **Rescue:** be what starts after a kernel that hangs or panics | **No.** This is the real gap |
| The stock side of performance runs | No (§5.4) |

**Why rescue needs work.** Our loader takes `/boot/kernel/kernel` from the first UFS partition on
its own disk. Until T3, `deploy` replaced that file, so a bad kernel was survivable only because
`BootNext` is used once, and the next reset starts another system. Now it puts the new kernel in a
directory of its own, for one boot, and replaces the old one only when told to (`--keep`).

### 5.2 Design

Use the arrangement that already works, with AbyssBSD in both roles:

- **The firmware's default entry is a known-good AbyssBSD**, the *rescue* system. It has the
  network, `sshd`, and the disk tools.
- **`BootNext` starts the system under test**, once. A hang becomes a watchdog reset, and the
  machine returns to rescue, where `deploy` puts in another kernel.

At first the rescue system is the USB stick, left plugged in. Later it is a small second root on
the disk.

| Step | Work | Size | Needs |
|---|---|---|---|
| **T1** The stick | **Built 2026-12-16**: `image --root stick` (DHCP, `sshd`, a key, its own partition labels) and `tools/stick/write.sh`; the `<arch>-stick` boot cases start it from USB in QEMU. Started on the X870E the same day, with its own address and `ssh` | S | A stick per machine |
| **T2** Install from it | **Built 2026-12-16**: `cargo xtask install --host H --disk D --serial S` runs INSTALL.md's steps on AbyssBSD over `ssh`, and the `<arch>-stick` cases boot the result. **Left:** a real machine, and a boot entry where another system stays | M | T1 |
| **T3** One-shot kernels | **Built 2026-12-16**: `loader-efi` reads FreeBSD's `/boot/nextboot.conf` and switches it off on the disk first, so `nextboot -k kernel.test` lasts one boot. The `<arch>-nextboot` cases panic in that kernel and get the normal one back, as the OptiPlex 3060 did the same day, from the stick. `cargo xtask deploy` tries a kernel that way, and did on the X870E the same day. **Left:** ZFS, which keeps this in the pool's own record | M | Nothing |
| **T4** Rescue on the disk | A second EFI partition and a small root. The loader must be told which root is its own: FreeBSD reads `rootdev` from `/efi/freebsd/loader.env` on its EFI partition, and ours would do the same | M | T3 helps |
| **T5** Evidence capture | `tools/capture` run from the stick on new hardware, kept in the stick's spare space (INSTALLER.md §4) | S | T1 |

T1 and T2 make FreeBSD unnecessary for bring-up. T3 and T4 remove the stick from daily use.

T2 is a developer's tool over `ssh`, not a second installer (ADR-0039 rules that out). Once
`abyss-install` runs here (§3), T2 should call it instead of the guide's commands.

### 5.3 Per machine

| Machine | Today | After |
|---|---|---|
| OptiPlex 3060 | FreeBSD 15.2 on its only disk | First candidate, once OpenZFS is done. Its disk controller is in RAID mode, and its network chip is an RTL8168H; the drivers for both run on it since 2026-12-16, from the USB stick (the disk was only read) |
| X870E | Second NVMe only; Fedora is the default | Rescue can replace the stock FreeBSD there. Fedora's disk and boot entry stay untouched |
| Z690-A | The build server | **FreeBSD stays:** it runs `makefs`, bhyve, and the reference side of every comparison |
| Orange Pi 6 Plus | Boots AbyssBSD from FreeBSD on the Crucial disk | The Crucial disk is not ours to change and the board is shared. The Samsung disk could hold a rescue root |
| Mac Pro 2013 | Stick only, parked | T1 is how it would start. Its watchdog does not work, so a hang needs a person |

### 5.4 Performance runs still need stock FreeBSD

ADR-0011 and ADR-0014 compare against stock FreeBSD on the same machine, so something has to boot it.
Proposed: **stock FreeBSD on a USB SSD**, plugged in for milestone runs. File-system suites use a
scratch partition kept on the internal disk, so both sides measure the same device. Between
milestones, bhyve on the build server is enough, as it is now.

## 6. Open points

1. **GPU firmware on an installed system.** Our drivers read raw files; FreeBSD's firmware packages
   hold kernel modules. We need a package of plain files, with each file's licence checked.
2. **aarch64.** The medium recipe and the installer's boot step are amd64 only.
3. **Delivery** (the strategy's K.5) is not scoped here: signed packages of our kernel, loader and
   desktop, and what happens when `pkg` or `freebsd-update` meets them.

## 7. Decisions for the owner

*2026-12-18:* rows 1 and 2 were decided on 2026-12-17 (`MIGRATION-V2.md` §1): a new repository, this tree
at its root, after the work in flight lands. Row 3's effect is how the plan treats the forks (§3: not
carried, tagged and archived), which waits for the owner's go at its step 8. Rows 4 to 8 are open, and
rows 5 to 7 name ADE, which v2 does not import.
**Closed 2026-12-18:** rows 5 to 7 are void (ADR-0041: ADE deprecated, Scoria deferred, Otorongo's own login).
Row 4 (the Radxa's repository) is moot with the forks not carried: Q8B work is best effort
([RELEASE2-BACKLOG.md](RELEASE2-BACKLOG.md) Q25, M8). Row 8 is not asked; the stock FreeBSD stick stays as it is.

| # | Question | Recommendation |
|---|---|---|
| 1 | Merge at the monorepo's root, or into a subdirectory? | The root (§1.1) |
| 2 | When? | Just after `zfs-z2` merges, and before the 15.2 switch (§1.3) |
| 3 | Remove `src`, `kmod/drm`, `firmware` and `kmod/drm-msm` from the tree, archiving the repositories? | Yes, `kmod/drm-msm` first, without rewriting history (§2) |
| 4 | Does the Radxa stay on the fork's own repository until this kernel supports it? | Yes |
| 5 | Which desktop is preselected in the installer? | ADE, with "tiling" and "none" beside it |
| 6 | Share services between ADE and Scoria as in §4, with ADE's as the owner? | Yes. It drops `scoria-greetd`, `scoria-greet` and `scoria-dbus-bridge` from Scoria's plan |
| 7 | Does the Sway profile log in through ADE's login window, instead of `ly`? | Yes, if S2 passes. `ly` is the fallback, and stays for RV64 |
| 8 | Stock FreeBSD on a USB SSD for performance runs? | Yes (§5.4) |

## 8. Order

```
now ─┬─► T1 stick ─► T2 install from it ─► T4 rescue on disk
     ├─► T3 one-shot kernels ───────────────┘
     ├─► B2 advisory audit (BASELINE-15.2.md)
     └─► ZFS and desktop work lands ─► the move (MIGRATION-V2, replaces §1) ─► forks out (§2)
                                                               └─► S1, S2, S3 ─► K.2, K.3 installer ─► login daemon
         (B3, the switch to 15.2, was done 2026-12-17, before the move)
```

T1 to T3 and B2 depend on nothing here, so they need not wait for the decisions.
