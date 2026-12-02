# Parts: window chrome, menus and the shell (group G1)

- Date: 2026-11-28
- Lists: `Themes/Aqua/parts/{chrome,menus,shell}.dl`. Tokens:
  `Themes/Aqua/tokens/chrome.plist`. Goldens: `Goldens/chrome.plist` (35
  renders).
- Each record lives in `refcheck/<record>.md`. Part checks drawn over the
  reference crop judge only the part's own pixels. They cannot see a thin
  overlay that is *missing* (the reference still shows it). So overlays
  (rule, divider, menu arrow, volume extra) and translucent parts (Dock,
  inactive title bar) are checked as scenes on a neutral canvas
  (`refcheck/regions/chrome/part-*.plist`).

**Statuses:** ✅ verified (passes the bar); ⚠️ verified with recorded
deviations; ◻️ no gallery reference (REFERENCE-SCREENS §5).

| Part | States / sizes | Reference, crop or scene | Status | Record |
|---|---|---|---|---|
| `window.titlebar` | active | `menu-1` 14,0,595,23 (gadgets, pill and title masked) | ⚠️ the corner ring is within 1 px; all 22 row colours, the sheen and the edge match | `window.titlebar-active.md` |
| `window.titlebar` | inactive (75 % opaque) | `full` (Mail window), scene `part-titlebar-inactive` on #3567a2 | ✅ | `window.titlebar-inactive.md` |
| `window.titlebar.utility` | — | `font-1` 6,0,300,17 | ✅ | `window.titlebar.utility.md` |
| `drawer.frame` | right edge (mirrored for the left) | scene `drawer-1` on `mail-1` 625,26,196,472 (left edge, corners, list rows masked) | ✅ | `drawer-1.md` |
| `window` (body) | — | `menu-1` 14,0,595,473 on white, left strip | ✅ | `window.md` |
| `window.title`, `.bold` | label, $x | `menu-1` 14,0,595,23 | ⚠️ substitute font: ink box within 1–2 px (judged by placement) | `window.title.md` |
| `window.frame` | — | drawn inside `window.titlebar`'s check (the top edge) | ✅ (via titlebar) | `window.titlebar-active.md` |
| `window.shape` | — | the clip of the title bar check | ✅ (via titlebar) | — |
| `window.inactive` | — | no-op: inactive is a `window.titlebar` state | — | — |
| `gadget.close` | active | `filemanager-2` 22,3,15,15 | ⚠️ procedural gel: outline exact (13 × 14 drop, re-measured in all eight window references, F1 2026-11-28), shadow within 1–7 levels, body ≤ 2 ΔE down the centre, rim and side falloff 4–8 ΔE | `gadget.close-active.md` |
| `gadget.minimize` | active | `filemanager-2` 44,3,15,15 | ⚠️ as close | `gadget.minimize-active.md` |
| `gadget.zoom` | active | `filemanager-2` 66,3,15,15 | ⚠️ as close | `gadget.zoom-active.md` |
| `gadget.zoom` | disabled | `menu-1` 66,3,15,15 | ⚠️ geometry exact; measured body gradient, one sample 2.45 ΔE after two passes | `gadget.zoom-disabled.md` |
| `gadget.utility.{close,minimize,zoom}` | inactive, disabled | region `part-utility-lights` (`font-1` y0–16) | ⚠️ interior within a few levels; faint 1 px outer antialiasing not drawn | `part-utility-lights.md` |
| `gadget.utility.*` | active | no reference (the key panel's colours) | ◻️ the large lights' verified colours, scaled | — |
| `window.grip` | — | regions `part-grip-font` (`font-1`), `part-grip-openfile` (`openfile`) | ✅ | `part-grip-font.md`, `part-grip-openfile.md` |
| window shadow (WindowServer) | active | live scenes `texteditor-live`, `aboutgui-live` (the real WindowServer's capture, unmasked) | ✅ every profile pixel within 5 levels; samples ≤ 1.1 ΔE | `texteditor-live.md`, `aboutgui-live.md` |
| window shadow (WindowServer) | inactive; menu | no reference on a plain background | ◻️ the active shadow, smaller and lighter; the menu shadow from one METRICS.md figure | `window-shadow-inactive.md` |
| server-drawn frame (WindowServer) | active | live scenes `texteditor-live`, `aboutgui-live` | ⚠️ the verified title bar, lights and grip; always three working lights and a grow box, never the modified-document dot | `live-window-state.md` |
| `pinstripe.panel` | — | region `part-grip-openfile` (the Open panel's body) | ✅ | `part-grip-openfile.md` |
| `gadget.*` | inactive | no clean reference (`full`'s inactive windows are behind the menu) | ◻️ composed as the disabled (grey) drop | — |
| `gadget.{close,minimize,zoom}` | hover, pressed | no reference (the pointer is never over the lights in a screenshot) | ◻️ the verified active drop plus its symbol (Aqua HIG 2002); pressed darkens the gel | `gadget-lights-hover.md` |
| `gadget.pill` | — | `menu-1` 580,6,20,10 | ⚠️ cap curvature within 1 px; side rim 4.7 ΔE | `gadget.pill.md` |
| `pinstripe` (window body) | — | `menu-1` 16,180,8,80 | ✅ | `pinstripe-window.md` |
| `pinstripe.band` (toolbar, menu bar) | — | `menu-1` 142,23,8,55 | ✅ | `pinstripe-band.md` |
| `pinstripe.tab` | — | `power-1` 398,182,6,14 | ✅ | `pinstripe-tab.md` |
| `prefs.toolbar` | — | `menu-1` 142,23,8,56 | ✅ | `prefs.toolbar.md` |
| `prefs.toolbar.divider` | $x | scene `part-toolbar-divider` (`menu-1` x85) | ✅ | `prefs.toolbar.divider.md` |
| `rule` | — | scene `part-rule` (`menu-1` y175) | ✅ | `rule.md` |
| `rule.separator` | — | regions `part-rule-separator-tab` (`display-1` y221), `part-rule-separator-window` (`appearance-1` y200, y319) | ✅ | `part-rule-separator-tab.md`, `part-rule-separator-window.md` |
| `rule.separator.vertical` | — | region `part-rule-separator-vertical` (`keyboard-1` x311) | ✅ | `part-rule-separator-vertical.md` |
| `sheet`, `sheet.dim` | $progress | none in the gallery | ◻️ composed from the body pinstripe and a #9b9b9b edge | — |
| `menubar` | — | `empty` 0,0,1024,22 (titles and extras masked); `full` passes too | ✅ (corners refitted to 6 px, PHASE4 S2.9) | `menubar.md` |
| `menubar.highlight` | — | `full` 45,0,118,22 | ✅ | `menubar.highlight.md` |
| `menubar.clock` | label | `empty` (text only) | ◻️ text placement is AppKit's (Phase 3) | — |
| `menubar.system` | selected | `empty`, `full` (the Apple menu) | ◻️ **not verified on purpose**: the reference is Apple's logo; Otorongo needs its own mark | — |
| `status.volume.3` | selected | scene `part-volume` (`empty` x888–909) | ⚠️ the waves' shade within 2.9 ΔE | `status.volume.3.md` |
| `status.volume.0/1/2` | selected | level 3 minus waves | ◻️ derived from the verified level 3 | — |
| `status.battery` | $charge, active | none (a desktop Mac) | ◻️ ADE's list, unchanged | — |
| `menu` (paper) | — | scene `part-menu` (`full`) | ✅ | `menu.md` |
| `menu.highlight` | — | `full` 45,45,205,19, and scene `part-menu` | ✅ | `menu.highlight.md`, `menu.md` |
| `menu.submenu` | — | scene `part-menu` (`full` x231–238) | ✅ | `menu.md` |
| `menu.frame`, `menu.separator` | — | `full`: Jaguar draws neither (no frame line; a separator is 12 px of plain paper) | ✅ (nothing drawn; checked as paper in `part-menu`) | `menu.md` |
| `menu.check` | $color | none in the gallery | ◻️ ADE's check, in the item's text colour | — |
| `menu.mixed` | $color | none in the gallery | ◻️ a dash where the check is, in the item's text colour; not seen on a Mac | — |
| `dock.shelf` | — | scene `part-dock-shelf` (`empty`, left end, on #183b7f) | ✅ | `dock.shelf.md` |
| `dock.separator` | $x | scene `part-dock-separator` (`empty` x799–801, on #3366a5) | ✅ | `dock.separator.md` |
| `dock.running` | — | scene `part-dock-shelf` (`empty` x108–116, y762–766) | ✅ | `dock.shelf.md` |
| `dock.badge`, `dock.label` | — | none (no badge; labels show on hover) | ◻️ ADE's lists | — |
| `desktop.selection` | — | none (the `empty` icon is not selected) | ◻️ ADE's list | — |
| `wallpaper` | — | `empty` shows Apple's Jaguar wallpaper (artwork) | ◻️ **not verified on purpose**: Otorongo ships its own | — |

**Counts:** 16 records pass outright (✅), 8 pass with recorded deviations
(⚠️), and 15 parts have no reference (◻️). Two of the ◻️ (the Apple mark and
the wallpaper) are left unverified on purpose, because their references are
Apple's artwork.
