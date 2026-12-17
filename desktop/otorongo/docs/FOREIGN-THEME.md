<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Foreign-app theme (PHASE6 S6)

GTK (and, as far as a stock Qt allows, Qt) applications that run under the
Otorongo WindowServer should look like neighbours of the Jaguar ones: Aqua
buttons, the Aqua pointer, the Aqua icons. Three themes, one source:

| Theme | Name | Where it installs | What it is |
|---|---|---|---|
| GTK 3 and GTK 4 | `Otorongo-Aqua` | `share/themes/Otorongo-Aqua/gtk-{3,4}.0/` | `gtk.css` + `assets/*.png` |
| Icons | `Otorongo` | `share/icons/Otorongo/<size>x<size>/<Context>/` | the Aqua icons at 16–128 px; `Inherits=hicolor` |
| Pointer | `Otorongo` | `share/icons/Otorongo/cursors/` | Xcursor files at 24, 32, 48, 64 px |

None of it goes into an application bundle: the themes are files under a
prefix that the session points toolkits at.

## Build and install

```sh
tools/foreign/install.sh /usr/local              # builds with swift, installs
tools/foreign/install.sh --stage ~/.cache/x      # only builds, into ~/.cache/x/share
```

`tools/foreign/build-gtk-theme.sh OUTDIR` is the build; it runs `otorongo-foreign`
(Packages/otorongo-devtools) and then reads the result back: every `url()` in
both CSS files names a written image, every cursor parses and carries every
size, every directory in the icon `index.theme` exists. `OTO_THEME_DIR` names a
private Aqua copy, as for all theme tools. The scripts are POSIX sh.

The session sets what GTK reads from the user, not from a theme:

```sh
export XCURSOR_THEME=Otorongo XCURSOR_SIZE=32 XCURSOR_PATH=$PREFIX/share/icons
export GTK_THEME=Otorongo-Aqua         # or settings.ini below
```

`tools/foreign/settings.ini` (installed beside the themes) names the theme, icons
and cursor, sets `gtk-decoration-layout=close,minimize,maximize:` (Jaguar's
lights on the left) and `gtk-overlay-scrolling=false` (GTK 4's overlay scroll
bars hide the Aqua channel). Copy it to `~/.config/gtk-3.0/` and `gtk-4.0/`.

## How the images are made

`tools/foreign/assets.tsv` lists each PNG: the Aqua part, its states, its size.
`otorongo-foreign assets` draws every row with `Appearance.drawPart`, so each
image is exactly what AppKit would paint. `@name` rows are small compositions
(the focus-ringed entry, the slider's knob and trough cut from the one slider
part, the progress bar's body). GTK's `border-image` does not paint the middle
of a nine-slice, so every stretchable part also has a `*-fill.png` strip: one
column or row of the part's middle, set as a background clipped to the padding
box.

The CSS (`tools/foreign/gtk-4.0/gtk.css`, `gtk-3.0/gtk.css`) is original: node
names come from GTK's documentation, geometry from Aqua's measurements
(`refcheck/metrics-*.md`: a button is 23 px with 12-px caps, a check is 18 px,
a scroll bar 15, a title bar 22, a menu item 19). No other theme's text was read
or copied (ADR-0002).

Icons come from the Aqua draw lists (`Themes/Aqua/icons/*.dl`, themselves
rebuilt from Tango by `tools/icons/build-icons.sh`); the freedesktop names are
the Tango names in `tools/icons/mapping.tsv` plus a few aliases. Only the 38
icons the desktop has exist; anything else falls back to hicolor.

Cursors: each `cursor.<css-name>` list in `icons/cursors.dl` is drawn at four
sizes with the hotspot its header names, and written as an Xcursor file (the
bytes are produced by `ForeignTheme/Xcursor.swift`: `Xcur` header, TOC, image
chunks, premultiplied ARGB). Legacy X names (`left_ptr`, `xterm`, `hand2`,
`watch`, `sb_h_double_arrow`, …) and the hashed names Gtk-on-X11 asks for are
symlinks to those files. The wait and progress cursors are still frames.

## Qt

Nothing is written for Qt. Qt follows as far as stock Qt can, by environment:

- `QT_STYLE_OVERRIDE=Fusion` (or `-style Fusion`) gives Qt a neutral widget
  style that honours the palette; set the palette from the platform theme
  (`QT_QPA_PLATFORMTHEME=gtk3` follows the GTK settings: fonts, icon and cursor
  themes) or with `qt5ct`/`qt6ct` using Aqua's colours: window `#e6e6e6`, text
  `#000000`, base `#ffffff`, highlight `#3973c1` (text `#ffffff`), disabled text
  `#7f7f7f`, alternate base `#edf0f7`.
- The Xcursor and icon themes above work for Qt unchanged (`XCURSOR_THEME`,
  `QT_QPA_ICON_THEME`/`icon_theme` in `qtXct.conf`).

None of this was run: Qt is not on the development box. A Qt widget will not get
the gel buttons.

## Checked, composed, not checked

See `refcheck/foreign-gtk-composed.md`. In short:

- **Tested** (`swift test --filter ForeignTheme`, 9 tests): Xcursor bytes round-trip
  and are refused when damaged; the manifest parses; both CSS files name only
  rendered images; both `index.theme` files are well formed; every mapped icon has
  a destination; every cursor name is drawn.
- **Looked at**: GTK 4.24 on the development box, in a private headless sway,
  with `GTK_THEME=Otorongo-Aqua gtk4-builder-tool screenshot --force
  tools/foreign/qa/widgets-gtk4.ui out.png`: no CSS parser errors; the window,
  buttons (normal, default, pressed, disabled), entries, checks, radios, scale,
  progress bar, tabs, list rows and the three lights draw as intended. Menus and
  popovers were not shown (the screenshot tool does not open them); scroll bars
  were not shown (no scrollable content in the sample).
- **Composed**: the arrangement in GTK's boxes, the states and widgets with no
  Jaguar reference (see the record). Nothing here is a reference check; the gallery
  has no GTK window to compare with.
- **Not checked**: GTK 3 (not installed here; the file is GTK 4's with GTK 3's node
  names); `gtk-decoration-layout` from `settings.ini` (the screenshot tool did not
  honour it, so the lights drew on the right); Qt; the cursors in a running
  compositor; the icon theme in a file chooser.
