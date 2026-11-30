# Fable's second Cocoa review (2026-11-30): the new AppKit API

A read-only review of `main..phase4/s3-launching` and of the scroll views on
`phase4/s5-views`, against Apple's documentation pages. This file records its
findings and what was done with each; its numbering is the review's.

| # | Finding | State |
|---|---|---|
| A1 | A window released when closed and shown again got no events | **Fixed:** it rejoins `NSApp.windows` |
| A2 | `NSScroller.floatValue` doesn't follow the scroller | **Fixed** on `phase4/s5-views` |
| A3 | No `scrollingDeltaX/Y` or `hasPreciseScrollingDeltas`; raw points in `deltaY` | **Fixed** in `NSEvent` (points are the scrolling deltas; `deltaX/Y` a tenth of them, the factor unverified). The scroll view reads the new ones on `phase4/s5-views` |
| A4 | Reopen ignored untitled-file creation and hidden apps; a false reply stopped activation | **Fixed** |
| A5 | `activate()` can't ask for an app with no window | **Fixed:** `otorongo-application-v1` gains `activate`, heard only when no application is in front, and `set_menu_address` |
| A6 | `makeKeyAndOrderFront` reports key before the system agrees | **Fixed** for a window already on screen while the app is behind. One newly shown still claims key at once: the server gives a new window the keyboard unless the session is locked |
| A7 | `autoscroll(with:)` on a clip view does nothing; NSView should forward | **Fixed** on `phase4/s5-views` |
| A8 | `adjustScroll(_:)` is missing | **Fixed** on `phase4/s5-views` |
| A9 | `clipsToBounds` is true by default (false since macOS 14) | Deliberate, recorded |
| A10 | `setBoundsOrigin` marks for display; the clip view's background should be `controlBackgroundColor`; `testPart` returns line parts (right for Jaguar) | Open, on `phase4/s5-views` |
| B | Missing members of NSView, NSClipView, NSScrollView and NSScroller; most likely wanted: `scrollerStyle`, `contentSize(forFrameSize:…)`, `didLiveScrollNotification`, `drawKnob` | Open |
| C | Scroll defaults, the flipped scroll view and the enums' values aren't documented | **Unverified** |
| C | Does an ordered-out window keep an app from the last-window question? | Open: a Mac check |
| C | A window never shown was held for ever | **Fixed** |
| C | Copy from the bar after another app copied: the server may refuse it while the app believes it owns the clipboard | Open: to be measured |

Matching Apple's pages: the panel's release default, `nextResponder` weak,
`hasVisibleWindows`, the activation API, Hide Others and Show All, and the
scrolling, visibility and notification behaviour.
