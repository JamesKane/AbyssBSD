# Sheets, drawers, the colour and font panels

**Sheets and the colour panel have no gallery reference** (REFERENCE-SCREENS §5); the drawer has one, `mail-1` (see below). They are composed
from verified parts and stay unverified until a capture from 10.2.8 is available.

- **Sheet:** `pinstripe` over the whole window, a 1-px grey (0.55) rim at the left, right
  and foot, nothing at the top (the parent's title bar's foot is there). Width and height
  are the content's. No slide animation.
- **Drawer:** `drawer.frame` (outer line, bands, white list) from `mail-1`, hung from the parent's side 3 rows below its title bar; the live `NSDrawer` passes `appkit-drawer@mail-1` (`refcheck/appkit-drawer@mail-1.md`). Masked: the left edge under the parent, the rounded corners, the list's rows and icons.
- **Colour panel (`NSColorPanel`):** a utility window (`gadget` lights, 238 × 156 content)
  with the swatch (`NSColorWell`, borderless), three sliders and number fields in 11-pt
  type and a hex field. Jaguar's panel has a toolbar of picker pages (wheel, sliders,
  crayons, spectrum, palettes); none is built.
- **Font panel (`NSFontPanel`):** three lists (families, faces, sizes) in scroll views, a
  size field and a preview line, in a utility window. Jaguar's (`font-1`) has a collection
  column, an action pop-up and a sample pane; its look was not checked.

## Owner ruling (2026-12-02)

The sheet and Save-panel form, and the colour panel, are built by inference from verified
components (REFERENCE-SCREENS §5, step 3) for now. References are to be captured later from
real hardware (a Power Mac G4 tower, once the owner has an installer). Until then these three
are "composed, unverified"; when captures exist, write recipes (`appkit-sheet@…`,
`appkit-colorpanel@…`) and run them. Not a reason to hold T3.
