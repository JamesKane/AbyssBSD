# Scene checks: whole screens (PHASE1 §1.1 item 4, P1.17, P1.19)

## Final verdicts (2026-11-28)

All nine scenes pass `otorongo-refcheck`. Every accepted difference lies inside a tight `accepted` region of its recipe, which cites the part record whose Deviations section accepts it; the tool refuses a citation of a record that does not exist. No difference is unaccepted.

| Scene | Tool verdict | Accepted differences |
|---|---|---|
| `menu-1` | PASS | 0 |
| `power-1` | PASS (with 16 accepted) | 16 |
| `timedate-1` | PASS (with 4 accepted) | 4 |
| `display-1` | PASS (with 1 accepted) | 1 |
| `keyboard-1` | PASS (with 29 accepted) | 29 |
| `appearance-1` | PASS (with 31 accepted) | 31 |
| `aboutgui` | PASS (with 11 accepted) | 11 |
| `openfile` | PASS (with 21 accepted) | 21 |
| `font-1` | PASS (with 12 accepted) | 12 |


## Live scenes: the WindowServer's own screen (PHASE2 P2.12)

`otorongo-refcheck scene` makes these with `oto-livescene`: a headless
WindowServer and a test client in one process, the window placed at the
reference's frame, over a white desktop. The **frame and the window shadow
are compared unmasked**; the client's content and the title text (a
substitute font) are masked. Built from
`Packages/otorongo-windowserver` (`swift build --product oto-livescene`).

| Scene | Tool verdict | Accepted | Acceptances cite |
|---|---|---|---|
| `texteditor-live` | **PASS (with 18 accepted)** | 18, all inside the three lights | `live-window-state` (the modified-document dot), `gadget.minimize-active`, `gadget.zoom-active` |
| `aboutgui-live` | **PASS (with 31 accepted)** | 31, inside the lights and the grow box | `gadget.close-active`, `live-window-state` (About This Mac's grey lights and missing grow box) |

The shadow samples (beside the window, under it, the corners) are within
ΔE 1.1; the difference map is dark outside the masked content and title.
No reference shows an inactive window over a plain background, so the
inactive shadow takes the §5 route (`window-shadow-inactive.md`).
- Recipes: `scenes/<ref>.plist`. Records: `<ref>.md` (each ends with its
  deviations, every one citing the part record it inherits from).
- Run with `OTO_THEME_DIR=… otorongo-refcheck scene scenes/<ref>.plist`, on a
  neutral background (not the reference), so a missing piece shows.

## Verdicts

Recorded part deviations are now **machine-checked acceptances**. Each scene
recipe has an `accepted` list of tight rectangles, each around one element (a
knob, a cap, a corner), citing the part record whose deviations accept it. The
tool accepts a failure only when it lies wholly inside one of them, and says
PASS, "PASS (with N accepted)", or FAIL for anything unaccepted.

| Scene | Tool verdict | Accepted | Unaccepted | Differing | Acceptances cite |
|---|---|---|---|---|---|
| `menu-1` | **PASS** | 0 | 0 | 0.00 % | — |
| `power-1` | **PASS (with 16 accepted)** | 16 | 0 | 0.06 % | `slider@power-1`, `slider-limit@power-1`, `tabs` |
| `timedate-1` | **PASS (with 4 accepted)** | 4 | 0 | 0.02 % | `button-regular@shutdownwindow-1` |
| `display-1` | **PASS (with 1 accepted)** | 1 | 0 | 0.01 % | `tabs` |
| `keyboard-1` | **FAIL** | 25 | 6 | 0.04 % | `slider-graduated@keyboard-1`, `tabs` |
| `appearance-1` | **FAIL** | 27 | 4 | 0.08 % | `gadget.close-active`, `gadget.minimize-active`, `gadget.pill`, `radio-on@appearance-1`, `popup@appearance-1` |
| `aboutgui` | **PASS (with 11 accepted)** | 11 | 0 | 0.09 % | `gadget.close-active`, `button-regular@shutdownwindow-1` |
| `openfile` | **FAIL** | 21 | 1 | 0.10 % | `popup@appearance-1`, `parts-containers` (browser.arrow), `scroller-h`, `scroller-v`, `button-regular@shutdownwindow-1`, `button-disabled@openfile` |
| `font-1` | **PASS (with 12 accepted)** | 12 | 0 | 0.16 % | `popup-small-pulldown@font-1`, `scroller-v` |

Masked everywhere: the window shadow (the WindowServer draws it, Phase 2),
text runs (Noto Sans for Lucida Grande), and icons and the padlock (own
artwork). Also masked: the Mac OS X logo and wordmark (`aboutgui`); the
calendar, clock face and month/year arrows (`timedate-1`, no part yet); and,
in the S1 Preferences scenes, the traffic lights, pill and title corners.

## Unaccepted: not covered by any part record

These stay failing on purpose. Each needs a part fix, or a deviation added to
its part record, before it can be accepted.

1. **`tabpane` bottom line (`keyboard-1`, row y525–526 at x40, 140, 300,
   311).** Ours is `#959595`, Jaguar's `#a0a0a0` (11 levels). `tabs.md` only
   accepts the corner ramps and the band edge column, so this is a part fix:
   the bottom line in `containers.dl`. It shows only on keyboard-1's tall
   pane.
2. **Focus ring bottom halo (`keyboard-1`, y269 at x300, 311).** Within 3
   levels (`d1dee9` vs `d4e0ea`), but `textfield-focused@tasks-1` records no
   deviation. Either a part fix or a recorded deviation in `controls.dl` /
   that record.
3. **Radio, off, mid-row rim (`appearance-1`, row 225 at x249–250 and
   263–264).** The rim's antialiasing (`d1 b0` vs `c6 b6`). The off record
   accepts only rows 1 and 13 next to the rim, and the on record's rim
   deviation is for the selected state.
4. **Push-button bottom halo (`openfile`, column 150, y356).** One level
   (`fefefe` vs `ffffff`) under the middle of "Add to Favorites". The button
   records accept cap rims, not the bottom row.

## Recipe fixes in this pass

- `keyboard-1`: the selected tab's label mask grew one row (y94–110), because
  the substitute font's descender reached row 110. It is text, not a part
  difference.
- The open pop-up cap defect from the previous pass is now covered:
  `popup@appearance-1.md` records the cap rim thickness (controls fix round),
  and the caps are accepted in `openfile` and `appearance-1`.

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
