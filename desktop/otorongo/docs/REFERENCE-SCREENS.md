# Reference screens: verifying the look against real Jaguar

- Status: **Rule.** This applies to every screen Otorongo draws.
- Date: 2026-11-27
- Reference set: **Guidebook Gallery, Mac OS X 10.2**:
  <https://guidebookgallery.org/screenshots/macosx102/>

## 1. Why this exists

ADE's Aqua is "similar but very different". Its installer and shell screens,
put next to real Jaguar, are visibly not Jaguar: the proportions,
gradients, spacing, type and colour are all off. ADE's 105 golden images
only proved that ADE kept drawing *the same thing*. They never proved that
the thing was Jaguar. Otorongo will not repeat that mistake.

**The rule: no screen, window, panel, menu or control is done until it has
been compared side by side with its Guidebook Gallery reference and the
differences are either fixed or written down as deliberate.** Otorongo's own
golden images are taken *after* that comparison passes, and from then on
they guard against regressions. They are never the reference themselves.

## 2. How a screen is verified

1. **Map** the screen to its reference(s) in §4. If none exists, see §5.
2. **Reproduce the scene**: same window, same content where possible (the
   Date & Time pane on the same tab, the Finder in the same view mode), at
   1×, with Aqua Blue, the reference's window size (the gallery gives view
   sizes, e.g. System Preferences panes are 623 px wide), and the
   reference's screen size (1024×768 or 800×600).
3. **Compare** with `otorongo-refcheck` (a tool to build in Phase 1). It
   shows the reference and the Otorongo render side by side, as a flicker
   overlay and as a difference image. It measures geometry (edges of title
   bars, controls, gaps) automatically where it can, and lists the
   rectangles that differ.
4. **Judge.** Pixel equality is not expected: fonts differ (Lucida Grande
   is not shipped), and some references come from emulators without Quartz
   Extreme. The bar:
   - **Geometry exact**: positions, sizes and spacing of chrome and
     controls match to the pixel at 1×, apart from text-width differences
     caused by the font.
   - **Colour and gradient close**: sampled points on every gradient
     (buttons, scrollers, title bars, menu highlight, pinstripe period and
     contrast) match within a small ΔE in OKLab. The tolerance is recorded
     in the check.
   - **Nothing extra, nothing missing**: no shadow, border, gloss, icon or
     label that Jaguar lacks, and none that it has left out.
5. **Record** the result in `refcheck/<screen>.md`: the reference ID, the
   date, what differed, what was fixed, and the deliberate deviations with
   their reasons (for example "font: substitute; widths +3 %"). A screen
   without a passing record cannot be called done in `STATUS.md`.
6. **Freeze** a golden image of the passing render for regression testing.

Every draw-list part (bezels, scrollers, tabs, traffic lights and so on) is
verified the same way, by cropping it from the reference screens where it
appears.

## 3. Copyright and handling

- The site's only notice is "Copyright © 2002-2006 Marcin Wichary, unless
  stated otherwise". The screenshots show Apple's software. **They are used
  as references only.** They are not committed to the repo, not shipped,
  and not traced or sampled into assets. Parts are redrawn as vector draw
  lists from measurements.
- `tools/fetch-references.sh` downloads the set into a local,
  git-ignored cache (`~/.cache/otorongo/reference/macosx102/`) for
  `otorongo-refcheck`. It fetches politely: once, then cached, with a generic
  user agent.
- Measurements taken from the references (metrics, sampled colours) go in
  `Themes/Aqua/METRICS.md` with the reference ID as each figure's source.

## 4. The catalogue, mapped to Otorongo

IDs are the gallery's section slugs with the image number.
Paths are relative to `https://guidebookgallery.org/` (confirm the absolute
image URLs when the fetch script is written).

### 4.1 Startup, login, logout

| Ref ID | Gallery caption | Image | Otorongo screen |
|---|---|---|---|
| `splash-1` | Welcome splash (gray Apple logo, the first Mac OS without the Happy Mac) | `pics/gui/startupshutdown/splash/macosx102-1-1.png` (1024×768) | boot splash (Otorongo's own mark, same layout and spinner) |
| `splash-2` | Welcome splash, 17 views (the progress sequence) | `…/splash/macosx102-2-1.png` (1024×768) | "Starting Otorongo" progress panel |
| `login-1` | Login screen, 3 views | `pics/gui/startupshutdown/login/macosx102-1-1.png` (1024×768) | `loginwindow` greeter (list and name/password variants) |
| — | Wrong password: "shakes the login window" (no image) | — | `loginwindow` failure animation |
| `logout` | Logout screen | `pics/gui/startupshutdown/logout/macosx102.png` | Log Out confirmation |
| `shutdownwindow-1`, `-2` | Shutdown window | `pics/gui/startupshutdown/shutdownwindow/macosx102-{1,2}-1.png` | Restart / Shut Down dialogs |
| `shuttingdown` | Shutting down | `pics/gui/startupshutdown/shuttingdown/macosx102.png` | shutdown screen |

### 4.2 Desktop, Dock, Finder

| Ref ID | Gallery caption | Image | Otorongo screen |
|---|---|---|---|
| `firstrun` / `empty` | First run / Empty desktop (no Quartz Extreme) | `pics/gui/desktop/empty/macosx102.png` | default desktop: wallpaper, menu bar, Dock, hard-disk icon |
| `full` | Desktop with applications | `pics/gui/desktop/full/macosx102.png` | a full session; window layering, shadows, active vs inactive chrome |
| `applicationmanager-1`, `-2` | Dock (874×75; 1000×59 with more apps) | `pics/gui/system/managers/applicationmanager/macosx102-1-1.png` | Dock: icons, running triangles, separator, scaling as it fills |
| `filemanager-1…7` | Finder, 7 views (643×451) | `pics/gui/system/managers/filemanager/macosx102-1-1.png` | Finder windows: icon, list and column views, toolbar, status bar, spatial window |
| `trashcan` | Trash | `pics/gui/system/features/trashcan/macosx102.png` | Trash window and Dock icon states |
| `search-1`, `-2` | Find; Search Results | `pics/gui/system/features/search/macosx102-{1,2}-1.png` | Finder Find window and results (and the starting point for Spotlight's look) |
| `aboutgui` | About This Mac | `pics/gui/interface/dialogs/aboutgui/macosx102.png` | About This Computer |
| `tasks-1`, `-2` | Process Listing (552×457, 552×649) | `pics/gui/system/managers/tasks/macosx102-1-1.png` | Activity Monitor (the Jaguar-era Process Viewer layout) |

### 4.3 System Preferences

| Ref ID | Pane | Image | Otorongo pane |
|---|---|---|---|
| `menu-1`, `-2` | Show All (623×496, 623×404) | `pics/gui/settings/menu/macosx102-1-1.png` | System Preferences main window |
| `appearance-1` | General | `pics/gui/settings/appearance/macosx102-1-1.png` | General (Blue/Graphite, highlight colour, scroll arrows) |
| `appearance-2` | Desktop | `…/appearance/macosx102-2-1.png` | Desktop |
| `display-1` | Displays (623×434) | `pics/gui/settings/display/macosx102-1-1.png` | Displays |
| `screensaver-1…3` | Screen Effects (623×450) | `pics/gui/settings/screensaver/macosx102-1-1.png` | Screen Effects |
| `keyboard-1` | Keyboard (623×568) | `pics/gui/settings/keyboard/macosx102-1-1.png` | Keyboard |
| `mouse` | Mouse | `pics/gui/settings/mouse/macosx102.png` | Mouse |
| `timedate-1…4` | Date & Time (623×530) | `pics/gui/settings/timedate/macosx102-1-1.png` | Date & Time |
| `international-1…5` | International (623×550) | `pics/gui/settings/international/macosx102-1-1.png` | International |
| `accessibility-1…4` | Universal Access (623×609) | `pics/gui/settings/accessibility/macosx102-1-1.png` | Universal Access |
| `power-1` | Energy Saver (623×460) | `pics/gui/settings/power/macosx102-1-1.png` | Energy Saver |

### 4.4 Dialogs and panels

| Ref ID | Gallery caption | Image | Otorongo |
|---|---|---|---|
| `openfile` | Open | `pics/gui/interface/dialogs/openfile/macosx102.png` | `NSOpenPanel` (and the portal file chooser foreign apps get) |
| `font-1`, `-2` | Font selection (312×232) | `pics/gui/interface/dialogs/font/macosx102-1-1.png` | `NSFontPanel` |
| `aboutapplication` | About application | `pics/gui/interface/dialogs/aboutapplication/macosx102.png` | standard About panel (`orderFrontStandardAboutPanel`) |
| `volume` | Volume level | `pics/gui/applications/multimedia/volume/macosx102.png` | volume feedback overlay and the volume menu extra |
| `help` | Mac Help | `pics/gui/system/features/help/macosx102.png` | Help Viewer |

### 4.5 Applications

| Ref ID | App | Image | Otorongo app |
|---|---|---|---|
| `texteditor` | TextEdit | `pics/gui/applications/office/texteditor/macosx102.png` | TextEdit |
| `commandprompt` | Terminal | `pics/gui/system/utilities/commandprompt/macosx102.png` | Terminal |
| `calculator-1…3` | Calculator (basic, advanced, paper tape) | `pics/gui/applications/office/calculator/macosx102-1-1.png` | Calculator (a good early AppKit test app) |
| `clock-1`, `-2` | Clock (Dock and floating) | `pics/gui/applications/office/clock/macosx102-1-1.png` | menu-bar clock / Dock clock |
| `addressbook-1`, `-2` | Address Book | `pics/gui/applications/office/addressbook/macosx102-1-1.png` | reference for three-column browser layouts |
| `mail-1`, `-2` | Mail | `pics/gui/applications/internet/mail/macosx102-1-1.png` | reference for drawers, toolbar and table styling |
| `mediaplayer` | QuickTime Player | `pics/gui/applications/multimedia/mediaplayer/macosx102.png` | Preview/media player chrome (note: QuickTime Player is **brushed metal**, which is the excluded style; use it only for layout) |
| `keyboardmap` | Key Caps | `pics/gui/applications/accessibility/keyboardmap/macosx102.png` | Key Caps-style keyboard viewer |
| `browser` | Internet Explorer 5.2 | `pics/gui/applications/internet/browser/macosx102.png` | how a third-party app in Aqua looked: the target for foreign-app styling |

### 4.6 Installer

| Ref ID | Screen | Image | Otorongo |
|---|---|---|---|
| `welcome` | Welcome | `pics/gui/installation/welcome/macosx102.png` | `Installer.app` for `.pkg`/ports packages, and any first-run Setup Assistant |
| `licence-1…3` | Licence (800×600) | `pics/gui/installation/licence/macosx102-1-1.png` | same |
| `copying-1…6` | File copying, from an emulator (800×600) | `pics/gui/installation/copying/macosx102-1-1.png` | same |
| `complete` | Installation complete | `pics/gui/installation/complete/macosx102.png` | same |

These references are where ADE's installer went visibly wrong, so they are the
first verification target for the `Appearance` parts it shares.

## 5. Screens with no gallery reference

The gallery has no images of these: menus open (pull-downs, the Apple menu,
contextual menus), sheets, drawers in isolation, alerts, the colour panel,
the Dock's click-and-hold menu, minimise (genie), ⌘-Tab, Force Quit,
toolbars in customisation mode, and the later features (Exposé, Spotlight).

For each one, in this order:

1. **Find a second Jaguar source.** Other Guidebook Gallery sections (the
   GUIs / Icons pages for Mac OS X), Apple's *Aqua Human Interface
   Guidelines* (2002), and screenshots in period books and reviews. Record
   each source in `refcheck/<screen>.md`.
2. **Capture our own**, from Mac OS X 10.2.8 running on period hardware
   or in an emulator from a legally owned copy. These are kept as local
   references under the same handling rules (§3).
3. **Compose** from verified parts. Later features have no Jaguar reference
   by definition, so they are built only from parts that already passed §2,
   in Jaguar's layout conventions, and reviewed against the full-desktop
   reference (`full`) for consistency.

Some menus do appear inside the `full`, `filemanager` and app references:
crop them from there first.

## 6. What this changes elsewhere

- ADE's draw lists and goldens are **candidates to be checked**, not
  references ([SALVAGE.md](SALVAGE.md)).
- Every roadmap phase's exit criterion that involves a visible screen now
  includes "verified against its reference" ([ROADMAP.md](ROADMAP.md)).
- Phase 1 builds `otorongo-refcheck` and `tools/fetch-references.sh`.
