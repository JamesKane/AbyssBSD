<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the notification banner

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-02
- Code: `Packages/otorongo-shell/Sources/BannerCore` (`BannerView.swift`,
  `BannerModel.swift`), run by `NotificationBanner` (PHASE4 S7.N)

## Sources looked for

None, and honestly: Mac OS X 10.2 had **no notification banners**; they are a
freedesktop.org idea (`org.freedesktop.Notifications`) that a foreign
application expects an answer for, and FOREIGN-APPS §3 asks for "a Jaguar-style
floating panel". No `macosx102` reference in the Gallery set shows anything
like it (the nearest Jaguar thing, the Dock's name label, is itself composed,
[dock-label.md](dock-label.md)), so §5's first two steps cannot apply. No 10.2
capture was tried. The banner is composed from verified parts and one
unverified colour.

## What is composed

| Part of the banner | As composed | From |
|---|---|---|
| The card's body | the panel pinstripe (`pinstripe.panel`: `ff f1 ea f1` rows), clipped to a rounded rectangle | the Open panel's body, [parts-chrome.md](parts-chrome.md) (`part-grip-openfile`, **PASS**) |
| The card's edge | a 1 px stroke of `chrome.sheetEdge` (#9b9b9b), the same rounded rectangle | the `sheet` part's edge, which is **itself composed**, no gallery reference ([parts-chrome.md](parts-chrome.md)) |
| The corners | 8 px radius | **a choice**: Jaguar's panels have square corners; the rounding is what makes it read as a floating banner and not a window |
| The shadow | drawn under each card: 7 px blur, 2 px down, black at 45 % | **a choice**; Jaguar windows' shadows are the compositor's, and a layer surface gets none |
| An action's button | Aqua's regular push button (`button`), 23 px high, 13-point label centred, pressed while held | [button-regular@shutdownwindow-1.md](button-regular@shutdownwindow-1.md), [button-regular@power-1.md](button-regular@power-1.md) (**PASS**) |
| The summary | interface font, 13 points, bold, black | the interface font ([font-1.md](font-1.md)) |
| The body | the interface font, 11 points, 20 % grey, up to three lines, ended with an ellipsis | the small system size as the menus use it; the grey is **a choice** |
| The icon | 40 × 40 at the left: the application's `image-data`, else a theme icon for its icon name (a few freedesktop names mapped, else the generic application icon), else a regular file of at most 1 MiB that the name gives as a path | the Dock's icons (`dock.icon.*`) |
| The stack | at the top right under the menu bar, newest on top, 8 px apart, five at most; the rest wait | **a choice** |
| Where | a layer surface (`wlr-layer-shell`, top level, anchored top and right, no exclusive zone, **no keyboard**), taking the pointer on the cards only | the bar's and the Dock's own mechanism |

Colours and metrics are the theme's where the theme has them (the pinstripe
rows, the button, the font); the banner's own numbers (the card is 320
wide, 12 px of padding, the lines 16 and 14 high) are in
`BannerMetrics` and are choices. Nothing was added to the theme: no new part
and no new token, so the part and metric records are unchanged.

## What the banner does

- Clicking a card dismisses it (the application hears reason 2); clicking a
  button invokes that action (the application hears `ActionInvoked`), after
  which the bridge closes the notification unless it is `resident`. A card
  whose application offered a `default` action invokes it when clicked.
- The text is plain: markup in a body is removed by the bridge (the server
  does not claim `body-markup`).
- **Urgent** notifications (urgency 2) with no timeout of their own stay until
  dismissed; others last the five seconds the bridge's clock gives them (or what
  they asked for). The look does not differ for urgency: **a gap** (see below).
- The banner never takes the keyboard and has no focus, so it can't steal
  typing.

## Render

`oto-bannershot stack OUT.png` writes the stack over a flat Aqua-blue
desktop under the bar (`OTO_THEME_DIR=Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua`).
The golden, `Packages/otorongo-shell/Tests/BannerCoreTests/Goldens/banner-stack.png`,
holds the surface of the same stack (a card with two buttons, an urgent
card with a long body and one button, and a card with a picture the
application sent): `OTO_GOLDEN_UPDATE=banner swift test --filter
BannerCoreTests` rewrites it. **It freezes the composed look; it judges
nothing.**

## Unverified, or not done

- All of the look (§5): whether Jaguar would have drawn a panel, its corner,
  its shadow, the grey of its text, and the place at the top right.
- **Urgency has no look** (no stripe, no red). A critical notification is only
  longer lived.
- **No hover**: the card and its buttons show nothing as the pointer passes; a
  button is drawn pressed only while held.
- **No grouping or history**: more than five cards wait unseen; a notification
  is never kept once it closes (the server says no `persistence`).
- **Icons by name** are a handful of mapped names, not an icon theme; an
  application that names its own icon file sees it only if the file is a
  regular file of at most 1 MiB the shell's decoder can read.
- Not tried: a second display, a scale of 2, a screen narrower than 340 points,
  or a compositor with no layer-shell on the shell's connection.
