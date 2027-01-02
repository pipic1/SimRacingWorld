# Nightly report: visual / performance loop

Branch `nightly/visual-perf-loop` (pushed as `claude/sweet-ritchie-09avhb`), 6 iterations, one commit each.

**How to read the numbers.** Nothing here was measured on a real GPU. The renders ran on a CPU
software rasteriser (llvmpipe, 960x540, quality `high`). Costs are structural: entities and triangles
submitted per pass, as reported by the new `--audit` option. They do not translate directly to FPS.
Visual scores are my own judgement of the captures.

## 1. Executive Summary

### Structural cost, baseline vs final

Demo stage, "road" view, quality `high`:

| Pass | Baseline | Final | Change |
|---|---|---|---|
| Main camera, triangles | 1,188 k | 972 k | -18 % |
| of which ground | 501 k | 273 k | -46 % |
| Sun shadows for the main camera, triangles | 2,001 k | 1,705 k | -15 % |
| Reflection camera, triangles | 1,167 k | 767 k | -34 % |
| Sun shadows for the reflection camera, triangles | 2,086 k | 477 k | -77 % |
| Sun shadows for the reflection camera, entities | 6,656 | 788 | -88 % |
| **Average per frame, triangles** | **4,816 k** | **3,299 k** | **-31 %** |
| **Average per frame, entities** | **13,498** | **10,334** | **-23 %** |
| Whole world, triangles | 7,972 k | 8,630 k | +8 % (memory) |

"Average per frame" counts the reflection camera every other frame, as in `high`, and leaves out the
depth prepass. Same average on other views: alpes mountain road -31 % triangles, alpes village edge
-25 %.

Shaders, estimated by reading the code: a road pixel beyond about 10 m needs roughly 40 % fewer
procedural samples. Ground under an aerial photo reads grass once instead of twice.

### Visual scores (/10)

| Criterion | Baseline | Final | Main reason |
|---|---|---|---|
| Lighting / Contrast | 6 | 7 | Night scenes no longer flooded in red, soft headlight edges |
| Road & Shoulders | 5 | 7 | Slate-grey worn asphalt, thin broken joints, overgrown verges |
| Terrain & Embankments | 5 | 5.5 | Less saturated meadow; shapes unchanged |
| Vegetation & Props | 5 | 6.5 | Overlapping tall grass, no more dots on trees |
| Real-World Fidelity | 5 | 6.5 | The golf-course look is gone |
| **Mean** | **5.2** | **6.5** | |

### Reference used

Fallback mode. Street View was tried once and refused by the network policy of this environment.
I used the Auvergne / Chaine des Puys description, the reference image already in the repository and
one IGN aerial photo of the stage area.

### Checks

`cargo check -p world_gen -p game_engine -p exporters --tests` passes. The 122 tests of those three
crates pass, including 4 new ones (decimation, level transitions, dropped shadow cascades).
`Cargo.lock` is unchanged and no external asset was added. `editor_app` was neither changed nor built.

## 2. Master Summary Table

| Iter | Category (Perf / Visual) | Task Accomplished | Status (Kept / Reverted) | Est. Perf Impact | Visual Gain | Confidence (High / Med / Low) |
|---|---|---|---|---|---|---|
| 0 | Tooling | `--audit` (cost per pass) and `--also` (several views per load) | Kept | None in game | None | High |
| 1 | Perf | Shadow passes: reflections limited to 2 cascades, mirror to 3, single car shadow mesh, no shadow from hedges beyond 120 m | Kept | Main shadows -15 % triangles; reflection shadows -77 % | None (equivalent images) | High |
| 2 | Visual + Perf | Worn slate-grey asphalt, 1 cm broken joints; fine detail computed only where visible | Kept | About -40 % samples per road pixel beyond 10 m | Strong | High |
| 3 | Visual | Unmown verges, seeded grasses, desaturated meadow | Kept | +1 % camera triangles, no extra draws; some extra alpha-tested overdraw near the road | Strong | High |
| 4 | Perf | Distant ground decimated at two levels; duplicate texture reads removed | Kept | -19 % camera triangles, -25 % in reflections | None (equivalent images) | High |
| 5 | Visual | Level-of-detail transitions blended by the TAA | Kept | Near zero | Medium to strong: no more dots on trees | High on stills, Med in motion |
| 6 | Visual | Rear lights scaled to night exposure, headlights with a gradual edge | Kept | Same lights, no shadows; headlight cones cover more pixels | Strong at night, none by day | High |

## 3. Reverted / Abandoned Ideas

No iteration was reverted as a whole. These ideas were dropped or corrected on the way:

- **Casting only the outer faces of the car body** (iter 1, corrected before commit). With a low sun,
  light went through the body and streaked its shadow. One double-sided caster fixes it for half the
  original cost.
- **Sparse verge grass** (iter 3, first try). At half the final density, the tufts looked isolated on a
  lawn. Density was doubled.
- **Merging ground vertices on a coarse grid** (iter 4, rejected on paper). Banks would have shifted by
  one to two metres, leaving walls and guardrails floating. Replaced by edge collapse with an error limit.
- **Using `meshopt` in the engine** (iter 4). It is only a tool dependency today, and adding it would
  have changed `Cargo.lock` and brought C++ into the game build.
- **New Sculta props.** Not attempted: roads, grass and transitions were more visible flaws.

## 4. Remaining Gaps vs AAA for next session

1. **Measure on the RTX 5070**, before and after: open road, forest, village, night. Watch the verge
   grass overdraw (`SWATHS` in `flora.rs`) and the headlight cone (`outer_angle` in `car.rs`) first.
2. **Check in motion**: level transitions, and the switch of distant ground at 210 m and 480 m. Only
   still images were checked.
3. **Hedges** are still boxy and remain the largest group of entities in the shadows (about 1,800 in the
   last cascade). Merging the middle level per cell would help both.
4. **Distant hills** are smooth and bare where the aerial photo shows dark woods.
5. **Some tree crowns** are sparse or oddly shaped up close, notably the tall pines.
6. **Haze in front of forests** turns brown by day; it should lean to blue.
7. **Dirt shoulders** are still an even beige band: ruts, puddles and gravel build-up are missing.
8. **Headlights** have neither shadows nor a real beam pattern (already in `docs/TODO_LUMIERE.md`).
9. **Village centres** were not reviewed: only the edge of the alpes village was captured.
