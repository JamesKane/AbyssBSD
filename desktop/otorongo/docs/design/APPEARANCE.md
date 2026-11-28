# Design: appearance (Aqua as data)

- Status: Draft
- Date: 2026-11-27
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
| Tokens | colours (OKLCH mixing), metrics, fonts, timing curves | `theme.ini` → move to `Theme.plist` | everything |
| Parts | button bezels, scroller tracks/knobs, tabs, title bars, traffic lights, menu backgrounds, the pinstripe, focus rings, progress bars (with barber-pole phase) | **draw lists** (`*.dl`) | `Appearance` (in every app), WindowServer (foreign frames) |
| Icons and cursors | 18 Jaguar cursors, system icons, folder icons, generic document icons | draw lists, built from SVG at build time (`svg2dl`) | `Appearance`, icon theme generator |
| Effects | genie, sheet, Dock magnification, menu translucency | compositor parameters with frame budgets | WindowServer |
| Foreign themes | GTK CSS, Xcursor, freedesktop icons | **generated** from the layers above | foreign toolkits |

## 3. The draw-list language

Keep ADE's language and interpreter (`DrawList.swift`, 1,295 lines). It has
`rect`, `roundrect`, `path`, `fill` with `vertical`/`radial` stops, `stroke`,
`rules` (pinstripe), `text`, `image`, `clip` and state predicates
(`when pressed`, `when default`, `when disabled`, `when graphite`). Two
changes:

1. **Retarget it from cairo to `CoreGraphics`.** The interpreter emits
   `CGContext` calls. That gives one rendering path and makes the theme
   available to the personality's AppKit too.
2. **Compile it.** ADE generated `JaguarLists.swift` from the `.dl` files;
   keep that build step, so release builds parse nothing at runtime, and
   keep the interpreter for development with hot reload.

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
- **Golden tests** freeze each part and screen *after* it passes its
  reference check: every state at 1× and 2×, diffed with a small
  per-channel tolerance on Linux and on FreeBSD.
- Layout checks: Jaguar metrics for the common windows (title bar 22 px,
  menu bar 22 px, standard push button 20 px tall at regular size, 12 px
  between controls, and so on) are recorded in a metrics table with a source
  for each figure.

## 6. Fonts

See [FRAMEWORKS §2.4](FRAMEWORKS.md). Display labels are where a font change is
most visible. The font is chosen by measuring the width of Jaguar's menu and
dialog strings in the candidate fonts against the reference screenshots, and
the closest legible free font wins.

## 7. Open points

- Trademark: "Aqua" is Apple's name for its look. ADE used it as the theme
  name. Otorongo should decide whether the shipped theme keeps the name or
  gets its own (ROADMAP §5).
- Whether "Platinum" (Mac OS 9) should be offered as a historical second
  theme. It is out of 1.0 scope, but the format can carry it.
