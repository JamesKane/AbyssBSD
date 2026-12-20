<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Profiler, composed

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-20
- Backlog: D42 (System Profiler half), started from About This Computer's More Info…

## Sources looked for

The gallery's 97 `macosx102` images have no Apple System Profiler window (SURVEY-NOTES.md lists none). §5's first
two steps (a second Jaguar source; captures from 10.2 itself) are **not done**; the window stands at step 3 until a
source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| The window | titled "System Profiler", closable, miniaturizable, resizable; 560 × 460 of content | a choice |
| The tabs | "System Profile" and "Devices and Volumes", as Apple System Profiler's first two | `NSTabView`, verified in Phase 5 (Activity Monitor's tabs, `tasks-2`) |
| Each tab | an outline with two columns, Item (190) and Value (330), in a bezelled scroll view, the top level open | `NSOutlineView` and `NSScrollView`, verified parts (the Finder's list view, `filemanager-3`/`-4`) |
| Before the facts come | each tab shows one row, "Gathering information…" | a choice |
| Menus | the application menu, File (Close), Edit (Copy), Commands (Refresh), Window | Jaguar's usual menus; Commands is where Apple System Profiler keeps Refresh (from memory, **unverified**) |

The picture was compared by eye: `oto-profilerscene Tests/SystemProfilerCoreTests/Fixtures profile|devices OUT.png`
draws both tabs with the Orange Pi 6 Plus's recorded facts.

## What it shows

System Profile: Hardware Overview (maker, model and firmware from SMBIOS through the kernel environment; processor,
count, speed, memory, architecture from sysctl), Software Overview (system, kernel, kernel configuration, computer
name, time since boot), Network Overview (each interface, up or down, with its hardware and IP addresses).

Devices and Volumes: the device tree (`devinfo`), PCI devices (`pciconf -lv`: driver, maker and device, class, IDs,
address), disks with their partitions and labels (`kern.geom.conftxt`), mounted volumes with their size and free space.

A fact the system doesn't give is left out, never shown blank or as zero.

## Deviations (deliberate, or not yet done)

- Apple System Profiler's other tabs (Frameworks, Extensions, Applications, Logs) are not there yet (D42)
- no USB tree of its own: `usbconfig` needs root; USB devices are in the device tree under their controller
- no disk model or serial: they need the disk opened, which needs root
- the application's icon is the generic one: no bundle in the install carries an icon file yet (the theme's
  `dock.icon.systemprofiler`, Tango's computer, is not wired to bundles)
- no Save or Print of the report; Copy gives the selected rows (or the whole tab) as indented text
