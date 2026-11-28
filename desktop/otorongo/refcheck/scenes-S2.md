# Scene checks S2: appearance-1, aboutgui, openfile, font-1

- Date: 2026-11-28
- Recipes: `refcheck/scenes/{appearance-1,aboutgui,openfile,font-1}.plist`
- Records: `refcheck/{appearance-1,aboutgui,openfile,font-1}.md`
- Method: each screen is rebuilt from verified parts on a neutral canvas. The
  canvas is the grey of the shadow's innermost row, so the window's own edge
  appears in both images. The comparison runs over the whole image with:
  - **masked:** text (substitute font: placement only), icons and Apple
    artwork, and the window shadow (the WindowServer draws shadows: Phase 2);
  - **scan lines and samples** through every control.
- Rule: two passes per scene (PHASE1 §10), then record.

## Verdicts

Every scene comes out as **FAIL with deviations recorded**. All remaining
failures are **part-level**: in no case does a recipe's geometry disagree with
the screen.

| Scene | Differing pixels | What remains (all part-level) |
|---|---|---|
| `aboutgui` | 0.13 % | The close drop is 14 px tall here, 13 px in `filemanager-2`. The push button lacks a 2 px outer side halo (ΔE 2.16). |
| `font-1` | 0.27 % | The sizes list has no right frame line in Jaguar, but `listview.frame` draws four sides. Scroller thumb caps differ (known). The track's shading above the arrows is missing. The pull-down arrow's antialiasing differs. |
| `openfile` | 0.12 % | The focus ring is drawn outside the field in this reference. The disabled button's rounded ends are lighter. `browser.arrow` lacks an "on focused selection" tint. Scroller-h caps differ (known). |
| `appearance-1` | 0.14 % | Pane separators are darker than `rule` (about 42 % vs 22 % black). The gel lights and the 14 px drop, as in `aboutgui`. The pill's caps are 1 px off (known). Radio antialiasing, and a blue-tinted dot. |

## Part-level defects found (for the parts' owners)

1. **`gadget.*` drop height.** Drops are 14 px tall (rows 4–17) in `aboutgui`
   and `appearance-1`, but 13 px in `filemanager-2`, which the part was
   verified against. The references disagree; Jaguar may size the drop by
   window type.
2. **`rule` needs a pane-separator variant.** An NSBox separator in a
   preference pane is about 42 % black over the pinstripe; the Show All
   grid's rule is about 22 %.
3. **`listview.frame` needs an open right side.** The Font panel's sizes list
   meets the window body with no right frame line.
4. **`scrolltrack` lacks the end ramps.** The shading ramp above the arrows
   (rows 141–152 in font-1, down to `#898989`) is missing, and the top ramp
   starts 1 px late.
5. **`focusring` differs between references.** Openfile's ring stays outside
   the field (the field's inner rows are untinted). Tasks-1's search field,
   the part's reference, tints the first inner row.
6. **`button` (disabled) ends.** The rounded ends are lighter than openfile
   (`#dddddd` against `#b9b9b9`), though the part passed alone with alpha
   recovery.
7. **`browser.arrow` needs an on-focused-selection tint** (`#8fa2bc` on
   `#bfd8fa`).
8. **`button` outer halo.** About's push button has a faint 2 px side halo
   (`#fefefe`, `#f6f6f6`).
9. **A dialog body uses the lighter pinstripe.** The Open panel's body is
   `ff f1 ea f1` (the tab-pane pinstripe), with white on rows ≡ 0 (mod 4)
   from the window top. It is drawn here with `pinstripe.tab` from y23.
   AppKit needs a panel/dialog body variant.
10. **No parts yet** for utility-window traffic lights (11 px, font-1) or the
    resize grip (font-1, openfile). Both are masked.

## Masks and why

- **Window shadow**, and the utility panel's outer frame line: the
  WindowServer draws them (WINDOWSERVER-AND-SHELL §5), Phase 2.
- **Text**: Noto Sans stands in for Lucida Grande, so text is judged by
  placement, not pixels. This covers titles, labels, column headers,
  list entries, button labels and pop-up labels.
- **Apple artwork**: the X logo and the "Mac OS X" wordmark (aboutgui;
  Otorongo shows its own mark), the toolbar and folder icons (Otorongo's
  own icons), and appearance-1's colour swatches inside the pop-ups.
- **Missing parts**: utility traffic lights, resize grip, and the caret.
