# Scene checks: whole screens (PHASE1 §1.1 item 4, P1.17, P1.19)

- Date: 2026-11-28, after the fix round (commit ff52b4e).
- Recipes: `scenes/<ref>.plist`. Records: `<ref>.md` (each ends with its
  deviations, every one citing the part record it inherits from).
- Run with `OTO_THEME_DIR=… otorongo-refcheck scene scenes/<ref>.plist`, on a
  neutral background (not the reference), so a missing piece shows.

## Verdicts

The tool says PASS only with zero failures. A scene whose every remaining
failure is a recorded part deviation counts as done under REFERENCE-SCREENS §2
step 5 ("fixed, or written down as deliberate"). That is the second column.

| Scene | Tool | Status | Differing | Masks (beyond window shadow, text, icons) | Deviations (part records) |
|---|---|---|---|---|---|
| `menu-1` | PASS | **verified** | 0.00 % | traffic lights, pill, title corners | none beyond masks |
| `power-1` | FAIL | **verified with deviations** | 0.06 % | traffic lights, pill, title corners | slider knobs and end caps (`slider@power-1`, `slider-limit@power-1`); tab pane corner (`tabs`) |
| `timedate-1` | FAIL | **verified with deviations** | 0.02 % | lights, pill, corners; calendar, clock face, month/year arrows (no part: AppKit views, Phase 5) | Revert button cap rim (`button-regular@shutdownwindow-1`) |
| `display-1` | FAIL | **verified with deviations** | 0.01 % | lights, pill, corners | tab pane bottom shadow within 2–7 levels (`tabs`) |
| `keyboard-1` | FAIL | **verified with deviations** | 0.05 % | lights, pill, corners | graduated sliders' knobs, end caps and ticks (`slider-graduated@keyboard-1`, `slider@power-1`); tab pane bottom and corner (`tabs`); focus ring within 3 levels (`textfield-focused@tasks-1`) |
| `appearance-1` | FAIL | **verified with deviations + 1 open** | 0.08 % | — | lights' gel shading (`gadget.*-active`, `gadget.zoom-disabled`); pill caps (`gadget.pill`); radios (`radio-on@appearance-1`, `radio-off@appearance-1`); **open**: pop-up rim and arrow-cap end within 1–10 levels |
| `aboutgui` | FAIL | **verified with deviations** | 0.09 % | the Mac OS X logo and wordmark (Apple artwork; Otorongo shows its own mark) | lights' gel shading (`gadget.close-active`, `gadget.zoom-disabled`); More Info cap rim (`button-regular@shutdownwindow-1`) |
| `openfile` | FAIL | **verified with deviations + 1 open** | 0.10 % | browser column contents (text and icons) | browser arrow 7 vs 9 rows (`browser`, parts-containers); horizontal scroller socket and thumb caps (`scroller-h`); button cap rims, disabled cap (`button-regular@shutdownwindow-1`, `button-disabled@openfile`); **open**: pop-up end caps |
| `font-1` | FAIL | **verified with deviations** | 0.16 % | list contents | pull-down arrow (`popup-small-pulldown@font-1`); scroller thumb caps (`scroller-v`); utility lights' outer antialiasing (`part-utility-lights`) |

Masked everywhere: the window shadow (the WindowServer draws it, Phase 2),
text runs (Noto Sans for Lucida Grande; baselines placed from the reference
and checked on the overlay), and icons and the padlock (own artwork). The
Preferences scenes from S1 also mask the traffic lights, pill and title-bar
corners, which carry recorded part deviations. The S2 scenes leave them
unmasked and list them instead.

## Open defects (not covered by any part record)

1. **Pop-up end caps.** In `openfile` (column 150, y45–62; row 52 at x376),
   Jaguar's rounded left cap carries a dark rim one column in from the edge
   (`9d 8d … a6 9b`). Ours is flatter there (`d5 a7 … b2 b1`), and the arrow
   cap's right end differs likewise. `appearance-1` shows the same thing more
   faintly (rows 345 and 420, within 1–10 levels). `popup@appearance-1.md`
   records no cap deviation. This is a `controls.dl` fix (pop-up cap
   curvature and rim), not a recipe one.

## Changes in this pass

- Recipes use the fix round's parts: `rule.separator` (display-1; appearance-1
  ×3), `rule.separator.vertical` (keyboard-1), `gadget.utility.*` and
  `window.grip` (font-1, now unmasked), `window.grip` and `pinstripe.panel`
  (openfile, grip unmasked).
- `appearance-1`'s zoom light was drawn enabled; the reference's is disabled
  (grey). Fixed in the recipe.
- Traffic-light rects already followed the 15×15 box convention
  (parts-chrome.md); the part's new 13×14 drop sits inside it, and its
  outline matches pixel for pixel (aboutgui column 30: rim rows 4 and 17 in
  both).
- `scenes-S1.md` and `scenes-S2.md` now point here.
