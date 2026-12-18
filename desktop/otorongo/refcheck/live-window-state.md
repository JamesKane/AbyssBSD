# refcheck: live-window-state

- Verdict: **deliberate deviation** (the reference's window state, not its drawing)
- Date: 2026-11-28
- Scenes: `texteditor-live`, `aboutgui-live` (`refcheck/scenes/*-live.plist`,
  PHASE2 P2.12)
- Parts: `gadget.close`, `gadget.minimize`, `gadget.zoom`, `window.grip`,
  as the WindowServer draws them on a foreign window's frame

## What differs

The live scenes put a test client in a frame the WindowServer draws and
compare it with a Jaguar window shot. The frame and the shadow are checked
unmasked. Where the reference's application chose a window style or state
that a foreign Wayland window cannot express, the reference shows something
the WindowServer never draws:

- **`texteditor`: a dot in the close light.** TextEdit's document has
  unsaved text, and Jaguar marks a modified document with a dark dot in the
  close button. No Wayland protocol tells the WindowServer that a foreign
  window's document is modified, so its close light never carries the dot.
  (When AppKit draws its own frames, Phase 3, `NSWindow`'s
  `documentEdited` draws it.)
- **`aboutgui`: minimise and zoom disabled, no grow box.** About This Mac
  is a panel that cannot be minimised, zoomed or resized; Jaguar draws its
  minimise and zoom lights grey and leaves out the grow box. A foreign
  window's capabilities are not known to the WindowServer (xdg-shell has
  no "not minimisable"), so every server-drawn frame has three working
  lights and a grow box.

## Deviations (deliberate)

- the close light of a window whose document is modified carries no dot (no protocol carries the state); compare the light against `gadget.close-active.md` instead
- a server-drawn frame always shows working minimise and zoom lights and a grow box, whatever the client's window style (xdg-shell does not say a window cannot be minimised, zoomed or resized)

The lights themselves are the verified parts, with the procedural-gel
deviations recorded in `gadget.close-active.md`, `gadget.minimize-active.md`
and `gadget.zoom-active.md`.
