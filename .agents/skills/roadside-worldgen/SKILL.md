---
name: roadside-worldgen
description: >-
  Use this skill when modifying road shaders (3-zone asphalt/gravel/grass height-blending,
  worn edge lines, inside-apex dirt), road cross-section geometry (camber, swale/ditch),
  roadside vegetation tiers, 3D pebbles, guardrails, rally tape, or distant vista meshes
  across world_gen and game_engine.
---

# Roadside, Terrain & Rally Scenery Guide

## Architecture Map

### 1. Road & Terrain Shaders (`crates/game_engine/src/`)
- **`tarmac.rs` & `tarmac.wesl`**: `TarmacMaterial = ExtendedMaterial<StandardMaterial, Tarmac>` applied to `MaterialId::Asphalt` (when `quality > Low`).
  - Exposed uniform `TarmacParams` (`@binding(100)`):
    - `road.x`: half-width (m), `road.y`: wetness `[0..1]`, `road.z`: gravel shoulder band fraction (`~0.18–0.26`), `road.w`: edge noise amplitude (`~0.14–0.20`).
    - `edge.x`: white line wear `[0..1]`, `edge.y`: gravel roughness (`~0.93`), `edge.z`: `height_lerp` sharpness (`~0.11`, lower = sharper jagged bite), `edge.w`: inside-apex dirt spill (`~0.28`).
  - 3 zones on `d_norm = abs(across) / half`:
    - **Zone 1** (`0.0 → ~0.76`): asphalt + worn/cracked white edge lines (`line_center = half * clamp(0.95 - shoulder_w, 0.68, 0.88)`).
    - **Zone 2** (`~0.76 → ~0.92`, pulled inward by `apex_cut = 1.0 - in.color.a`): dry earth/gravel PBR with `height_lerp` and pebble normal perturbation.
    - **Zone 3** (`~0.88 → 1.0+`): ragged grass/moss creep into shoulder.
  - Keep texture sample count constant (do not add extra samplers to `tarmac.wesl`; derive gravel/wear detail from existing maps + ALU noise/Worley).
- **`ground.wesl`**: Blends terrain + road shoulders (`roadside()`) using tight height-blending between dirt, scree, and meadow so the shoulder mesh outside `d_norm = 1.0` matches `tarmac.wesl`.
- **`tape.rs` & `tape.wesl`**: Animated red/white rally tape (`Chunk.is_tape` in `loading.rs` / `scene.rs`), pinned at stakes (`uv.x = 0` and `1`, flutter driven by `sin(fract(uv.x) * PI)`).
- **`foliage_light.wesl` & `assets.rs::merge_instance_tinted`**: Per-tree world-space macro hue/value variation + zero-GPU-cost per-instance vertex tinting on merged foliage/hedge cells.

### 2. Road Cross-Section & Curvature (`crates/world_gen/src/`)
- **`path.rs`**:
  - `Section.crown = 0.014` (~3–4 cm center camber).
  - `SWALE`: 12–13 cm drainage dip along rural `Grass`/`Gravel` shoulders expressed as a fraction of `shoulder` (keeps `extra()` unchanged so walls/barriers/buildings don't shift; zeroed at intersections via `node.ditch`).
- **`road.rs` & `geom.rs`**:
  - Computes signed spline curvature per node; writes `1.0 - apex_cut` into asphalt vertex alpha via `MeshData::push_fan_rgba`.
  - When `self.verges.is_some()` (Bevy engine), `Band::Line` stays `MaterialId::Asphalt` so `tarmac.wesl` renders worn height-blended lines (saving ~38 static meshes). Keep `self.verges.is_none()` emitting `WhitePaint` for Assetto Corsa export compatibility.

### 3. Vegetation Tiers, Pebbles & Props (`crates/world_gen/src/`)
- **`models.rs`**: Grass archetypes (`grass_a..f`, `grass_dry` short dry edge tufts, `grass_wall` tall dark wall-anchoring tufts) and pebbles (`stone`, the lightest LODs of the single rock in `rocks.rs`).
- **`flora.rs::verges()`**:
  - `0–20 cm` from asphalt edge (`margin = -0.1`): sparse short `grass_dry` tufts on gravel lip.
  - `20 cm–1 m`: varied `grass_a`/`b`/`d` (`scale 0.45–1.35`, full random yaw).
  - Wall/hedge base (`site.barrier(p) ∈ 0.06..0.62`): denser, taller `grass_wall`/`grass_c`/`fern`.
  - Gravel shoulder band: 3D pebbles (`stone`, `scale 0.032–0.095`).
- **`barriers.rs` & `textures.rs::metal()`**: Weathered galvanized steel W-beam guardrails (shaded vertex profile, `metallic ~ 0.82`, `roughness ~ 0.45`).
- **`scenery.rs`**: Embankment rally tape with span UVs `[t0..t1]` and spectators behind bends.

## Verification

1. `cargo check -p world_gen -p game_engine -p exporters --tests`
2. Run `render-verify` on both the straight wall shot (`--time 4.5`) and the tight bend shot (`--at 1650 --time 4.0`).
