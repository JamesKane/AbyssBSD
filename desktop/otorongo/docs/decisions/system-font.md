# Decision: the system font and the monospace font

- Status: **Proposed — the owner approves the pick** (PHASE1 P1.10).
- Date: 2026-11-27
- Pick: **Noto Sans** (Regular, Bold) in Lucida Grande's role;
  **DejaVu Sans Mono** in Monaco's role.
- Tools: `tools/fontstudy/inkwords.py` (reads ink from the references),
  `tools/fontstudy` (a throwaway SwiftPM tool that renders candidates
  through `OtoText` + `CoreGraphics` exactly as Otorongo draws, and measures
  ink the same way). Not part of the build or the test suites.

## 1. Why a substitute

Lucida Grande and Monaco are Apple's and are not redistributable. Jaguar's
UI type is Lucida Grande: 14 px in the menu bar (bold for the application
name), 13 px for window titles, buttons and labels, 11 px for small labels.
Terminal used Monaco 10 px. A free substitute should match **widths** (so
layouts measured from the references hold), **cap height and x-height** (the
look of the line), and be humanist in feel.

## 2. Readings from the references

Ink is luminance below 140 on the light ground. Width is ink extent of the
word; rows are inclusive ink rows.

| Text | Size, weight | Ink width | Where (image px) |
|---|---|---|---|
| File / Edit / View / Go / Window / Help | 14 regular | 21 / 24 / 31 / 17 / 52 / 28 | `empty` menu bar, y5–18, x119–390 |
| Finder | 14 bold | 44 | `empty` x55–98 |
| System / Preferences | 13 regular | 42 / 71 | `menu-1` title, x251–370, y6–18 |
| Personal | 13 bold | 55 | `menu-1` x29–83, y88–97 |
| Displays / Sound / Network / Startup | 11 regular | 43 / 31 / 43 / 37 | `menu-1` toolbar labels, y60–74 |
| Desktop / General / International / Account / Effects | 11 regular | 43 / 39 / 66 / 42 / 34 | `menu-1` icon grid labels, y146–156 |
| Last / login / Wed / Dec | Monaco 10 | 23 / 27 / 17 / 17 | `commandprompt` line 1, y28–37 |

Vertical proportions (rows of ink, cap height of capitals / x-height of
lowercase, baseline included):

| Size | Cap rows | x rows | Read at |
|---|---|---|---|
| 14 | 10 (y6–15) | 8 (y8–15) | `empty` "File", "Edit" |
| 13 | 9 (y7–15, "P") | 7 (y9–15) | `menu-1` title |
| 11 | 8 (y147–154) | 6 (y149–154) | `menu-1` grid labels |
| Monaco 10 | 8 (y28–35) | 6 (y30–35); pitch **6 px**, line **14 px** | `commandprompt` |

So Lucida Grande renders with cap height ≈ 0.72 em and x-height ≈ 0.53 em.

## 3. Candidates (rendered with OtoText, same threshold)

Width error, % of the reference ink width, per string, in the order of §2
(14 px: File Edit View Go Window Help; 13 px: System Preferences; 11 px:
Displays Sound Network Startup Desktop General International Account
Effects; bold: Finder Personal).

| Font | Licence | Regular strings | mean abs err (reg) | bold Finder, Personal | mean (bold) | cap,x rows @14/13/11 | cap/em | x/em |
|---|---|---|---|---|---|---|---|---|
| **Noto Sans** | OFL-1.1 | 0 0 −3 0 +2 +4 · 0 0 · −5 0 0 0 −5 0 0 −2 −3 | **1.4** | −2 −2 | **2.0** | **10,8 9,7 8,6** | 0.714 | 0.536 |
| Inter | OFL-1.1 | 0 0 0 0 +2 +4 · +5 +3 · −2 +3 0 −3 −5 0 −5 +2 0 | 1.9 | −5 −2 | 3.2 | 10,8 9,7 8,6 | 0.728 | 0.546 |
| Open Sans | OFL-1.1 (Apache earlier) | −5 0 −3 0 0 +4 · 0 −1 · −5 0 −2 −3 −5 −3 −3 −2 −3 | 2.2 | −2 0 | 1.1 | 10,7 9,7 8,6 | 0.714 | 0.535 |
| Adwaita Sans | OFL-1.1 (Inter-derived) | +5 0 0 0 +2 +4 · +5 +3 · 0 +3 0 −3 −5 +3 −3 +2 +3 | 2.3 | – | – | 10,8 9,7 8,6 | 0.728 | 0.546 |
| IBM Plex Sans | OFL-1.1 | 0 −4 −6 −6 −4 0 · −2 −4 · −7 −6 −5 −5 −9 −5 −5 −5 −3 | 4.5 | – | – | 10,7 9,7 8,6 | 0.698 | 0.516 |
| Cantarell | OFL-1.1 | … | 4.7 | | 8.2 | 10,7 9,6 8,5 | 0.694 | 0.482 |
| Liberation Sans | OFL-1.1 | … | 4.7 | | 4.1 | 10,7 9,7 8,6 | 0.688 | 0.528 |
| DejaVu Sans | Bitstream Vera + Arev | +5 +8 +3 +6 +2 +7 · +10 +6 · +5 +6 +2 +5 +2 +5 +3 +5 +6 | 5.1 | +14 +13 | 13.2 | 10,8 9,7 8,6 | 0.729 | 0.547 |
| Lato | OFL-1.1 | … | 5.2 | | 12.0 | 10,7 9,7 8,6 | 0.717 | 0.506 |
| Droid Sans | Apache-2.0 | … | 5.3 | | 4.1 | 10,8 9,7 8,6 | 0.714 | 0.536 |
| Fira Sans | OFL-1.1 | … | 5.5 | | 9.3 | 10,7 9,7 8,6 | 0.689 | 0.527 |
| Source Sans 3 | OFL-1.1 | not measured: the only file to hand is the variable font, which opens at its lightest instance | – | – | – | – | – | – |

The usual "closest free font" advice (DejaVu Sans, which shares Lucida's
large x-height) is right about proportions but runs **5–13 % wide**, and its
bold is far wider than Lucida Grande Bold. Noto Sans matches the widths
within ±5 % on every string and the rows exactly at all three sizes.

### Monospace (Monaco 10 px)

| Font | Licence | Last login Wed Dec (err %) | mean | advance @10 | cap,x rows @10 | cap/em | x/em |
|---|---|---|---|---|---|---|---|
| **DejaVu Sans Mono** | Bitstream Vera + Arev | −4 +4 0 −6 | 3.5 | 6.02 | 7,5 | 0.729 | **0.547** |
| Hack | MIT + Bitstream Vera | −4 +4 0 −6 | 3.5 | 6.02 | 7,5 | 0.729 | 0.547 |
| Noto Sans Mono | OFL-1.1 | −4 +4 0 −6 | 3.5 | 6.00 | 7,5 | 0.714 | 0.536 |
| IBM Plex Mono | OFL-1.1 | −4 +4 0 −6 | 3.5 | 6.00 | 7,5 | 0.698 | 0.516 |
| Fira Mono | OFL-1.1 | −4 0 0 −6 | 2.6 | 6.00 | 7,5 | 0.689 | 0.527 |
| Liberation Mono | OFL-1.1 | −4 0 0 −6 | 2.6 | 6.00 | 6,5 | 0.659 | 0.528 |
| Source Code Pro | OFL-1.1 | −4 +4 0 −6 | 3.5 | 6.00 | 6,5 | 0.660 | 0.486 |
| Adwaita Mono | OFL-1.1 | −4 0 −6 −6 | 4.0 | 6.00 | 7,5 | 0.735 | 0.520 |

Every candidate keeps Monaco's 6 px pitch at 10 px, so widths cannot
separate them. Monaco's distinctive trait is a very large x-height (6 of 8
rows at 10 px); none reaches it, and DejaVu Sans Mono (Bitstream Vera Sans
Mono, a Monaco-like design) has the largest x-height and cap height of the
set. Noto Sans Mono is a close second and would keep one family; it is the
fallback if the owner prefers a single family.

## 4. The pick

- **System: Noto Sans Regular and Bold** (static TTF, version 2.015 as
  packaged by Fedora from notofonts/latin-greek-cyrillic, 621 KB and
  631 KB). OFL-1.1. Mean width error 1.4 % (regular), 2.0 % (bold); cap
  and x rows identical to Lucida Grande's at 14, 13 and 11 px; also covers
  Latin, Greek and Cyrillic, and the menu-key glyphs come from fallback.
- **Mono: DejaVu Sans Mono** (2.37, 341 KB). Bitstream Vera + Arev
  licences (permissive, redistributable).
- Vendored in `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/Fonts/` with their licence texts; recorded in
  `LICENSES.md`.

## 5. Caveats

- Ink width is measured with grayscale, unhinted rendering (Otorongo's
  current default) against Jaguar's ATS rendering. Errors of one pixel are
  within the noise of the threshold.
- Darkness (stroke weight) was judged by eye only: Noto Sans Regular is a
  touch lighter than Lucida Grande at 11 px. Revisit with `refcheck` once
  the text crops are compared pixel to pixel (P1.18/P1.19).
- Lucida Grande's lowercase is more open and its bold is relatively
  narrower; no candidate reproduces its letterforms. This is a metric and
  colour match, not a lookalike.
- **The owner approves the pick** before it is relied on in Phase 3.
