<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: Preview's window and menu

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/PreviewCore/` (PHASE5 T7, P5.0c)

## Sources looked for

The gallery has no Preview image (`mediaplayer` is the nearest, for layout
only, and is brushed metal, which the project leaves out). §5's first two
steps are **not done**; the window stands at step 3.

## What is composed

| Part | As composed | From |
|---|---|---|
| The window | a titled, closable, miniaturisable, resizable window; the title is the file's name | the Aqua window, [finder-window.md](finder-window.md) |
| Its content | a scroll view with a grey (50 %) background, no border; scrollers appear only when the picture is larger than the window | the scroll view's verified scrollers, [scroller-v.md](scroller-v.md), [scroller-h.md](scroller-h.md); the grey is a choice |
| The picture | centred, whole pixels, drawn scaled and turned about its middle | a choice |
| First size | the picture's, up to 900 by 640 (shrunk to fit above that), never below 160 by 100 | a choice |
| The menu | Preview, File (Open, Close), Edit (Copy, Select All), View (Actual Size ⌘0, Zoom In ⌘+, Zoom Out ⌘-, Zoom to Fit ⌘9), Tools (Rotate Left ⌘L, Rotate Right ⌘R), Window | Jaguar's menu shapes as TextEdit's; the items are this Preview's own |

## Deviations

- No toolbar, no drawer of thumbnails, no Save or Print: Jaguar's Preview has
  them; this one shows pictures only.
- The grey is not Jaguar's (no reference).
- EXIF orientation is not applied.

Checked by tests (layout arithmetic, rotation direction by pixels, damaged
files) and by `tools/smoke/activitymonitor.sh` (it stays up and idle), not
against a reference.
