# refcheck: default-button-pulse

- Verdict: **no gallery reference** (REFERENCE-SCREENS §5), unverified;
  **pulse not drawn**
- Date: 2026-11-28
- Part: `button.default` (verified still: `button-default@shutdownwindow-1.md`)
- Code: `Packages/otorongo-appkit/Sources/AppKit/NSButton.swift`

## Why there is no reference

Jaguar's default push button throbs: its blue fades lighter and back,
continuously, while its window is key. The Guidebook Gallery's screenshots
are stills, each one frame of the pulse; nothing in them gives the rate or
the range of the fade.

## What AppKit does

- A button whose key equivalent is Return draws `button.default`, the
  verified frame, while enabled and not pressed; pressed, it draws
  `button` pressed.
- **It does not pulse.** The part has a single frame and no phase
  parameter, and no source gives the pulse's colours across its cycle, so
  any animation would be invented. Drawing the verified frame still is the
  honest choice until a source exists.

## To verify

A capture from 10.2.8 (§5 step 2), several frames over a few seconds,
gives the period and the lightest frame; the part then gains a `$phase`
parameter and AppKit a timer.
