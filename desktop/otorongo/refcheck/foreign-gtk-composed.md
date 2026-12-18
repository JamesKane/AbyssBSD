<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the foreign-app theme (GTK, icons, cursors)

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels of the *GTK rendering* were judged
- Date: 2026-12-17
- Code: `tools/foreign/` (CSS, manifest, scripts), `Packages/otorongo-devtools/Sources/otorongo-foreign`,
  `Packages/otorongo-appearance/Sources/ForeignTheme` (PHASE6 S6)

## Sources looked for

The gallery shows no GTK window and none can exist: GTK draws with its own
layout, so there is no 10.2 screen of a GTK button to compare. What *is*
verified is the Aqua part each image is cut from (the images are `Appearance`
renders, byte-for-byte what AppKit draws); the arrangement of those images in
GTK's nine-slice boxes is composed.

## What is verified (by the parts' own records)

| Image(s) | Part | Record |
|---|---|---|
| button, button-disabled, button-default | `button`, `button.default` | button-regular@power-1, button-disabled@openfile, button-default@shutdownwindow-1 |
| entry (all states) | `textfield` + `focusring` | textfield@font-1, textfield-focused@tasks-1 |
| check-off, check-on | `checkbox` | checkbox-off@display-1, checkbox-on@power-1 |
| radio-off, radio-on | `radio` | radio-off@appearance-1, radio-on@appearance-1 |
| scale-knob, scale-trough | `slider` | slider@power-1 (knob shadow and cap deviations noted there) |
| light-* | `gadget.close/minimize/zoom` | gadget-lights-hover (composed) |

## What is composed

| Piece | As composed | From |
|---|---|---|
| pressed button, mixed check, disabled and pressed radios and checks, tab, scroll thumb at other lengths | the parts' own states with no gallery reference | the parts' records (`pressed`: a blue gel placeholder) |
| the 1-px *strips* (`*-fill.png`) | a column of the part's middle, stretched, since GTK paints no nine-slice middle | the same renders |
| list stripe `#edf0f7`, selection `#3875d7`, menu paper and highlight, tab pane `#ececec`, tooltip `#ffffcc`, infobar, levelbar | Theme.plist / tokens values; the last three have no Jaguar reference | `listStripe`, `listview.selection`, `chrome.menu.*`, `chrome.select.*` |
| fonts | Lucida Grande, else Noto Sans, 11 px | CSS only; whichever the host has |
| vertical scales | a CSS pill: no vertical slider part exists | none |
| every arrangement of images in GTK (slice widths, paddings, margins) | tuned against `gtk4-builder-tool screenshot` of `tools/foreign/qa/widgets-gtk4.ui` | none |

## Not looked at

GTK 3 (`gtk-3.0/gtk.css`): there is no GTK 3 on the development box, so the file
was never loaded; it is the GTK 4 file with GTK 3's node names. Qt: not styled.
