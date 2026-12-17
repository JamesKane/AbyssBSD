<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Login Items

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/LoginItemsPane.swift` (PHASE6 S2), pane id `loginItems`

## Sources looked for

The gallery has no Login Items pane. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| List | a bezeled scroll view with a table: Item, Path | Activity Monitor's table |
| Add..., Remove | push buttons; Remove is dimmed with no selection | push button |
| Add | the existing `NSOpenPanel` (Jaguar's open panel, `openfile`) | [openfile](openfile.md) |
| Notes | 11 px labels | General |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- Jaguar's list has a "Hide" check column and an icon beside each item; neither is built (the store keeps paths only).
- Items are kept in the defaults as an array of paths (`OtoLoginItems`); the session does not read it yet.

Checked by tests (`LoginItemsPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
