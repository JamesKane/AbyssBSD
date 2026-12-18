<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, Accounts

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/AccountsPane.swift` (PHASE6 S2), pane id `accounts`

## Sources looked for

The gallery has no Accounts pane. `login-1` shows the user list as a name beside a picture; not used for layout. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| User list | a bezeled scroll view with a table, one column "Users" (the header cell is the table part's) | Activity Monitor's table |
| Details | right-aligned captions with read-only bezeled fields: Name, Short Name, User ID, Home, Shell, Kind | text field part |
| Buttons | New User..., Delete User, dimmed | push button, disabled state |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- The list shows the current user only. Creating, changing and removing accounts are **not built**; the buttons are dimmed and the pane says so.
- Jaguar's tabs (Password, Picture, Security, Limitations) are absent. "Kind" is Administrator when the user is root or in `wheel`, else Standard.

Checked by tests (`AccountsPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
