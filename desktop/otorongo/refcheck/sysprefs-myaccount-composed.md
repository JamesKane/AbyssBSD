<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: System Preferences, My Account

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/MyAccountPane.swift` (PHASE6 S2), pane id `myAccount`

## Sources looked for

The gallery has no picture of My Account. The login window (`login-1` to `login-3`) shows the account picture as a framed square beside the name; that informs the picture only, and the login window is not built here. §5's first two steps (a second Jaguar source; captures from 10.2 itself) are **not done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| Picture | the theme's `icon.myAccount` at 48 px, top left | the toolbar and Show All icon set |
| Name, Short Name | right-aligned captions and bezeled fields (`textfield` part), read-only | [text field](textfield@font-1.md) |
| Rule | an etched separator | [sysprefs-general.md](sysprefs-general.md) |
| Change Password... | a push button | [sysprefs-general.md](sysprefs-general.md) controls |
| Notes | 11 px labels | General's captions |

The window, toolbar, controls and type are the verified parts ([sysprefs-general.md](sysprefs-general.md), [sysprefs-showall.md](sysprefs-showall.md)); the layout is a choice.

## Deviations

- **Changing the password is not built.** The button shows "Changing the password is not built yet. Nothing was changed." No password is asked for, read or sent.
- The picture cannot be changed; the name and short name are read from the account database (the calling user) and cannot be edited.
- Jaguar's pane has Password, Picture and Security tabs; this one has no tabs.

Checked by tests (`MyAccountPane`'s suite under `SystemPreferencesPanesTests`) and by looking at the render, not by pixels against a reference.
