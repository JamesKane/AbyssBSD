# refcheck

Every screen Otorongo draws is compared with its Mac OS X 10.2 reference
before it is done ([docs/REFERENCE-SCREENS.md](../docs/REFERENCE-SCREENS.md)).
This directory holds that process's records and inputs. The reference images
themselves live outside the repo, in `~/.cache/otorongo/reference/macosx102/`
(`tools/fetch-references.sh`).

| File | What |
|---|---|
| `references.tsv` | The fetched references: ID, URL, SHA-256, size, date |
| `SURVEY-NOTES.md` | Measurements and crop rectangles read from the references |
| `TOLERANCES.md` | The bars a render is judged against |
| `scenes/<ref-id>.plist` | Scene recipes: whole screens put together from parts (PHASE1 P1.17) |
| `<name>.md` | One record per verified part or screen (`otorongo-refcheck record`) |
| `out/` | Renders, difference images and reports (git-ignored) |

## The tool

Build it with `tools/dev build devtools`, then run
`Packages/otorongo-devtools/.build/debug/otorongo-refcheck`, or use
`swift run otorongo-refcheck` from that package.

```sh
# Two PNGs, a crop of both, scan lines, colour samples (g = on a gradient), a text mask:
otorongo-refcheck compare ref.png render.png --crop 440,308,128,28 --rows 13 --cols 30 \
    --samples "20,13;40,10,g" --mask 30,6,70,14

# A part, drawn by Appearance over the reference crop, against that crop:
otorongo-refcheck part pushButton.bezel --ref power-1 --crop 440,308,128,28 --state default --rows 13

# A whole screen from a recipe:
otorongo-refcheck scene refcheck/scenes/power-1.plist

# Any of the above, also writing the record refcheck/<name>.md:
otorongo-refcheck record pushButton-default part pushButton.bezel --ref shutdownwindow-1 \
    --crop 245,110,210,30 --deviation "font: substitute; widths +3 %"
```

Each run writes `reference.png`, `render.png`, `difference.png` (a heat
map), `side-by-side.png` (reference, render and heat map), `overlay.png`
(50 % of each) and `report.md` to `refcheck/out/<name>/`. Exit status: 0
pass, 1 fail, 2 usage or error.

Coordinates are image pixels with a top-left origin, as measured in the
references, in crops, recipes, samples, scan lines and masks alike.

## Scene recipes

These are property lists; the format is documented on `SceneRecipe` in
`Packages/otorongo-devtools/Sources/RefCheckCore/Rendering.swift`. Items are
drawn in order: `{part, state, size, rect}` through Appearance, and
`{text, role, size, baseline, color}` through OtoText.
