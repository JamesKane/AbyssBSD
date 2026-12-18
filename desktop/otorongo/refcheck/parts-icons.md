# Parts: icons and cursors

- Date: 2026-11-27
- Golden manifest: `Packages/otorongo-appearance/Tests/AppearanceTests/Goldens/icons.plist`
  (PNGs in `Goldens/icons/`).
- Sources: `tools/icons/mapping.tsv`; rebuilt by `tools/icons/build-icons.sh`.

## Status

**Icons are Otorongo's own artwork, derived from the Tango Icon Library
0.8.90.** That release is public domain: its `COPYING` says so, and all 426
per-file licence URLs are `creativecommons.org/licenses/publicdomain/`.
Tarball SHA-256: `6e98d8032d57d818acc907ec47e6a718851ff251ae7c29aafb868743eb65c88e`.

Each SVG goes through `svg2dl --aqua --skip-filters`
(`Packages/otorongo-devtools`, `SVGImport`), which adds the owner's **Aqua
pass**:
- a **45° drop shadow**: the icon is drawn in one transparency layer
  (`layer shadow … endlayer`), so it casts a single shadow, down-right by
  3.5 % of the size, black at 0.4 alpha, blurred 7 %;
- a **specular gloss**: white from 0.55 alpha at the top to clear at half
  height, drawn with `blend sourceatop` inside the layer, so it lands only on
  the icon's own pixels;
- a **caustic glow**: a soft white radial light (0.3 alpha) centred 86 % of the
  way down, also atop.

Coordinates are integers on a 1000-unit grid under `scale w/1000 h/1000`
(`svg2dl --grid 1000`), which keeps the files small (220 KB) and the theme
quick to load.

The pass was tuned by eye for *style only* against the Jaguar icons in
`menu-1` (Show All) and `empty` (Dock). Apple's artwork is never traced or
sampled (REFERENCE-SCREENS §3).

What is verified is each icon's **role, size and placement**:
- System Preferences icons are 32×32 on an 81 px pitch (`menu-1`).
- Finder icons are 32×32 in icon view (`filemanager-2`, `empty`).
- Dock icons are drawn at 48 px and scaled by the Dock (`empty`).

Each icon is therefore recorded as **verified with a deliberate, permanent
deviation: own artwork**.

**Approximations in the import** (`SVGImport.swift` header):
- group opacity is multiplied into each descendant, not composited as one
  layer;
- a radial gradient's `gradientTransform` scales its radius by sqrt(|det|);
- a radial gradient's focal point is not read;
- Tango's filter-based soft shadows are skipped. None of the 41 mapped
  sources needed it: no warnings were raised.

**Cursors are unchanged** (ADE's draw lists). No gallery reference shows a
pointer, so they take the REFERENCE-SCREENS §5 route (Apple's 2002 *Aqua
HIG*, or captures from 10.2.8): **unverified, no-reference route**. Their
goldens only guard against regressions.

## Parts

| Part | Size | Source | Reference (size and placement) | Status |
|---|---|---|---|---|
| `icon.showAll` | 32×32 | Tango 0.8.90 `scalable/categories/preferences-system.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.desktop` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-desktop-wallpaper.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.dock` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-system-windows.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.general` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-desktop-theme.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.international` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-desktop-locale.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.loginItems` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-system-session.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.myAccount` | 32×32 | Tango 0.8.90 `scalable/apps/system-users.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.screenEffects` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-desktop-screensaver.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.cdsDvds` | 32×32 | Tango 0.8.90 `scalable/devices/media-optical.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.displays` | 32×32 | Tango 0.8.90 `scalable/devices/video-display.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.energySaver` | 32×32 | Tango 0.8.90 `scalable/devices/battery.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.keyboard` | 32×32 | Tango 0.8.90 `scalable/devices/input-keyboard.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.mouse` | 32×32 | Tango 0.8.90 `scalable/devices/input-mouse.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.sound` | 32×32 | Tango 0.8.90 `scalable/devices/audio-card.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.network` | 32×32 | Tango 0.8.90 `scalable/devices/network-wired.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.internetIcon` | 32×32 | Tango 0.8.90 `scalable/apps/internet-web-browser.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.sharing` | 32×32 | Tango 0.8.90 `scalable/places/network-workgroup.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.accounts` | 32×32 | Tango 0.8.90 `scalable/apps/system-users.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.dateTime` | 32×32 | Tango 0.8.90 `scalable/apps/office-calendar.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.softwareUpdate` | 32×32 | Tango 0.8.90 `scalable/apps/system-software-update.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.startupDisk` | 32×32 | Tango 0.8.90 `scalable/devices/drive-harddisk.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.universalAccess` | 32×32 | Tango 0.8.90 `scalable/apps/preferences-desktop-accessibility.svg` + Aqua pass | `menu-1` (Show All grid: 32×32 icons on an 81 px pitch, label below) | verified with deviation: own artwork (size, placement) |
| `icon.folder` | 32×32 | Tango 0.8.90 `scalable/places/folder.svg` + Aqua pass | `filemanager-2` (icon view), `empty` (desktop disk icon) | verified with deviation: own artwork (size, placement) |
| `icon.document` | 32×32 | Tango 0.8.90 `scalable/mimetypes/text-x-generic.svg` + Aqua pass | `filemanager-2` (icon view), `empty` (desktop disk icon) | verified with deviation: own artwork (size, placement) |
| `icon.document.small` | 16×16 | Tango 0.8.90 `scalable/mimetypes/text-x-generic.svg` + Aqua pass | `filemanager-2` (icon view), `empty` (desktop disk icon) | verified with deviation: own artwork (size, placement) |
| `icon.application` | 32×32 | Tango 0.8.90 `scalable/mimetypes/application-x-executable.svg` + Aqua pass | `filemanager-2` (icon view), `empty` (desktop disk icon) | verified with deviation: own artwork (size, placement) |
| `icon.disk` | 32×32 | Tango 0.8.90 `scalable/devices/drive-harddisk.svg` + Aqua pass | `filemanager-2` (icon view), `empty` (desktop disk icon) | verified with deviation: own artwork (size, placement) |
| `dock.icon.finder` | 48×48 | Tango 0.8.90 `scalable/apps/system-file-manager.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.browser` | 48×48 | Tango 0.8.90 `scalable/apps/internet-web-browser.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.mail` | 48×48 | Tango 0.8.90 `scalable/apps/internet-mail.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.music` | 48×48 | Tango 0.8.90 `scalable/mimetypes/audio-x-generic.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.prefs` | 48×48 | Tango 0.8.90 `scalable/categories/preferences-system.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.genericApp` | 48×48 | Tango 0.8.90 `scalable/mimetypes/application-x-executable.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.terminal` | 48×48 | Tango 0.8.90 `scalable/apps/utilities-terminal.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.textedit` | 48×48 | Tango 0.8.90 `scalable/apps/accessories-text-editor.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.grab` | 48×48 | Tango 0.8.90 `scalable/devices/camera-photo.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.activity` | 48×48 | Tango 0.8.90 `scalable/apps/utilities-system-monitor.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.diskutility` | 48×48 | Tango 0.8.90 `scalable/devices/drive-harddisk.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.systemprofiler` | 48×48 | Tango 0.8.90 `scalable/devices/computer.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.trash` | 48×48 | Tango 0.8.90 `scalable/places/user-trash.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `dock.icon.trashFull` | 48×48 | Tango 0.8.90 `scalable/status/user-trash-full.svg` + Aqua pass | `empty`, `applicationmanager-1` (Dock icons; magnification is Phase 4) | verified with deviation: own artwork (size, placement) |
| `cursor.default` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.context-menu` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.help` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.progress` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.wait` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.pointer` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.grab` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.grabbing` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.text` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.crosshair` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.alias` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.copy` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.move` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.not-allowed` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.ew-resize` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.ns-resize` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.nwse-resize` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
| `cursor.nesw-resize` | 24×24 | ADE draw list (unchanged) | none in the gallery set | unverified: no-reference route |
