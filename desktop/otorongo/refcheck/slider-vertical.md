# refcheck: slider-vertical

- Verdict: **no gallery reference** (REFERENCE-SCREENS §5), unverified
- Date: 2026-11-28
- Part: `slider` (verified horizontal: `slider@power-1.md`, keyboard-1)
- Code: `NSSliderCell.draw` in `Packages/otorongo-appkit/Sources/AppKit/NSSlider.swift`

## Why there is no reference

No Guidebook Gallery Mac OS X 10.2 screenshot shows a vertical slider.

## What AppKit does

A slider whose frame is taller than wide draws the verified horizontal part
turned a quarter (§5 step 3, compose from verified parts): the track runs
down the frame, the knob points right, tick marks (when asked for) hang to
the right, and the value grows upward, as Cocoa's vertical sliders do. Tick
marks above (or left of) the track are not offered: the part draws them
below only.

## To verify

A Jaguar capture of a vertical slider (System Preferences → Sound's
balance is horizontal; iTunes' equaliser is brushed metal, not a source).
