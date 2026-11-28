# Scenes S1: System Preferences panes

- Date: 2026-11-28
- Scope: whole-screen checks for `menu-1`, `power-1`, `timedate-1`,
  `display-1` and `keyboard-1` (PHASE1 §1.1 item 4, P1.17/P1.19;
  REFERENCE-SCREENS §2).
- Recipes: `refcheck/scenes/<ref>.plist`. Records: `refcheck/<ref>.md`.
  Run: `otorongo-refcheck scene refcheck/scenes/<ref>.plist`.
- Every recipe draws the whole window from parts on a neutral canvas, never
  over the reference, so a missing piece shows. The canvas is `#9f9f9f`, the
  colour of the window shadow next to the frame. That way the window's left
  edge has the same contrast as in the reference; on white, every row scan
  reported a false edge at x14.

## Verdicts

| Scene | Verdict | Differing | What remains |
|---|---|---|---|
| `menu-1` | **PASS** | 0.00 % | — |
| `power-1` | verified with deviations (the bar fails on part-level deviations only) | 0.41 % | the tabpane defect; tab junctions; slider knob and end caps; **the second slider's limit marker (part gap)** |
| `timedate-1` | verified with deviations | 0.89 % | the tabpane defect; tab junctions; **the time field's square bezel (part gap)**; the calendar, clock face and month/year arrows have no part (masked) |
| `display-1` | verified with deviations | 0.76 % | the tabpane defect; **the tab-pane rule colour (part gap)**; **the disabled pop-up's label is not dimmed (part defect)**; tab junctions |
| `keyboard-1` | verified with deviations | 0.80 % | the tabpane defect; **the graduated slider track (part gap)**; **no vertical rule (part gap)**; **no text selection highlight (part gap)**; tick antialiasing |

In every scene, the chrome (title bar, toolbar band, divider, body
pinstripe), the rules in `menu-1`, the buttons, checkboxes, pop-ups, list,
stepper, text field and focus ring match within the bar wherever they are not
named above.

## Masks, and why

| Mask | Why | Scenes |
|---|---|---|
| Window shadow (x<14, x>608, below the window) | The WindowServer draws window shadows (WINDOWSERVER-AND-SHELL §5, Phase 2); no part draws one | all |
| Title bar corner rings (6×6 at each top corner) | The `window.titlebar` record's ≤ 1 px corner-ring deviation | all |
| Traffic lights and pill | Procedural gel drops: geometry is exact, but the colour deviations are recorded in `gadget.*` and `gadget.pill` | all |
| Title, toolbar labels, section headers, tab labels, control labels, list items, tick labels, info text | Substitute font (Noto Sans for Lucida Grande). The text is drawn as text items at baselines read from the reference ink and judged on the overlay; every baseline lands on the reference's, and long strings are a few % narrower | all |
| Icons: toolbar, prefs grid, caution, padlock | Own artwork (Tango-derived), never compared by pixel | all |
| Calendar, clock face (with PM), month/year arrow buttons and the `^` marker | No part: these are AppKit-level views (Phase 5) | `timedate-1` |
| Selected text in the focused field | No part draws a selection highlight (part gap below) | `keyboard-1` |

## Part-level defects and gaps found (parts not edited)

1. **`tabpane` geometry (defect, seen in all four tabbed panes).** The pane is
   symmetric in Jaguar: the inset ramp's `#b4b4b4` column sits at x+4 on the
   left and right−4 on the right. The part draws the right ramp 1 px inside
   (right−5), its bottom rim 1 px high with paler shadow rows, and the top
   band's right end 1 px low. The tabs record's "rim shadow 1 px strong"
   understated it. Recipes keep the measured geometry and do not compensate.
2. **`popup` disabled label (defect).** The label is drawn black. Jaguar dims
   it (`display-1` "85 Hertz" has no ink darker than 110). The part record
   masked its text, so this wasn't visible there.
3. **`rule` (gap).** The separator inside a tab pane is darker (`#949494`,
   `display-1` y221; `#878787`–`#949494`, `keyboard-1` x311) than the
   window-body rule `#b3b3b3`. A vertical rule isn't drawn at all (the part is
   horizontal only).
4. **`slider` variants (gap).** The short Keyboard sliders have a graduated
   7-row track (`53 73 93 a8 b6 c3 ca`). The second Energy Saver slider greys
   its track beyond a limit (x221–492). Only Energy Saver's plain track is
   drawn. Tick count: the ticks spread evenly over the track (22.17 px apart
   in `keyboard-1`), so a tick count would serve better than a spacing.
5. **`textfield` variants (gap).** The time field's square bezel (2 px
   `#555555` top and left, `timedate-1`); the selected-text highlight
   (`#bfd8fa`, `keyboard-1`).

## Measured geometry (image pixels, top-left origin)

- Window (all): x14, width 595; body height `menu-1` 473, `power-1` 437,
  `timedate-1` 507, `display-1` 411, `keyboard-1` 545. Title bar 23 rows;
  lights at (22/44/66, 3), 15×15; pill (580,6,20,10); toolbar band
  (14,23,595,56) with the divider at x85.
- `menu-1`: rules at y175, 271 and 367, x29–593.
- Tabs and panes:

  | Scene | Tab row | Pane rect |
  |---|---|---|
  | `power-1` | y92 | (29,115,567,276) |
  | `timedate-1` | y86 | (34,109,552,340) |
  | `display-1` | y94 | (33,117,557,278) |
  | `keyboard-1` | y91 | (29,114,567,414) |

  A pane starts at the tab top plus 23. Tab x and width come from the dark
  rim columns at mid-tab.
- Buttons: the rect is the mid-row extent minus 2 px each side; the body is
  21 px plus 2 shadow rows.
- Pop-ups: the rect is the mid-row extent plus 1 px, 181 wide in
  `display-1`.
- Checkbox crops start 2 px above the box's top rim.
- Text field: the rect starts at the dark rim; the focus ring is 3 px
  outside it.
- Sliders: the crop starts 4 px above the track's top rim. The value comes
  from the knob centre = x + 8.5 + value × (w − 17).
