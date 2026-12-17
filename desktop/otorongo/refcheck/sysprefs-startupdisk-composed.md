<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Startup Disk

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/StartupDiskPane.swift` (PHASE6 S2), pane id `startupDisk`

## Sources looked for

The gallery has no Startup Disk pane. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| List | a bezeled scroll view with a table: System, Folder | Activity Monitor's table |
| Restart... | a push button, dimmed | push button |
| Notes | 11 px labels | General |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- The system folders found are `/` and any `/Volumes/*` holding a `System` folder; the choice is kept in the defaults (`OtoStartupDisk`). **Restarting from another system is not built**; the pane says so.
- Jaguar's icons for the systems and the "You have selected..." line are absent.

Checked by tests (`StartupDiskPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
