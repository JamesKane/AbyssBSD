<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: Terminal Preferences

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/TerminalCore/TerminalPreferencesWindow.swift`,
  `TerminalPreferences.swift` (PHASE5 carry-over, PHASE6 S5)

## Sources looked for

No reference of Terminal's Preferences exists in `~/.cache/otorongo/reference/macosx102/` (only
`commandprompt`). §5's first two steps are **not done**.

## What is composed

A titled window, "Terminal Preferences", 440×300, opened by "Preferences…" (⌘,) in the Terminal menu.
Radios, a text field, a pop-up and number fields, all PASS parts. Every change is written to the defaults
at once.

| Setting | Control | Key |
|---|---|---|
| On startup: Open a shell window / Execute this command: | two radios, a field | `OtoTerminalStartup`, `OtoTerminalStartupCommand` |
| When the shell exits | pop-up: Don't close / Close / Close if exited cleanly | `OtoTerminalExitBehavior` |
| New windows: columns, rows | two fields, clamped 20–300, 4–120 | `OtoTerminalColumns`, `OtoTerminalRows` |
| Scrollback lines | a field, clamped 0–1 000 000 | `OtoTerminalScrollbackLines` |

The startup command is split at blanks (no quoting); an empty one runs the shell. The new settings
apply to windows opened afterwards.

## Deviations

- Jaguar's Preferences had a window-group choice (saved `.term` files); it is **omitted**, not dimmed:
  no `.term` file format is built.
- Jaguar's exit choices lived in each window's settings; here they are global.
- Font, colours and cursor settings are **omitted**: the view cannot change them (see the inspector's record).
- The layout is ours; Jaguar's is not verified.

Checked by `Tests/TerminalCoreTests/InspectorTests.swift`, not by pixels.
