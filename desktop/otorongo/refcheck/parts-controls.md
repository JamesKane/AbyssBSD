# Parts: controls (PHASE1 P1.14/P1.18/P1.19, group G2)

- Date: 2026-11-28
- Lists: `Themes/Aqua/parts/controls.dl`. Tokens: `Themes/Aqua/tokens/controls.plist`
  (colours `ctl.*`; parameters `popup` = 1, `pulldown` = 0). Goldens:
  `Packages/otorongo-appearance/Tests/AppearanceTests/Goldens/controls.plist`
  (25 renders; the whole GoldenTests suite runs in about 0.2 s).
- Measurements: [metrics-controls.md](metrics-controls.md).

## Method

`refcheck part` draws the part over the reference crop. A translucent part
(a shadow, a disabled control) therefore lands on top of the reference's own
copy of those pixels, so translucency counts twice and the check misreads. Each
control was instead:

1. rendered as a scene over black and over white;
2. given its alpha back by solving the two renders against each other;
3. composited over a clean background taken from a plain reference column at
   the same rows, so the pinstripe phase matches;
4. compared with the crop.

Each record's "Method" line names the background column. Label text is masked:
Noto Sans stands in for Lucida Grande, so text is judged by where its ink box
sits, not by its glyphs.

**Statuses:**
- **pass**: passes the bar in refcheck/TOLERANCES.md.
- **deviations**: the check fails on lines that are listed in the record (PHASE1 §10, two passes per part at most).
- **no reference**: the state is not in the gallery set (REFERENCE-SCREENS §5). It is drawn from the measured states and not verified.

| Part | State / size | Reference, crop (x,y,w,h) | Status | Record |
|---|---|---|---|---|
| `button` | normal, regular | power-1 444,311,120,23 ("Screen Effects…") | pass | [button-regular@power-1.md](button-regular@power-1.md) |
| `button` | normal, regular | shutdownwindow-1 248,115,93,23 ("Cancel") | pass | [button-regular@shutdownwindow-1.md](button-regular@shutdownwindow-1.md) |
| `button` | disabled | openfile 366,333,74,23 ("Open") | pass | [button-disabled@openfile.md](button-disabled@openfile.md) |
| `button` | pressed | none | no reference: a blue gel placeholder (`#9fb8d8` to `#dfe9f6`) | — |
| `button.default` | default (one frame of the pulse) | shutdownwindow-1 353,115,94,23 ("Shut Down") | pass | [button-default@shutdownwindow-1.md](button-default@shutdownwindow-1.md) |
| `checkbox` | off | display-1 276,301,18,18 | pass | [checkbox-off@display-1.md](checkbox-off@display-1.md) |
| `checkbox` | on | power-1 64,222,18,18; display-1 276,238,18,18 | pass (the check mark refitted as Jaguar's glyph, 2026-11-28) | [checkbox-on@power-1.md](checkbox-on@power-1.md), [checkbox-on@display-1.md](checkbox-on@display-1.md) |
| `checkbox` | mixed, disabled | none | no reference (mixed draws the blue box with an 8×2 bar; disabled adds a 50 % white veil) | — |
| `radio` | off | appearance-1 247,217,18,17 | pass | [radio-off@appearance-1.md](radio-off@appearance-1.md) |
| `radio` | on | appearance-1 247,238,18,17 | deviations: the rim and dot anti-aliasing pair 1–3 px off on the mid row; every colour sample passes | [radio-on@appearance-1.md](radio-on@appearance-1.md) |
| `radio` | disabled | none | no reference (veil) | — |
| `popup` | normal, regular | appearance-1 248,95,138,23 | pass | [popup@appearance-1.md](popup@appearance-1.md) |
| `popup` | disabled, regular | display-1 369,182,181,23 | pass | [popup-disabled@display-1.md](popup-disabled@display-1.md) |
| `popup.small` | pull-down (`pulldown=1,popup=0`) | font-1 94,194,125,20 ("Extras…") | pass | [popup-small-pulldown@font-1.md](popup-small-pulldown@font-1.md) |
| `popup.small` | pop-up (the up/down pair) | none | no reference | — |
| `textfield` | normal | font-1 259,48,45,23 | pass | [textfield@font-1.md](textfield@font-1.md) |
| `textfield` + `focusring` | focused (with the caret) | tasks-1 70,32,181,28 (the field at 73,35,175,22) | pass | [textfield-focused@tasks-1.md](textfield-focused@tasks-1.md) |
| `slider` | normal, with ticks | power-1 147,168,347,25 (`value=0.2,ticks=1,tickSpacing=22`) | deviations: the knob shadow (ΔE 3.3 beside the knob), the track end-cap highlights, the 1-px apex of the tip | [slider@power-1.md](slider@power-1.md) |
| `slider` | disabled; without ticks | none | no reference (veil; with `ticks=0` the tick rect has no height) | — |
| `stepper` | normal, regular | timedate-1 464,154,15,24 | pass (the arrow glyphs are vector, not Jaguar's hinted bitmaps; recorded) | [stepper@timedate-1.md](stepper@timedate-1.md) |
| `stepper` | pressed, disabled | none | no reference (a 15 % black wash, a veil) | — |
| `disclosure` | closed (pointing right) | tasks-1 34,411,11,11 ("More Info") | pass (pixel art) | [disclosure@tasks-1.md](disclosure@tasks-1.md) |
| `disclosure` | on (open, pointing down) | none | no reference: the closed glyph transposed | — |
| `searchfield` | normal | filemanager-2 487,34,120,20 (the Finder toolbar) | pass (no magnifier in 10.2; the rim is thinner on the upper curves; recorded) | [searchfield@filemanager-2.md](searchfield@filemanager-2.md) |
| `focusring` | — | checked within the focused text field | pass | [textfield-focused@tasks-1.md](textfield-focused@tasks-1.md) |
| help button | — | not seen in the gallery set | not drawn | — |

Totals: 17 records, with 14 passing and 3 recorded with deviations. 12 states have no reference.

## Sizes

- **Regular:** every part above.
- **Small:** only `popup.small`, checked against font-1's "Extras…" pull-down. That was the only small control found in the panes searched (font-1, the prefs panes the records use). For small button, checkbox, radio, slider, stepper and text field the status is "small: no reference". Those parts draw at regular size. A `.small` list is only used when the theme has one.
- **Mini:** no reference (mini controls arrived after 10.2).

## Notes for whoever extends this

- **Disabled states.** Draw lists have no group alpha. Disabled controls therefore halve each paint's alpha (Jaguar's disabled bitmaps measure 0.49–0.52 of the enabled ones) and clip the shadow to outside the body. The other route is a white veil, which is only used where there is no reference.
- **Slider ticks.** There are no loops, so the tick row is a `stripes` paint clipped to a rect whose height is `5*$ticks`. A state such as `when ticks` is not allowed: an unknown state name makes the whole theme fail to load.
- **Translucent parts.** Check them with the clean-background method above, not with plain `refcheck part`.

## Fix round after the scene checks (F2, 2026-11-28)

The whole-screen scenes (scenes-S1.md, scenes-S2.md) found these defects; each
is fixed or recorded. Records: the `refcheck/<name>.md` files named below.

| Defect | Change | Evidence |
|---|---|---|
| `popup` disabled label drawn black | Black label only `unless disabled`; disabled label `ctl.popupTextDisabled` #999999 (display-1 "85 Hertz": darkest ink exactly #999999) | display-1 scene 0.76 % → 0.07 % differing |
| Disabled `button` label | `ctl.buttonTextDisabled` opaque #7f7f7f (openfile "Open": darkest ink #7f7f7f) | button-disabled@openfile PASS |
| Disabled `button` ends lighter than openfile's | **Recorded.** Jaguar dims the whole button by 0.49–0.52, as we do; the residual is the enabled cap rim's curvature (the recorded CAP deviation). Rim radius 9 and 9.5 were tried: both fit openfile's top curve better but fail power-1's bottom curve ((4,17) ΔE 12.7 / 4.8), so radius 10 stays | button-*@* all PASS at r 10 |
| Push button side halo missing | A soft vertical band one column outside each side of the frame, peak 3.6 % at mid-height over frame rows 5–16, on `button` (half when disabled) and `button.default` (aboutgui x106/x208, power-1 x443, shutdownwindow-1 x352) | aboutgui x106 now within 1–2 levels |
| `slider`: no graduated track | `$graduated 1` + `$limit` (frame px) lighten the track row by row (53 73 93 a8 b6 c3 ca) from `$limit` to the end, end caps (4 px) plain | slider-graduated@keyboard-1, slider-limit@power-1 (FAIL with the recorded knob/end-cap deviations); keyboard-1 scene 0.80 % → 0.11 %, power-1 0.41 % → 0.12 % |
| `slider`: ticks by spacing only | `$tickCount N` spreads N ticks over the knob's travel (`$tickSpacing` still works). **Recorded:** Jaguar floors each tick to a whole pixel (keyboard-1: 8 30 52 75 97 119 142); a stripes paint at a fractional period antialiases them. Needs a tick op or `floor()` in draw lists (engine) | slider-graduated@keyboard-1 |
| `textfield`: no square bezel | New `textfield.square`: 2 px #555555 top/left, #aaaaaa inside right/bottom, white outside (timedate-1 time field, 80×22) | textfield-square@timedate-1 PASS; timedate-1 scene 0.89 % → 0.10 % |
| No text selection highlight | New `textfield.selection`, flat #bfd8fa (keyboard-1, 162×17 at 229,248) | textfield-selection@keyboard-1 PASS |
| `focusring` differs in openfile | New `focusring.outside`: three outer rows + the rim, stronger (alpha 0.36/0.59/0.82, rim 0.89), inner row untinted (openfile y295–298, y319–322). `focusring` (tasks-1, keyboard-1: inner row tinted) unchanged | openfile ring rows within 1–2 levels |

Recipe edits (refcheck/scenes): keyboard-1 sliders → width 151 (the track
runs to frame x149), `tickCount=7, graduated=1, limit=0` instead of
`tickSpacing`; its field → `textfield` (no label) + `textfield.selection` +
the label as a text item, mask narrowed to the glyph rows (228,250,167,15);
power-1's second slider → `graduated=1, limit=74.5`; timedate-1's time
field → `textfield.square` (80×22); openfile's ring → `focusring.outside`.

New goldens: focusring-outside, textfield-square, textfield-selection,
slider-graduated, slider-limit (Goldens/controls.plist, 30 renders).

## Closing items (F2, after cbf6c61)

| Item | Change | Result |
|---|---|---|
| Pop-up end caps (the last open defect) | The grey side rim's shading is now measured from openfile column 150 (stops 0 #8b 0.25 #a7 0.4 #b8 0.5 #bd 0.6 #c3 0.7 #cb 0.8 #bb 0.93 #90 1 #4e). Radii 3–5, rim widths 1–1.8, a whole-rim and a corner-only thicker rim were scored on both references (sum of channel differences over the left cap): the best, a corner-only 1.4 px rim, was 9 % better but broke popup@appearance-1's row-3 edge check, so only the measured shading is kept (6 % better). **Recorded:** Jaguar's cap rim is ~1.5–2 px thick around the curves, ours 1 px; the arrow cap's right end likewise | popup@appearance-1, popup-disabled@display-1, popup-small-pulldown@font-1 PASS; openfile 0.12 → 0.10 %, appearance-1 0.09 → 0.08 % differing. "Open defect" entries removed from openfile.md, appearance-1.md and scenes.md |
| Slider ticks by count | `$tickCount` ticks are now separate 1-px rects at `floor(8 + i·(w−17)/(N−1))` (up to 12; a tick past the count has zero width); `$tickSpacing` keeps the stripes paint | keyboard-1's ticks land exactly at 8 30 52 75 97 119 142; the tick deviation is removed from slider-graduated@keyboard-1.md and keyboard-1.md; keyboard-1 scene 0.11 → 0.04 % |

Goldens regenerated: popup, slider-graduated.

## Follow-up items from the final scene pass (F2, after f05de9e)

| Difference | Change | Result |
|---|---|---|
| Focus ring bottom halo (keyboard-1 row 269 x300/x311) | The outermost bottom row is a touch stronger than the top: alpha 0.28 against 0.24. keyboard-1 row 269 (#d1dee9 over #f1f1f1) and tasks-1 row 59 (#c9d6e1 over #e6e6e6) agree, so it is drawn (an extra 0.053 over the straight part of the bottom row) | keyboard-1 row 269 #cfdee9 against #d1dee9, no longer an edge; textfield-focused@tasks-1 PASS |
| Unselected radio rim, middle row (appearance-1 row 225 x249–250, x263–264) | **Recorded** in radio-off@appearance-1: Jaguar's rim covers frame x2/x15 almost fully (#b0/#ac) with lighter halo columns; ours, a 1-px stroke on an r 7 circle, splits it over two columns (6–11 levels). Same limit as radio-on. A 13×14 ellipse rim (radio-on's) put the rim on the right columns there but broke the crop's row-7 edges (2.61 % against 0.33 %), so the circle stays. appearance-1's unselected radios gain accept regions citing that record | radio-off@appearance-1 PASS (0.33 %); appearance-1 PASS with 31 accepted |
| Push-button bottom row (openfile column 150 y356) | Jaguar's shadow has a third, faint row (1 level) under the middle of the button, inset 9 px at each end, and its second row is a level darker there too: openfile y355–356 x47–172, power-1 y333–334, shutdownwindow-1 y138 from x257. Added to `button` (not when disabled) and `button.default` | openfile column 150 matches at y355–356; all four button records PASS; openfile PASS with 21 accepted |

Goldens regenerated: focusring, button, button-pressed, button-default (the darker second shadow row falls inside their 23-px canvases; the third row falls below them).
