# refcheck tolerances

These are the bars `otorongo-refcheck` judges a render against
([REFERENCE-SCREENS §2](../docs/REFERENCE-SCREENS.md) step 4). They are
defaults in `RefCheckCore.Tolerances`; change them here and there
together, and say why.

| Check | Bar | Unit | Why |
|---|---|---|---|
| Geometry | **0 px** | pixels at 1×, along each requested scan line | Positions, sizes and spacing must match exactly. |
| What counts as an edge | luma step **≥ 24** between neighbours | Rec. 709 luma, 0–255 | Ignores pinstripe and gradient steps (a few levels each) and catches control rims and text strokes. |
| Edge pairing | within **3 px** | pixels | Pairs a reference edge with the nearest render edge. Unpaired edges are reported as missing or extra. |
| Colour, flat fill | **ΔE ≤ 2.0** | OKLab Euclidean distance **×100** | About one just-noticeable difference. For scale: +16 levels of red on mid-grey is ΔE 2.4, and white against black is ΔE 100. |
| Colour, on a gradient | **ΔE ≤ 3.0** | OKLab ×100 | A sample a pixel off along a steep gradient changes more than a fill does. Mark these samples `g`. |
| Extra or missing content | any 4-connected region of **≥ 4 px** whose pixels differ by **> 48** in some channel | pixels; 0–255 per channel | Finds a shadow, border, gloss, icon or label one image has and the other lacks. |

Masks (`--mask`, recipe `masks`) remove rectangles from the colour,
region and edge checks. Use them for text drawn in a substitute font (Lucida
Grande is not shipped), and record each one as a deviation.

Images are flattened over white before comparison. The references are
opaque; a render's transparent pixels mean "nothing painted".
