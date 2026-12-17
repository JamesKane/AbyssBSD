<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Window effects (PHASE6 S4): what is built, the budgets, what to bench

Code: `Packages/otorongo-windowserver/Sources/WindowServerCore/` (`EffectsMath.swift`
pure values, `Effects.swift` the engine, `Scene.swift` / `Stage.swift` the warp). Tests:
`EffectsMathTests` (no compositor) and `EffectsTests` (a headless WindowServer).
Written by the S4 agent; the owner runs the jail bench and updates PHASE6.

## 1. How it works

- **Visual only.** `minimized`, suspended, focus and the listing change at once, as
  before. An effect only draws the window on its way (`Toplevel.effect`). The window's
  real place, hit-testing and size never change, so an effect can be turned round part
  way (Tween.retarget) with no jump.
- **Driven by the frame clock.** The main display's scene calls `Stage.beforeLatch`
  (→ `Compositor.effectsTick`) with the vblank the frame is aimed at, before it latches.
  No timer, no sleep, no poll. With nothing running the call is two empty-array checks.
  The frame loop itself is unchanged (it already runs every vblank and presents on
  damage), so idle cost is zero beyond that.
- **A warp per scene node** (`Warp` in `SurfaceScene.nodeWarp`). The latch turns an
  entry into one rectangle (scale; a sheet's clip) or into horizontal strips (genie),
  each with its own `dst_box` and a sub-crop of the source (`src_box`). Damage and the
  frame signature already hash x/y/w/h/crop, so a warped frame redraws exactly what moved.
  Windows stay **live**: Exposé and the flights draw the real surface textures, not copies.
- **reduce-effects.** `OTO_REDUCE_EFFECTS=1` (any value but empty or `0`), or
  `WindowServer run|headless --reduce-effects 1`, or `compositor.effectSettings.reduce`.
  Every duration is zero and then **no effect is created**: a minimise hides at once, a
  sheet appears whole, a menu goes, Exposé opens and closes in its end state.
  `OTO_MINIMIZE_EFFECT=genie|scale` picks the minimise style (default `scale`).

## 2. What exists

| Step | Behaviour | Durations (`EffectSettings`) |
|---|---|---|
| 1. Scale minimise / restore | The window's nodes (surface, title bar, grip, shadow) scale and move to the Dock tile; restore is the reverse; either can be reversed mid-flight. | 250 ms, eased (smoothstep) |
| 2. Genie (option) | Per-strip squeeze toward the tile: strips 8 px high (≤ 48 per part), width and centre blend toward the tile, the leading edge goes first. Shadows are hidden during it. | same |
| 3. Sheet slide | An attached sheet (`attach`, edge 0/1) slides down from where it rests, clipped at its own top (the parent's title-bar edge). Its real place is final from the first frame. | 200 ms |
| 4. Menu fade | A closed popup's last picture and its shadow fade from opaque to clear. | 150 ms |
| 5. Exposé | F9 (configurable) scales every window of the pointer's display into a grid; hover outlines the slot and shows its title; a click picks (raise + focus, windows go home); Esc, F9 again or a click on nothing goes back. | 250 ms |

Keys: `OTO_EXPOSE_KEYS=F9,F3` (xkb key names) or `compositor.exposeKeysyms`; Esc closes.
While Exposé is up the pointer belongs to it: no client hears motion, buttons or scrolling.

## 3. Honest limits (what is an approximation or missing)

- **The Dock tile** is the Dock's own when it says: the Dock binds the standard
  `zwlr_foreign_toplevel_manager_v1` (a shell connection only) and sends `set_rectangle`
  for every window it can pair with the WindowServer's listing (application, title and
  minimised state, in order; a pairing the two lists disagree about is skipped, never
  guessed). A window not yet minimised is told the slot its minimised tile **will** take
  (one tile more, before the Trash), so the flight's aim is already the final tile. The
  WindowServer keeps the rectangle as an offset in the Dock's layer surface and resolves it
  when the effect starts; a Dock that has gone, or a zero rectangle, leaves the estimate
  (`MinimiseTarget.estimate`: the middle of the Dock surface's top edge). Not verified on a
  real session; the tests are `DockTargets`/`DockTileRectangleTests` (Dock side) and
  `MinimiseTargetTests` (over the wire).
- **The genie is strips, not a mesh.** The renderer draws axis-aligned boxes only (no
  shear, no per-vertex warp), so the funnel is stair-stepped at 8 px. A smooth genie needs
  a GLES mesh pass (a later GPU renderer).
- **A sheet only slides in.** Closing a sheet removes it at once (its surface is gone at
  unmap; the menu fade's buffer-keeping is not applied to toplevels). The clip assumes a
  normal buffer transform.
- **Exposé shows the windows of the pointer's display only**, not minimised windows, no
  desktop (F11) or application (F10) variants, no hot corners. Windows that open while it
  is up close it. The desktop is not dimmed (Jaguar has no Exposé; Ebb dimmed).
- **Menu fade** keeps the surface's last drawn texture; if the menu was never drawn by a
  frame there is nothing to fade and it closes at once.
- **Dock magnification and bounce** are the Dock's own (S5 owns the bounce); this step
  added nothing to the Dock or the menu bar.
- Hit-testing during a flight uses the window's real place (a restored window is
  clickable at full size while it is still small).

## 4. Frame budgets

Everything here must fit inside the existing frame contract (WINDOWSERVER-AND-SHELL §3):
C1 a complete frame every vblank, C6 animation never holds up input, effects start within
2 frames.

| Cost | Budget | Why |
|---|---|---|
| Tick, nothing running | 2 branches, 0 allocations | the common case |
| Tick, one window effect | ≤ 12 `setWarp` calls (shadow ×9, surface, title, grip), 0 allocations | `setWarp` is a compare and a store per scene; no arrays are made (`setWarp(on:)` walks the window's own fields) |
| Entries per genie window | ≈ (h/8 per surface) + 3 for the title: ~ 60 at 400 px; scene capacity 512 | strips fall back to one piece when `capacity - count` is short, never past the cap |
| Entries, scale / slide / Exposé | +0 (one piece per entry) | |
| Exposé hover | 4 fills + 1 label texture, made on a hover change (not per frame) | |
| Effect start / end | allocates (a small object, a title texture for Exposé's label) | once per effect, off the steady state |

The tick runs in the latch's thread before the latch; effect **end** calls `refreshArt`
(a texture upload if a title changed). That is the only allocation near the frame path.

## 5. What to bench (the owner runs these in the jail; none was run here)

New lanes for `tools/dev bench`, each at the existing 2σ gate, `--reduce-effects 0`,
pinning an effect with a long duration so it stays in flight (`Compositor.pinEffects`):

1. **E0 idle**: the ordinary latch p99 with the tick installed, no effect. Must equal the
   baseline within 2σ.
2. **E1 scale in flight**, 8 windows, one flying; **E2 genie in flight**, same; the latch
   cost p99 and missed flips.
3. **E3 Exposé open**, 12 windows, hover moving: latch cost p99; entries stay ≤ 512.
4. **E4 sheet slide**, **E5 menu fade**: latch cost p99 (both are one or ten nodes).
5. **Allocations**: `WindowServer bench-alloc` with an effect pinned in flight must stay at
   zero allocations per frame. **Not measured**: this is argued from the code, and the
   bench is the owner's.
6. **C6**: F9 → first frame with windows moving, in frames (`EffectsTests` checks the state
   change is immediate; the frame count needs the real display).

`oto-livescene --effect scale|genie|expose[:PROGRESS] [--hover N]` freezes an effect part
way and captures the real WindowServer's frame (`Packages/otorongo-windowserver`), for a
look; the ones used here are the only visual check, and there is no Jaguar reference
(see `refcheck/expose-composed.md`).

## 6. Tests

`swift test --scratch-path $S` in `otorongo-windowserver`: 245 tests (49 new), all under
a second each (the suite ran in about 4 s). `EffectsMathTests` is pure arithmetic (tween,
scale, genie strips, slide clip, Exposé's grid promises: no overlap, inside the area,
aspect kept, never upscaled, stable order, topmost slot). `EffectsTests` drive a
headless server: the scene applies warps and strips, minimise/restore/reverse/genie/
reduce, the real frame clock ticking an effect to its end, sheets, menu fade, Exposé's
open, hover, pick, Esc, F9 again, key change, no pointer for clients. Time is injected
(`effectsTick(now)`); one test runs a 20 ms effect on the real frame clock.
