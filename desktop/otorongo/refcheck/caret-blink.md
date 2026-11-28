# refcheck: caret-blink

- Verdict: **no gallery reference** (REFERENCE-SCREENS §5), unverified
- Date: 2026-11-28
- Code: `FieldEditor` in `Packages/otorongo-appkit/Sources/AppKit/NSTextField.swift`

## Why there is no reference

The caret's look is verified (`textfield-focused@tasks-1.md`: a 1-px
line, rows 3 to h-3, at x 4.5 plus the text before it). Its blinking is
motion, which no still screenshot shows.

## What AppKit does

The caret is shown and hidden on a repeating timer every 0.53 s (about
twice a second, the rate commonly given for Mac OS X's text caret), and
shown again at once whenever the text or the caret moves. While a range is
selected no caret is drawn. The timer uses `Timer(fire:interval:repeats:block:)`:
`Timer(timeInterval:repeats:block:)` fires at once on this Foundation
(PHASE3 P3.1).

## To verify

A capture from 10.2.8 (§5 step 2) timing a few blinks; then change
`FieldEditor.blinkInterval`.
