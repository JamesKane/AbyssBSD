# refcheck: finder-toolbar

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`
- Render: git `2c37412+dirty`
- Size: 643×451
- Differing pixels: 0.05 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 43: edges moved (47→48, 48→49, 49→50, 51→52, 80→79, 98→96)
- geometry: row 43: extra edges in the render at [30, 40, 43, 81, 83, 86, 88, 91, 93, 100]
- geometry: column 41: edges moved (43→44, 44→45)
- geometry: column 41: edges missing in the render at [45, 46]
- geometry: column 41: extra edges in the render at [32, 41, 52]
- geometry: column 90: edges moved (33→32, 53→52)
- geometry: column 90: extra edges in the render at [41, 44]
- content: 36 px differ in 37,39,14,15 (extra or missing)
- content: 7 px differ in 33,47,4,4 (extra or missing)
- content: 6 px differ in 87,32,6,1 (extra or missing)
- content: 6 px differ in 48,35,3,4 (extra or missing)
- content: 6 px differ in 88,52,6,1 (extra or missing)
- content: 5 px differ in 45,41,3,3 (extra or missing)
- content: 4 px differ in 85,33,3,2 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 43 | 14→14 31→31 33→33 35→35 36→36 39→39 41→41 44→44 45→45 46→46 47→48 48→49 49→50 51→52 53→53 80→79 84→84 87→87 89→89 92→92 94→94 97→97 98→96 102→102 629→629 | [] | [30, 40, 43, 81, 83, 86, 88, 91, 93, 100] |
| row 60 | 629→629 | [] | [] |
| row 88 | 14→14 629→629 | [] | [] |
| column 41 | 1→1 22→22 23→23 33→33 34→34 42→42 43→44 44→45 53→53 54→54 55→55 78→78 79→79 98→98 99→99 158→158 159→159 161→161 162→162 163→163 164→164 165→165 413→413 428→428 | [45, 46] | [32, 41, 52] |
| column 90 | 1→1 22→22 23→23 33→32 34→34 42→42 45→45 53→52 54→54 55→55 78→78 79→79 98→98 99→99 113→113 114→114 116→116 117→117 130→130 131→131 132→132 134→134 135→135 149→149 150→150 152→152 153→153 154→154 158→158 159→159 160→160 162→162 163→163 164→164 192→192 193→193 196→196 201→201 202→202 203→203 204→204 205→205 206→206 207→207 208→208 209→209 210→210 211→211 213→213 214→214 215→215 217→217 218→218 219→219 220→220 222→222 223→223 224→224 226→226 227→227 228→228 230→230 233→233 234→234 237→237 245→245 246→246 250→250 251→251 252→252 277→277 278→278 279→279 283→283 309→309 311→311 312→312 315→315 316→316 318→318 319→319 320→320 328→328 330→330 335→335 337→337 364→364 365→365 368→368 369→369 370→370 371→371 372→372 373→373 378→378 379→379 387→387 388→388 393→393 394→394 395→395 403→403 404→404 406→406 408→408 413→413 428→428 | [] | [41, 44] |
| column 300 | 1→1 14→14 15→15 16→16 22→22 23→23 78→78 79→79 98→98 99→99 413→413 428→428 | [] | [] |
| column 213 | 1→1 22→22 23→23 26→26 27→27 29→29 30→30 32→32 33→33 35→35 36→36 38→38 39→39 41→41 42→42 44→44 45→45 47→47 48→48 50→50 51→51 53→53 54→54 56→56 57→57 59→59 78→78 79→79 98→98 99→99 328→328 329→329 337→337 413→413 428→428 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,24 | #ffffff | #ffffff | 0.00 |
| 300,26 | #e9e9e9 | #e9e9e9 | 0.00 |
| 300,60 | #ffffff | #ffffff | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 300,80 | #ffffff | #ffffff | 0.00 |
| 300,98 | #a3a3a3 | #a3a3a3 | 0.00 |
| 41,36 | #f4f4f4 | #f3f3f3 | 0.30 |
| 41,50 | #ffffff | #ffffff | 0.00 |
| 90,36 | #fafafa | #f9f9f9 | 0.30 |

## Regions that differ

- 37,39,14,15: 36 px
- 33,47,4,4: 7 px
- 87,32,6,1: 6 px
- 48,35,3,4: 6 px
- 88,52,6,1: 6 px
- 45,41,3,3: 5 px
- 85,33,3,2: 4 px

## Deviations (deliberate)

- toolbar item labels and icons (Computer, Home, …, Search field, View icons) masked: they belong to the toolbar items and the substitute font
- round Back/Forward buttons: Jaguar's ring is a soft 2 px band over a grey halo; ours is a 1 px ring with a faint halo and a blurred shadow, so edges on the ring sit 1-2 px off and up to ~70 px of the button differ
- glyph dots and arrowhead differ in antialiasing (Jaguar's are crisper and thinner)
