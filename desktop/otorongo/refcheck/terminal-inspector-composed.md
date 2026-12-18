<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: Terminal's inspector (Show Info)

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/TerminalCore/TerminalInspector.swift`,
  `TerminalInspectorModel.swift`, `TerminalWindowExtras.swift` (PHASE5 carry-over, PHASE6 S5)

## Sources looked for

`ls ~/.cache/otorongo/reference/macosx102/ | grep -i term` finds only `commandprompt` (the window,
checked by `terminal@commandprompt`). No picture of the inspector exists. §5's first two steps
(a second Jaguar source; a capture from 10.2) are **not done**.

## What is composed

| Part | As composed | From |
|---|---|---|
| The panel | a titled utility `NSPanel`, "Terminal Inspector", 360×300, floating, closable | Jaguar's inspector was a panel with a pop-up choosing the pane; sizes are ours |
| The pane chooser | a pop-up: Shell, Processes, Emulation, Buffer, Display, Color, Window | Jaguar's pane list (from memory of the application; not checked against a picture) |
| Rows | right-aligned 11 pt label, left-aligned value | System font small, as other inspector-like panels here |
| Fields, buttons | `NSTextField`, push `NSButton`, `NSPopUpButton` | PASS parts ([controls.md](controls.md)) |
| What is not built | the label and value in the disabled text colour | the disabled control colour of the parts |

## What each pane does

- **Shell**: the program, its arguments, directory, tty and state (running, or how it ended). Read only.
- **Processes**: the shell's process ID. "Foreground programs" and "Ask before closing" are dimmed: the
  session does not look at the tty's foreground group.
- **Emulation**: `TERM`, the title a program set, the bell count, alternate screen, wrap, origin,
  application cursor keys, bracketed paste. Read only. Double-width characters and mouse reporting are
  dimmed (the engine has neither).
- **Buffer**: lines kept (editable: Enter applies, and a smaller number drops history at once), lines
  held, Clear Buffer.
- **Display**: font, size, cell, cursor shown or hidden by the program. Read only; choosing a font,
  cursor shape and blink are dimmed (the view's font is fixed, 10-point Monaco; the cursor is a block).
- **Color**: black on white and the palette, read only; changing colours and transparency dimmed.
- **Window**: columns and rows, editable; Set Size (or Enter) resizes the window by whole cells.

## Deviations

- Jaguar's Window pane also set the title, the "Active/Inactive" colours and the window's transparency;
  none is built, and the pane does not list them.
- The inspector follows the front Terminal window (it refreshes when one becomes main or resizes), not
  every change a program makes; reopening Show Info or switching pane refreshes it.
- "Show Info" is in the Window menu with ⌘I; its place in Jaguar's menus is not verified.

Checked by `Tests/TerminalCoreTests/InspectorTests.swift` (actions sent through `NSApp.sendAction`), not by pixels.
