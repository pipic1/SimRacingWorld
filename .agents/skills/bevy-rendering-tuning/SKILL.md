---
name: bevy-rendering-tuning
description: >-
  Use this skill when adjusting lighting, AgX/ACES color grading, fog, shadows,
  volumetrics, camera dynamics, car paint/mud/reflection shaders, dust/debris
  particles, or HUD styling in SimRacingWorld (Bevy 0.20.1).
---

# Bevy 0.20.1 Rendering & Look-Dev Guide

## Module Map (`crates/game_engine/src/`)

| Area | Key Files | Notes |
| :--- | :--- | :--- |
| Tonemapping, grading, camera, motion blur, SSAO, volumetrics | `camera.rs`, `exposure.rs`, `settings.rs`, `film.wesl` | `Tonemapping::AgX` is default (`settings.aces = false`). `OPEN_AGX = 0.30`, `DEEP = 1.25`. |
| Soft sun shadows | `shadow.rs`, `shadow.wesl` | Patches Bevy's `shadows.wesl` at load; used by cameras with `ShadowFilteringMethod::Temporal` (`High`+). |
| Foliage colour and self-shadowing | `crown.rs`, `leaf_light.wesl` | Leaf albedo grading, baked crown occlusion, distance self-shadow. |
| Sun, cascades, IBL, bounce, fog, vista ring | `scene.rs`, `sky.rs`, `bounce.rs`, `clouds.rs` | 4 shadow cascades on `High` (185 m, first bound 8.5 m) & `Ultra` (240 m). |
| Car body, livery, real-time reflections, mud, chassis AO & roll/pitch | `bodywork.rs`, `livery.rs`, `car.rs`, `gloss.rs`, `gloss.wesl`, `mud.rs`, `mud.wesl` | `GlossMaterial` films 5 faces around car (`Watcher`). `BodySpring` adds visual roll/pitch with hub lift compensation. |
| Dust plumes & gravel clods | `dust.rs`, `soft.wesl`, `debris.rs` | Single-draw-call CPU-sorted billboard mesh (`dust.rs`) + soft depth fade & Henyey-Greenstein solar scattering (`soft.wesl`). |
| HUD styling & layout | `hud/kit.rs`, `hud/mod.rs`, `hud/glyph.wesl` | Panels: `rgba(13, 18, 26, 0.86)`, `BorderRadius::all(px(6.0))`, dark `BoxShadow`, no harsh border. |

## Hard Guardrails

1. **`ColorGradingSection` safety**:
   - Keep `lift: 0.0` and `contrast: 1.0`. Negative `lift` or `contrast > 1` in linear HDR crushes shaded forest/asphalt straight to `#000000`.
   - Deepen shadows safely using multiplicative `shadows.gain` (`0.85–0.92`) and balanced `ambient` (`~1.15–1.25`) vs `sun.illuminance` (`sky.sun_lux * 1.15`).
2. **Car `StandardMaterial::clearcoat` prohibition**:
   - Never turn on Bevy's built-in `clearcoat` on `paint` or `finish.paint` (`car_aero`): it reflects the unoccluded sky cubemap even under tree canopy and turns dark carbon parts bright white.
   - Body roughness and occlusion come from the livery ORM texture (`livery.rs`); keep the face reflection low (`~0.045`) or the sky washes the paint grey. Elsewhere tune `perceptual_roughness` (`0.42+` on dark carbon aero) and `around.coat(mat, face, soft)` in `car.rs` / `gloss.wesl`.
3. **Fog start distance**:
   - Clear/light-haze days (`sky.fog_density < 0.0015`) must use `FogFalloff::ExponentialSquared { density: sky.fog_density.max(0.00068) }` so foreground tarmac (< 50 m) never looks milky.
4. **Performance levers (> 0.5 ms GPU budget)**:
   - `VolumetricFog` steps: keep `16` on `High`, `24` on `Ultra`, disabled in `Cockpit`/`Bumper`.
   - Both come from `camera.rs::shafts`, with `jitter` (meters) close to one step so TAA hides the slices. Density lives in `Sky::mist` (dry at noon, humid when the sun is low): raising it at noon washes out every background.
   - Terrain shadows on `High` come from the shadow-only mesh in `umbra.rs`, not from the visible terrain.
   - Exposure also follows terrain and cloud shade (`REGAIN`) and closes slightly when facing the sun (`DAZZLE`); low sun warms the white balance along the daylight locus (`DUSK`, temperature and tint together).
   - Keep `GroundShade` two-stage blob AO (`car.rs::shade()`) as the primary chassis grounding shadow so `ScreenSpaceAmbientOcclusion` can stay `Medium` on `High`.
   - Keep `assets.rs` texture formats intact: `albedo` = `Rgba8UnormSrgb`, `orm` & `normal` = `Rgba8Unorm`.

## Verification

After tuning, activate the `render-verify` skill and visually compare before/after screenshots.
