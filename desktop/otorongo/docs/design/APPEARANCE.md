# Design: appearance (Aqua as data)

- Status: Built and verified in Phase 1 (2026-11-28); §2, §3, §5 and §6 describe what exists
- Date: 2026-11-27, updated 2026-11-28
- Borrows from: ADE `PRODUCT.md` §8, `themes/aqua/`, Swift `aquadraw` at `e329b0c2^:desktop/de/aquadraw`

## 1. Position

The Jaguar look is **the** look. Otorongo ships Aqua (Blue, and Graphite as
Jaguar offered) and treats faithfulness to 10.2 as a requirement: pixel
geometry, gradients, the pulsing default button, and the pinstripe. The look
is still **data, not code**. That is ADE's best decision, and it is what lets
golden images hold the line, lets foreign-app themes be generated from the
same source, and lets the personality reuse it. But golden images only hold
the line once the line is in the right place, which is why every part is
first verified against real Jaguar ([REFERENCE-SCREENS.md](../REFERENCE-SCREENS.md)).

**The line is visual, not functional.** Features from later releases
(Exposé, Spotlight's menu and window, Fast User Switching's cube) are welcome,
but they are drawn in Jaguar's Aqua vocabulary. Excluded styles:

- **Brushed metal**, the iTunes/QuickTime texture that spread to Finder,
  Safari and the rest from 10.3. `NSTexturedBackgroundWindowMask` maps to
  the standard pinstripe window. A textured window is never drawn.
- The **unified gray** title-bar-and-toolbar chrome and "Unibody" look of
  10.5–10.9.
- The **flat** styles of 10.10 onward: vibrancy, translucent sidebars,
  borderless buttons.

When a later feature needs a control Jaguar never drew (Spotlight's search
field with a magnifier, Exposé's window labels), it is designed as a new draw
list in Jaguar's vocabulary. Later artwork is never borrowed.

A second theme is not a 1.0 goal. ADE built Trench to prove the format was
general, and it did; Otorongo inherits that proof.

## 2. Layers

| Layer | Content | Format | Who reads it |
|---|---|---|---|
| Tokens | colours (OKLCH mixing), metrics, parameters, font families per role | `Theme.plist` (shared, measured tokens) plus `tokens/*.plist` (one file per group of parts; a key defined twice is refused) | everything |
| Parts | title bars, traffic lights, pinstripes, menus, the menu bar, the Dock, buttons, fields, checkboxes, radios, pop-ups, sliders, steppers, scrollers, tabs, lists, progress bars, Finder parts | **draw lists** (`parts/*.dl`) | `Appearance` (in every app), WindowServer (foreign frames) |
| Icons and cursors | the 18 cursors (ADE's), 41 system, document and Dock icons | draw lists. The icons are generated from Tango 0.8.90 (public domain) by `svg2dl --aqua` at theme-build time (`tools/icons/build-icons.sh`) | `Appearance`, icon theme generator |
| Effects | genie, sheet, Dock magnification, menu translucency | compositor parameters with frame budgets | WindowServer |
| Foreign themes | GTK CSS, Xcursor, freedesktop icons | **generated** from the layers above | foreign toolkits |

## 3. The draw-list language

ADE's language and parser are kept (`DrawList.swift`): shapes (`rect`,
`ellipse`, `circle`, `arc`, `path`, `and` subpaths), paints (solid,
`vertical`, `linear`, `radial`, `conic`, `stripes`, `noise`, `dots`), ops
(`fill`, `stroke`, `bevel`, `innershadow`, `glow`, `shadow`, `rules`, `text`,
`push`/`pop`, `clip`, `move`/`rotate`/`scale`) and state predicates
(`when`/`unless`).

What changed in Phase 1:

1. **The runner is new** (`Painter.swift`). It draws through `CoreGraphics`,
   in a flipped CTM so lists keep ADE's y-down widget space. That gives one
   rendering path, and the theme is available to the personality's AppKit
   too.
2. **Tokens are named**, not indices into a compiled schema. A list that
   names a colour or metric the theme lacks refuses the theme at load.
3. **States** gain `default`, `inactive`, `on`, `mixed` and `graphite`.
4. **New language:**
   - `fill … evenodd` and `clip evenodd`;
   - `layer [shadow COLOUR DX DY BLUR]` … `endlayer`, one transparency layer
     and one shadow for a whole icon;
   - `blend MODE` until the enclosing `pop`;
   - `floor(x)` in expressions, for whole-pixel placement (slider ticks).
5. **No compile step.** Lists are bundle resources, parsed once on first use.
   A debug-build theme load takes about 58 ms, after the parser was made
   byte-level and `svg2dl` learned to write integer coordinates under a scale
   (`--grid 1000`). ADE's generated `JaguarLists.swift` is not needed.
6. **Overrides:** `OTO_THEME_DIR` points `Appearance` at a theme directory, so
   theme authors and tools see edits without rebuilding.

A theme cannot run code: no scripts, no dylibs and no expressions beyond
arithmetic on tokens. Unknown keys are refused. A legibility floor (text
contrast against its background) is checked at load, and a failing theme
does not load.

## 4. How AppKit uses it

Cells never paint. `NSButtonCell.drawWithFrame(_:in:)` resolves its state
(bezel style, highlighted, default, key window, control size, enabled) and
asks `Appearance` to draw part `pushButton.bezel` in that state and rect, then
draws its title with the text system in the theme's control font and colour.
The control-size variants regular, small and mini are separate metrics, not
scaling. Jaguar 10.2 had regular and small; mini (10.3) is drawn in the Jaguar
style and is available.

## 5. Fidelity process

- **Reference**: the Guidebook Gallery Mac OS X 10.2 set, plus our own
  10.2.8 captures where the gallery has nothing. The procedure, catalogue
  and handling rules are in [REFERENCE-SCREENS.md](../REFERENCE-SCREENS.md).
  Every screen and every part is verified against them. References are never
  shipped or traced into assets; parts are redrawn as vector draw lists from
  measurements.
- **ADE is not a reference.** Its Aqua is similar but visibly different.
  Its draw lists are a starting point to correct, and its goldens are
  regression data only.
- **Golden tests** freeze each part *after* it passes its reference check,
  within one level per channel (`Tests/AppearanceTests/Goldens/<group>`).
  `OTO_GOLDEN_UPDATE=<group>` rewrites one group.
- **Metrics** are in [Themes/Aqua/METRICS.md](../../Themes/Aqua/METRICS.md),
  each figure with its reference. Some corrected long-held assumptions:
  - a regular push button is a 21 px body plus a 2 px shadow, not 20 px;
  - the traffic lights are 13×14 drops, 22 px apart;
  - the window pinstripe is a soft 4 px wave (`ff ee e6 ee`), not a hairline;
  - Jaguar menus have no frame line.
- **Status per part** is in [Themes/Aqua/PARTS.md](../../Themes/Aqua/PARTS.md):
  verified, verified with recorded deviations, no-reference route, or own
  artwork.
- **Whole screens:** nine scenes (six Preferences panes, About This Mac, the
  Open panel, the Font panel) pass `otorongo-refcheck`
  ([refcheck/scenes.md](../../refcheck/scenes.md)).
- **Icons are our own artwork**, generated from the public-domain Tango
  0.8.90 SVGs with an Aqua pass: a 45° silhouette shadow, a top-half
  specular gloss and a bottom caustic glow. Their size and placement are
  verified; their pixels are deliberately not Apple's.

## 6. Fonts

**Noto Sans** (regular and bold) takes Lucida Grande's role, and **DejaVu
Sans Mono** takes Monaco's; the owner approved both on 2026-11-28.

They were chosen by measuring Jaguar's menu, label and button strings in the
references against free candidates:
- Noto Sans averages 1.4 % width error, and its cap height and x-height
  match Lucida Grande's to the pixel row at 11, 13 and 14 px;
- DejaVu Sans, the usual advice, is 5–13 % wide.

The study is [decisions/system-font.md](../decisions/system-font.md). The
fonts ship in the theme's `Fonts/`; DejaVu Sans is the fallback for glyphs
the system font lacks (⌘ and other menu symbols). In scene checks text is
masked and judged by its baseline, since no substitute matches Lucida
Grande's pixels.

## 7. Open points

- Trademark: "Aqua" is Apple's name for its look. ADE used it as the theme
  name. Otorongo should decide whether the shipped theme keeps the name or
  gets its own (ROADMAP §5).
- Whether "Platinum" (Mac OS 9) should be offered as a historical second
  theme. It is out of 1.0 scope, but the format can carry it.
