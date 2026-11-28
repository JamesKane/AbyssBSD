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
| `checkbox` | on | power-1 64,222,18,18 | deviations: one 1-px anti-aliasing gap in the check mark | [checkbox-on@power-1.md](checkbox-on@power-1.md) |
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
