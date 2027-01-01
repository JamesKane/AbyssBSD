# AbyssBSD documentation

These documents describe what is built and what is designed to be built. They are written in the present tense and
carry no history: git has it.

## Rules for documents

- Each starts with a `Status:` line: `built`, `partly built`, `designed, not built` or `reference`.
- Sections are numbered, because source code cites them as `docs/<dir>/<file>.md §N`. Do not renumber; add at the end
  or as a subsection.
- When the code changes, change the description. Do not append progress notes, dated sections or reviews.
- A difference from FreeBSD goes in [deviations](overview/deviations.md). An open item goes in the document it belongs
  to or in the [roadmap](overview/roadmap.md).

## Start here

| Document | Contents |
|---|---|
| [overview/vision.md](overview/vision.md) | Goals, non-goals, scope |
| [overview/architecture.md](overview/architecture.md) | Kernel structure, crate layout, boot, subsystem map |
| [overview/roadmap.md](overview/roadmap.md) | What is built, what is next, open items, phase and milestone names |
| [overview/compatibility.md](overview/compatibility.md) | The FreeBSD userland contract |
| [overview/deviations.md](overview/deviations.md) | Where we differ from FreeBSD |
| [overview/desktop-open-items.md](overview/desktop-open-items.md) | Open desktop items not tracked in `desktop/otorongo/docs/` |

## Working on the tree

| Document | Contents |
|---|---|
| [dev/engineering.md](dev/engineering.md) | Language, dependencies, types, `unsafe`, concurrency, licensing |
| [dev/build-and-test.md](dev/build-and-test.md) | Environments, `cargo xtask`, test tiers, debugging |
| [dev/performance.md](dev/performance.md) | The 2% bound, method, suites, current results |
| [dev/unsafe-review.md](dev/unsafe-review.md) | The invariants each file's `unsafe` code relies on |

## Subsystems

| Area | Documents |
|---|---|
| Kernel | [architecture contracts](kernel/isa-seam.md), [processes](kernel/processes.md), [the process core as a crate](designs/process-core.md), [FreeBSD's formats at the kernel's edge](designs/kernel-edge.md), [memory](kernel/memory.md), [hardening](kernel/hardening.md), [dumps](kernel/dumps.md) |
| Drivers | [model](drivers/model.md), [writing drivers](drivers/writing-drivers.md), [layout and modules](drivers/modules.md), [IOMMU](drivers/iommu.md) |
| Storage | [VFS](storage/vfs.md), [ZFS](storage/zfs.md), [ZFS-Lite](storage/zfs-lite.md) (designed), [FUSE](storage/fusefs.md) |
| Network | [stack](net/networking.md), [interfaces on interfaces](net/interfaces.md), [pf](net/pf.md) |
| Devices | [USB, input, terminals](devices/usb-input-vt.md), [audio](devices/audio.md), [video codecs](devices/video-codecs.md) |
| Graphics | [overview](graphics/overview.md), [Sky1 display](graphics/sky1-display.md), [panthor](graphics/panthor.md), [Radeon](graphics/radeon.md), [Southern Islands](graphics/southern-islands.md), [Intel UHD 630](graphics/intel-uhd630.md) |
| System | [installing](system/installing.md), [loader and installer](system/installer.md), [packaged base system](designs/pkgbase.md), [the Sway desktop](designs/sway.md), [Swift](system/swift.md) |

The desktop, Otorongo, is a separate project (a git submodule at `desktop/otorongo/`), documented in its own `docs/`.

## Designed, not built

[bhyve](designs/bhyve.md), [Linuxulator](designs/linuxulator.md), [macOS applications](designs/darwin.md),
[Windows games](designs/windows-games.md), [reference manuals](designs/manuals.md),
[boot splash](system/boot-splash.md), [Scoria desktop](designs/desktop-scoria.md) (deferred).

## Hardware

| Document | Contents |
|---|---|
| [hardware/supported.md](hardware/supported.md) | What has been seen working |
| [hardware/platforms.md](hardware/platforms.md) | Requirements, reference machines, driver matrix, per-machine profiles |
| [hardware/macpro.md](hardware/macpro.md) | Mac Pro 2013 |
| [hardware/orangepi-6-plus/](hardware/orangepi-6-plus/README.md) | Board ground truth |
| [hardware/radxa-dragon-q8b/](hardware/radxa-dragon-q8b/README.md) | Board ground truth, with captured dumps |
