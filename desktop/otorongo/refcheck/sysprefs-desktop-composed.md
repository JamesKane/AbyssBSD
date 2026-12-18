<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Desktop preferences pane

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-17
- Code: `Packages/otorongo-apps/Sources/SystemPreferencesPanes/DesktopPane.swift`,
  `Tests/SystemPreferencesPanesTests/DesktopPaneTests.swift` (PHASE6 S2)

## Sources looked for

The gallery has no Desktop pane (`appearance`, `display`, `keyboard`, `power`, `timedate`,
`mouse`, `international`, `accessibility`, `screensaver` and `menu` are the panes it has).
§5's first two steps (a second Jaguar source; a capture from 10.2 itself) are **not
done**: the pane stands at step 3 and is to be replaced when a source is found.

## What is composed

| Part | As composed | From |
|---|---|---|
| The window | 595 wide, content under the toolbar, a heading column laid out in the references' own pixels (`PaneCanvas`) | [sysprefs-general.md](sysprefs-general.md) |
| The captions "Desktop Picture:", "Collection:" | the 13 px system font, left aligned over their controls | `appearance-1` headings |
| The collection list | `NSScrollView` (bezel border) with a one-column `NSTableView`, 17 px rows, the grey selected row | [sysprefs-screeneffects-1.md](sysprefs-screeneffects-1.md) (the Screen Effects list, PASS) |
| The "Choose Folder…" button | the regular push button | [button-regular@power-1.md](button-regular@power-1.md) |
| The well | a 1 px grey (#7c7c7c) rim round a field in the desktop's blue; it shows what is chosen by its caption below, not a picture yet | the text field's rim, [appkit-textfield@font-1.md](appkit-textfield@font-1.md); the blue is `screensaver-3`'s |
| "Change picture:" with its pop-up, and "Random order" | the check box and the pop-up (both PASS parts); the pop-up and the second box are dim until the first is checked | [appkit-checkbox-on@display-1.md](appkit-checkbox-on@display-1.md), [appkit-popup@appearance-1.md](appkit-popup@appearance-1.md) |
| The rule | the separator | [appkit-separator@appearance-1.md](appkit-separator@appearance-1.md) |

## What it keeps

`DesktopCollection` (a name), `DesktopPicturePath` (a folder the user chose; choosing one
makes the list say "Pictures Folder"), `DesktopChangePicture`, `DesktopChangeInterval`
(seconds; 0 at login, -1 on waking), `DesktopRandomOrder`. These are not Jaguar's names
(its picture lived in `com.apple.desktop`); nothing reads them yet, because the Finder's
desktop draws the theme's own wallpaper.

## Deviations

- The well shows no picture and the collections hold none: pictures are not shipped.
- Jaguar's pane had the picture well with a "Choose…" button and a pop-up of collections; this one
  has a list, as the Screen Effects pane does. The layout is a choice.
- The pop-up of intervals lists Jaguar's own words as remembered, unverified.

Checked by tests, not by pixels.
