# Reference survey notes (P1.18 groundwork)

- Date: 2026-11-27
- Images: the 97 Guidebook Gallery Mac OS X 10.2 references in
  `~/.cache/otorongo/reference/macosx102/` (`tools/fetch-references.sh`;
  manifest in [references.tsv](references.tsv)).
- Tool: `python3 -I tools/survey/refpx.py` (pixel, row, column, runs,
  period, crop). Every figure below cites the reference ID and the line it
  was read along, so it can be re-measured.
- Status: **groundwork**. The numbers are exact pixel readings from these
  images, but they are not yet cross-checked between references, except
  where marked ✓✓. Crop rectangles are a first pass by eye. P1.18 turns
  them into `Themes/Aqua/METRICS.md`, and P1.13 into `PARTS.md`.

## 1. What the images are

- **All are 1×, Aqua Blue, and PNG (lossless).** No JPEG artefacts or
  scaling. None is Graphite, so Graphite can't be verified from this set
  (as PHASE1 §2 already assumes).
- **Window shots include the drop shadow.** The window's top edge is at
  image y = 0, so there is no shadow above. There are 14 px of shadow left
  and right, and about 23 px below. Content coordinates in these notes are
  image coordinates.
- **Emulator shots**: `copying-*`, as the gallery's caption says. They look
  pixel-clean, but treat their colours with care.
- **No Quartz Extreme**: `empty` (and `firstrun`, the same file). The Dock
  and menus are still translucent there.
- **Brushed metal (the excluded style, layout only)**: `mediaplayer`
  (QuickTime Player), and the **Address Book window inside `full`**, which
  shows that 10.2's Address Book was already brushed metal. Never sample
  colours from these.
- **Third-party Aqua**: `browser` (Internet Explorer 5.2).

## 2. Key measurements

### 2.1 Pinstripes: three variants, all with a 4 px period ✓✓

Read with `period` along columns of plain background.

| Where | Period colours (from a white row) | Read at |
|---|---|---|
| Window body | `#ffffff #eeeeee #e6e6e6 #eeeeee` | `menu-1` x=15 y180–260; `appearance-1` x=30 y210–240; `menu-1` x=600 y300–360 ✓✓ |
| Toolbar band and **menu bar** | `#ffffff #fafafa #e9e9e9 #fafafa` | `menu-1` x=200 y23–77; `empty` x=500 y0–19; `filemanager-2` x=300 y79–97 ✓✓ |
| Inside a tab pane | `#ffffff #f1f1f1 #eaeaea #f1f1f1` | `power-1` x=400 y179–192 and y166–171 |
| Installer content (emulator) | `#ffffff #f8f8f8 #f5f5f5 #f8f8f8` | `copying-1` x=500 y300–318 (not Otorongo's; recorded only) |
| Menu (translucent) | `#f4f6f8 #eff1f3 #dfe0e3 #eff1f3` (the opaque band tinted by the blue desktop) | `full` x=240 y22–44 |
| Selected menu item / selected menu title | `#346cbe #3973c1 #346cbe #2c61b9` | `full` x=240 y45–63; `full` x=100 y0–20 |

**ADE's `pinstripe` part (a hairline every 4 px) has the right period but
the wrong profile.** Jaguar's stripe is a soft four-step wave (white, light,
darker, light), not a single line on a flat ground.

The title bar pinstripe **darkens towards the bottom** (gradient plus
stripes). `menu-1` x=200, y1–21: `ff ff f1 ea f1 fe f0 e9 ef fd ee e6 ec f8
e8 e0 e4 ef e1 d9 de` (grey levels, hex).

### 2.2 Window chrome

| Metric | Value | Read at |
|---|---|---|
| Title bar (standard) | **22 px**, y0–21. Top line y0 `#c0c0c0`/`#c1c1c1`, then the darkening pinstripe | `menu-1`, `aboutgui` x=150 ✓✓ |
| Line under the title bar | y22 `#7f7f7f` | `menu-1`, `aboutgui` ✓✓ |
| Toolbar (icon + label) | y23–77 (55 px) in the toolbar pinstripe, bottom line y78 `#a3a3a3` | `menu-1` x=200 |
| Utility (panel) title bar | **16 px**, y0–15 (top line `#c0c0c0`, then the *body* pinstripe), line y16 `#737373` | `font-1` x=200 |
| Close button | coloured x23–35 (13 px), with antialiasing at x22/x36 `#bcbcbc`; rim y4 (`#090909`) to y17 (`#424242`), 14 px; soft shadow y18–21 | `menu-1` row y11, col x29 |
| Traffic-light centres | x29, x51, x73: **22 px apart**. Close ring starts 8 px inside the window's left edge (window x14) | `menu-1` row y11 |
| Disabled zoom | grey (`#b9b9b9` rim) | `menu-1` (System Preferences), `aboutgui` (minimise and zoom) |
| Utility traffic lights | about 11 px across, 18 px apart (x13–23, x31–41, x49–59); grey and hollow when inactive | `font-1` row y8 |
| Toolbar pill (top right) | x579–600 (22 px), rim `#929292` | `menu-1` row y11 |
| Window side edge | no hard frame line. The body runs to x14 (left) / x608 (right); the shadow ramps `#9f9f9f` → `#fdfdfd` over 14 px | `menu-1` row y200 ✓ (both sides symmetric) |
| Bottom shadow | from `#515151` just below the window to `#fefefe` 23 px down: offset downward | `menu-1` col x300 y473–495 |
| Title text | black `#000000`, centred | `menu-1` |

### 2.3 Menu bar and menus

| Metric | Value | Read at |
|---|---|---|
| Menu bar height | **22 px**: y0–19 toolbar-band pinstripe, y20 `#d4d4d4`, y21 `#757575` | `empty` x=500; `full` x=900 ✓✓ |
| Menu top | y22, directly under the bar | `full` x=240 |
| Menu item height | **19 px** (highlight y45–63, exactly one item) | `full` x=240 |
| Gap at the top of a menu | about 4 px before the first item (y22–25) | `full` x=240 (by eye from item positions) |
| Menu left edge | x45; desktop/shadow at x40–44 | `full` row y95 |
| Menu right edge | shadow starts at x250 | `full` row y95 |

### 2.4 Controls

| Control | Value | Read at |
|---|---|---|
| Push button (regular) | **body 21 px** (y311–331, rims `#6f6f6f` top and `#5d5d5d` bottom) + **2 px shadow** (`#bbbbbb`, `#dfdfdf`); 120 px wide for "Screen Effects…" | `power-1` col x470, row y321 ✓✓ (`timedate-1` Revert: y343–363; `shutdownwindow-1` Cancel and default: y115–135) |
| Pop-up button (regular) | 21 px (y95–115, top rim `#8b8b8b`, bottom `#4e4e4e`) + 1 px shadow `#c6c6c6`; arrow cap 21 px wide (x364–384, blue `#6bb0f6` body) | `appearance-1` col x330, row y105 |
| Radio button | **15 px circle + 1 px shadow** (16×16 cell). Unselected: x248–262 / y217–231. Selected: aqua blue with a black dot | `appearance-1` row y225, col x256 |
| Checkbox | **14×14 + 1 px shadow**; checked is aqua blue with a black check | `power-1` col x73 (y224–237), row y226 (x66–79) |
| Slider track | 5 px (y172 `#535353`, y173–176 `#737373`) + 2 px shadow (`#aeaeae`, `#cacaca`) | `power-1` col x400 |
| Slider knob (pointing down, with ticks) | about 17 px wide (x213–230), 19 px tall (y168–186); ticks y188–192 | `power-1` col x221, row y176 |
| Tabs | selected tab y92–114 (aqua); unselected y92–114 (white-grey); pane's top edge is a blue band y115–120 plus a dark line y121 `#6c6c6c` | `power-1` col x275 and x340 |
| Tab pane edge | inset ramp x29–33 (`#ececec` → `#b4b4b4`), pane pinstripe from x34 | `power-1` row y200 |
| Vertical scroller | **15 px wide** (x614–628); track gradient `#b8b8b8` → `#fcfcfc` → `#efefef`; thumb aqua blue, top end-cap y105 `#676767` | `filemanager-2` row y300, col x621 |
| List header | 17 px including borders (y71 `#9d9d9d` … y87 `#b2b2b2`) | `tasks-1` col x120 |
| List rows | about 18 px pitch | `tasks-1` (by eye; to measure) |
| Focus ring | a soft blue halo about 3 px wide outside the field (`#c9d6e1 #aec8df #92b9db`) | `tasks-1` row y47, col x150 |
| Progress bar (determinate) | track x277–679, y255–269 body (top `#a3a3a3`) + bottom rim and shadow y270–272; fill is aqua blue from the left | `copying-1` (empty), `copying-2/3` (small fill), `copying-4/5/6` (other layout, y238–) |
| Progress bar (barber pole) | **not found in this set.** Every `copying-*` view is determinate (`copying-1` empty, the others partly filled). A barber pole needs a second source (REFERENCE-SCREENS §5) | — |

### 2.5 Dock and desktop

| Metric | Value | Read at |
|---|---|---|
| Dock shelf | x76–947 (872 px wide for 13 items + separator + 2), top edge y693 (`#264f85` rim) / y694 (`#95adcc`), runs off the bottom of the screen; translucent blue-grey (`#7488b3` near the left end) | `empty` rows y697, y740, col x512 |
| Dock separator | one dark line x800 (`#275288`) between lighter lines (`#98b1cf`) | `empty` row y740 |
| Running indicator | a black triangle under the icon, at about y760–767 | `empty` (crop), `full` |
| Desktop icon label | white text with a shadow, under the icon | `empty` ("Mac OS X") |

## 3. First-pass crop rectangles (x, y, w, h; image pixels)

| Part | Reference | Crop |
|---|---|---|
| Title bar + traffic lights, active | `menu-1` | 14, 0, 595, 23 |
| Traffic lights only, active (zoom disabled) | `menu-1` | 20, 2, 64, 20 |
| Traffic lights, all three active | `filemanager-2` | 20, 2, 64, 20 |
| Title bar, inactive (translucent) | `full` (Mail window, behind) | 62, 78, 610, 22 |
| Utility title bar, inactive | `font-1` | 0, 0, 312, 17 |
| Push button, normal | `power-1` | 440, 308, 128, 28 |
| Push button, default (blue) + normal, side by side | `shutdownwindow-1` | 245, 110, 210, 30 |
| Checkbox, checked | `power-1` | 63, 221, 20, 20 |
| Checkbox, unchecked | `display-1` | 276, 300, 20, 20 |
| Radio, off / on | `appearance-1` | 245, 214, 22, 20 / 245, 236, 22, 20 |
| Pop-up | `appearance-1` | 245, 92, 145, 27 |
| Pop-up, disabled | `display-1` | 368, 180, 185, 24 |
| Slider + knob + ticks | `power-1` | 145, 165, 352, 32 |
| Text field, focused | `tasks-1` | 68, 30, 182, 32 |
| Text field, focused (Keyboard) | `keyboard-1` | 220, 242, 180, 30 |
| Tabs (selected + unselected) + pane top | `power-1` | 244, 88, 136, 36 |
| Four tabs | `timedate-1` | 95, 84, 430, 34 |
| Group box / tab pane edge | `power-1` | 28, 112, 568, 280 |
| Vertical scroller (track, thumb) | `filemanager-2` | 612, 96, 20, 320 |
| Scroller arrows together (bottom) | `filemanager-2` | 612, 375, 20, 40 |
| Horizontal scroller + arrows | `openfile` | 40, 260, 385, 20 |
| List header | `tasks-1` | 34, 70, 486, 19 |
| Progress bar, empty | `copying-1` | 274, 252, 410, 24 |
| Progress bar, partly filled | `copying-2` | 274, 252, 410, 24 |
| Menu bar (left: Apple menu, app menu) | `empty` | 0, 0, 400, 22 |
| Menu bar, selected title | `full` | 44, 0, 120, 22 |
| Open menu with highlight and separators | `full` | 40, 20, 215, 182 |
| Dock shelf (left end) | `empty` | 70, 688, 120, 80 |
| Dock separator | `empty` | 790, 690, 20, 78 |
| Drawer (Mail mailboxes) | `mail-1` | 600, 20, 238, 480 |
| Stepper (small arrows) | `timedate-1` | 464, 152, 16, 26 |
| Disclosure triangle | `tasks-1` | 30, 408, 80, 18 |

## 4. Per-reference notes

**Viewed** means looked at in full. **Caption** means only the gallery's
caption and the image size are known so far.

| Ref | Viewed? | What matters |
|---|---|---|
| `empty` (= `firstrun`) | viewed | Menu bar (Finder active), the menu extras (volume, clock), desktop icon and label, Dock with 13 apps + separator + 2, running triangle, the default Jaguar wallpaper. No Quartz Extreme. |
| `full` | viewed | **The only open menu** (Address Book app menu: highlight, separators, key equivalents ⌘H/⌘Q, submenu arrow). Translucent inactive title bars (Mail, Universal Access). Tabs, push buttons, checkboxes in Universal Access. A floating clock. **The Address Book window is brushed metal (excluded).** |
| `menu-1`, `menu-2` | viewed (1) | System Preferences Show All: toolbar band, group headers (bold), separators, the icon grid with labels, 595-px window. `menu-2` is the shorter variant (623×404). |
| `appearance-1` | viewed | General pane: pop-ups (with swatch), radios on/off, separators, small explanatory text, a narrow pop-up ("10"). |
| `appearance-2` | caption | Desktop pane (623×451). |
| `display-1`, `-2` | viewed (1) | Tabs, list (Resolutions) with selection, pop-ups normal and **disabled**, checkboxes on and off, separator. |
| `screensaver-1…3` | caption | Screen Effects tabs (623×450). |
| `keyboard-1`, `-2` | viewed (1) | Two sliders with tick labels, vertical separator, a **focused text field** (selection blue). |
| `mouse` | caption | Mouse pane (623×325). |
| `timedate-1…4` | viewed (1) | **Four tabs**, small arrow buttons, the clock face, calendar grid, a stepper, push buttons Revert/Save/Open International, the lock row. |
| `international-1…5`, `accessibility-1…4` | caption | Tabbed panes; sizes in the manifest. |
| `power-1`, `-2` | viewed (1) | Two tabs, two sliders with ticks, checkboxes, a caution icon, a push button, the lock row. The main control reference. |
| `applicationmanager-1`, `-2` | caption | Dock close-ups (874×75 and 1000×59). |
| `filemanager-1…7` | viewed (2) | Finder browser window: toolbar with back/forward, view switcher (segmented), Search field, status bar, icon view, vertical scroller with arrows together. Other views are list/column modes (to inspect). |
| `tasks-1…3` | viewed (1) | Process Listing: focused search field, pop-up, list with header and column separators, scroller, stepper, disclosure triangle "More Info". |
| `openfile` | viewed | Open panel: pop-up "From:", browser columns with arrows, horizontal scroller (arrows together, right), text field "Go to:" focused, push buttons (one disabled), resize corner. No title-bar buttons. |
| `font-1`, `-2` | viewed (1) | Fonts panel: **utility window** (16-px title bar, small inactive lights), three lists with scrollers, a text field, a pop-up button, resize corner. |
| `aboutgui` | viewed | About This Mac: close only active, minimise/zoom disabled; the large X logo, a push button "More Info…". |
| `aboutapplication` | caption | Standard About panel (312×312). |
| `mail-1`, `-2` | viewed (1) | Mail: toolbar with disabled items, a **drawer** on the right (with its own frame and shadow), table header with a sort indicator (blue selected column), split view, search field. |
| `login-1…3` | viewed (1) | Login window: no title bar, pinstripe body with shadow, Restart/Shut Down round buttons, user list. |
| `logout`, `shutdownwindow-1/2`, `shuttingdown` | viewed (`shutdownwindow-1`) | Alert-style dialogs (445×174, 483×178) and the shutdown screen. Likely the **only alert/dialog references**: check first for alert layout. |
| `splash1-1/2`, `splash2-1…17` | caption | Boot screens (gray Apple logo, progress). `splash2` is a 17-frame sequence. |
| `copying-1…6` | viewed (1) | Installer (not Otorongo's): used only for the progress bar. Emulator-rendered. No barber pole found. |
| `texteditor`, `commandprompt`, `calculator-1…3`, `clock-1/2`, `addressbook-1/2`, `keyboardmap`, `volume`, `help`, `search-1/2`, `trashcan`, `browser`, `mediaplayer` | caption | App references for later phases. `addressbook-*` and `mediaplayer` are likely brushed metal: check before use. |

## 5. Open questions for P1.18

1. ~~The default push button~~: found in `shutdownwindow-1` ("Shut Down").
   It is the same size as a normal button: body y115–135 (21 px), top rim
   `#00006e`, side rims `#11369f`, aqua fill (`#025cc5` at the ends of row
   y126), shadow y136. Normal "Cancel" beside it: body y115–135, top rim
   `#727272`, bottom `#5c5c5c`. One frame of the pulse only.
2. **The barber pole** is not in the set. It needs a second source.
3. **Regular push buttons have a 21 px body plus a 2 px shadow** (two
   references). The often-quoted "20 px" figure is the bezel image without
   shadow, or is wrong: settle it in METRICS.md.
4. **Inactive title bars are translucent** (`full`). Decide how the
   compositor and `Appearance` share that.
5. Menu item text baseline, separator height and submenu-arrow position:
   measure in `full`.
