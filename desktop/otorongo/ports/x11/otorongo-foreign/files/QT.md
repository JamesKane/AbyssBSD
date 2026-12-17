<!-- SPDX-License-Identifier: BSD-2-Clause -->
# Qt applications on Otorongo

Nothing is shipped for Qt: a QStyle plugin is future work, and a Qt widget does not get the gel buttons. Stock Qt
follows as far as it can, by environment. None of this has been run on an Otorongo session yet (see FOREIGN-THEME.md,
"Qt"):

- `QT_STYLE_OVERRIDE=Fusion` (or `-style Fusion`) gives a neutral widget style that honours the palette.
- `QT_QPA_PLATFORMTHEME=gtk3` follows the GTK settings: fonts, icon theme and cursor theme from
  `~/.config/gtk-3.0/settings.ini` (copy `share/otorongo/foreign/settings.ini` there).
- Or use `qt5ct`/`qt6ct` with Aqua's colours: window `#e6e6e6`, text `#000000`, base `#ffffff`, highlight `#3973c1`
  (text `#ffffff`), disabled text `#7f7f7f`, alternate base `#edf0f7`.
- The Xcursor and icon themes work for Qt unchanged: `XCURSOR_THEME=Otorongo`, `XCURSOR_PATH=/usr/local/share/icons`,
  `QT_QPA_ICON_THEME=Otorongo` (or `icon_theme` in `qtXct.conf`).
