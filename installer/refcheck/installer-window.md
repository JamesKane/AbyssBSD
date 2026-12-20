# refcheck: the Installer's window

- Verdict: **PASS with recorded deviations** (measured, not pixel-compared: the references show Mac OS X's
  text and Apple's artwork)
- Date: 2026-12-20
- References (Guidebook Gallery, Mac OS X 10.2; REFERENCE-SCREENS §4.6; cached by
  `desktop/otorongo/tools/fetch-references.sh`, never committed): `welcome`, `licence-2`, `copying-3`,
  `complete`, each 800×600 with the window at x 90, y 49 (`complete`: y 31); cropped to the window,
  620×442
- Render: `installer/window` `installer-scene STEP OUT.png` (off screen, the recorded QEMU machine),
  620×441
- Code: `installer/window/Sources/InstallerCore/InstallerWindowController.swift`

## Geometry (pixels from the window's top left, reference = render unless noted)

| Part | Reference | Render | Notes |
|---|---|---|---|
| Content | 620 × 418 under a 22-pixel title bar | 620 × 418 | |
| Step list bullets | x 13–22, first centred at y 66, every 22 | the same | |
| Step list labels | x 25, 13-point regular ("Select Destination" x 20–136) | x 26 (20–134) | the regular face matches |
| Title | x 183, rows 37–48 | x 183, rows 36–49 at 14-point bold | bold face narrower: see deviations |
| Box | x 181–598, y 60–390, white, gray line | the same | |
| Box text | x 193, first line rows 72–81 | x 193, rows 72–84 | 3 rows deeper (the regular face's descent) |
| Go Back, Continue | outlines x 414–600, rows 403–423 | x 414–599, rows 404–422 | |
| Installing: title | x 190, rows 186–199 | x 190, rows 186–198 | |
| Installing: bar | x 189–589, rows 206–224 | x 189–589, rows 205–223 | Otorongo's bar, verified against `copying-*` |
| Installing: status | x 191, from row 231 | x 191, from row 231 | |

## Recorded deviations

1. **No watermark.** Jaguar draws a large X and a disc behind the step list and box; it is Apple's artwork and is
   not drawn. The step list sits on the window's pinstripes.
2. **The bold face.** Otorongo's stand-in for Lucida Grande Bold is narrower: "Welcome" is 63 pixels at 14 point
   against Jaguar's 67, and the title is two rows taller. 14 point is the nearest size; the regular face (the step
   list, the box's text) matches at 13.
3. **Your Account** is a step of the Installer (Setup Assistant's *Create Your Account* in Jaguar), so the plan
   is whole before anything is written; its layout (labels right-aligned beside fields) is composed from
   Jaguar's Accounts preferences, not measured.
4. **Select Destination** shows disks by device name with Finder's disk icon, and below them what is on the chosen
   disk (B6). Jaguar's showed volumes by name with their free space; no gallery shot of it exists.
5. **Installation Type** offers the desktop as radio buttons and the file system and swap as pop-up menus
   (Jaguar's offered Easy Install or Customize). No gallery shot of it exists.
6. **License** has no language pop-up (one language) and sets the text at 11 point, as Jaguar's small face;
   Agree and Disagree are a sheet, as Jaguar's.
7. **Finish Up** says "The software was successfully installed" over a full bar, as `complete` does (there
   under *Additional Software*, which AbyssBSD does not have), and offers **Restart** (Jaguar's OS install
   restarted the computer); a failure says why and offers **Quit**. `complete`'s text and bar sit 11 pixels
   higher (its window is 18 pixels higher on the screen and its step list longer); the render keeps
   `copying-3`'s positions for both steps.
8. Remaining time ("Time Remaining: about …") is not shown: the steps' lengths are not known ahead.
