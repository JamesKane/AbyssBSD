# refcheck: gadget-lights-hover

- Verdict: **no gallery reference** (REFERENCE-SCREENS §5), unverified
- Date: 2026-11-28
- Parts: `gadget.close`, `gadget.minimize`, `gadget.zoom`, states `hover`
  and `pressed` (active window, regular size)
- Lists: `Themes/Aqua/parts/chrome.dl`. Tokens: `chrome.close.symbol`,
  `chrome.minimize.symbol`, `chrome.zoom.symbol`, `chrome.light.pressed`
  in `tokens/chrome.plist`.
- Goldens: `Goldens/chrome/{close,minimize,zoom}-{hover,pressed}.png`,
  frozen as regression guards only.

## Why there is no reference

No Guidebook Gallery Mac OS X 10.2 screenshot shows the pointer over a
window's lights or a light held down: screenshots are taken with the
pointer elsewhere. §5 step 1 (a second Jaguar source) and step 3 (compose
from verified parts) are what was used; step 2 (a capture from 10.2.8) has
not been done.

## Sources

- Apple, *Aqua Human Interface Guidelines* (2002), "Window controls": the
  close, minimise and zoom buttons are red, yellow and green; when the
  pointer is over any of them, all three show their symbols (an x, a minus
  sign and a plus sign); a button that is not available shows no symbol.
- Period Jaguar behaviour, as widely described: the symbols are dark,
  thin and centred, in a darker shade of each light's colour (a dark red x,
  a dark amber minus, a dark green plus); pressing a light darkens it; in an
  inactive window the grey lights take their colours and symbols when the
  pointer is over them.
- The drops themselves are the verified active lights
  (`gadget.close-active.md`, `gadget.minimize-active.md`,
  `gadget.zoom-active.md`): nothing about them changes.

## What was drawn

- **hover**: the active drop, plus its symbol on the drop's centre pixel
  (7.5, 7.5 in the 15 × 15 box): x from ±2.5 px diagonals, minus 6 px
  across, plus 6 × 6 px; 1.5 px round strokes at 80 % in `#4c0000`,
  `#7d4b00` and `#0b4200`. Drawn after the body and before the gloss, so the
  gloss sheens over the symbol's top as it does over the gel.
- **pressed**: the hover drop with the body darkened by black at 22 %
  before the gloss.
- **inactive + hover**: not a list state. The caller passes `hover`
  *without* `inactive`, so the cluster lights up in colour (the list's
  header comment says so). A disabled light ignores the pointer: callers
  never pass `hover` or `pressed` with `disabled`.

## Checked

- By eye at 10× next to the verified active drops (all three, both
  states): symbols are crisp on whole pixels, centred on the drop, and
  readable against each body; pressed reads as the same light, darker.
- `PartTests.lightsShowTheirSymbolsOnHoverAndPress`: the centre pixel is
  darker on hover than plain, and pressed is no lighter than hover.
- The existing chrome goldens (active, inactive, disabled lights) are
  unchanged, and all nine scene recipes still pass.

## To verify later

A capture from 10.2.8 (§5 step 2) of the pointer over a window's lights
and a light held down, to measure symbol colour, weight and the pressed
shade.
