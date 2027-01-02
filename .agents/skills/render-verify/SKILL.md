---
name: render-verify
description: >-
  Use this skill whenever modifying visuals, shaders (.wesl), lighting, atmosphere,
  car materials, roadside geometry, vegetation, or HUD in SimRacingWorld to build,
  capture headless GPU screenshots at reference camera spots, inspect them visually,
  and verify mesh/instance counts and performance.
---

# Visual & Performance Verification Runbook (`game_engine`)

Always visually inspect rendered frames after graphics changes — compiling cleanly is not enough to catch black-crushed shadows, blown-out car parts, fog washout, or HUD overlaps.

## 1. Fast Compile Check (Sandboxed)

Run before linking to catch Rust errors in ~3 s:

```powershell
cargo check -p world_gen -p game_engine -p exporters --tests
```

## 2. Reference Screenshot Captures (Outside Sandbox)

`game_engine` embeds a built-in headless screenshot harness (`crates/game_engine/src/shot.rs`) that warms up shadows, flora LODs, and the 5-face reflection camera (`WARMUP = 7`) before saving a PNG.

Run with `BypassSandbox: true` (needs MSVC `link.exe` and GPU Vulkan access). Save images to the conversation artifact directory `<artifactDir>` so they can be inspected via `read_file` and embedded in a Markdown carousel.

### Standard Reference Shots

1. **Asphalt countryside + stone wall + HUD + sky clouds** (`demo.rallyproj`):
   ```powershell
   cargo run -p game_engine -- --quality high --time 4.5 --screenshot <artifactDir>\shot_asphalt.png
   ```
2. **Tight asphalt bend (inside-apex gravel spill + worn edge lines + guardrail + wall)**:
   ```powershell
   .\target\debug\game_engine.exe --quality high --at 1650 --time 4.0 --screenshot <artifactDir>\shot_bend.png
   ```
3. **Gravel section + sunlit dust plume + weathered guardrail + rocky bank**:
   ```powershell
   .\target\debug\game_engine.exe --quality high --at 2250 --time 7.0 --screenshot <artifactDir>\shot_gravel.png
   ```
4. **Alpine vista + mountain aerial perspective (`examples/alpes.rallyproj`)**:
   ```powershell
   .\target\debug\game_engine.exe --project examples\alpes.rallyproj --quality high --at 400 --time 7.0 --screenshot <artifactDir>\shot_alpes.png
   ```

5. **Pre-race drone flyovers** (`flyover.rs`; seconds into the tour: 0–9 wide view, then one shot every ~7 s):
   ```powershell
   .\target\debug\game_engine.exe --quality high --flyover 12.5 --screenshot <artifactDir>\shot_flyover.png
   ```

> Tip: Once `cargo run` has compiled `target\debug\game_engine.exe`, call `.\target\debug\game_engine.exe` directly for subsequent shots (~20 s each, zero recompile).

> Before/after comparisons: never capture while a build is running. Shadow maps can still be incomplete when the image is saved, which looks like a lost shadow.

## 3. Mandatory Visual Inspection Checklist

Open every generated PNG with `read_file` (`MediaResolution: "high"`) and verify:

- **Shadows & exposure**: Are deep crevices (under car, stone wall, forest canopy) rich and detailed without clipping to pure `#000000`?
- **Car materials**: Are the rear wing and diffuser crisp dark carbon/black (never white/sky-washed)? Is the chassis grounded by `GroundShade` without floating?
- **Road & verges**: Is foreground asphalt crisp (no fog washout)? Are edge lines worn/cracked, gravel edges jagged via `height_lerp`, and apexes dirty on inside bends?
- **HUD**: Is the top-left stage title readable over bright clouds with clean spacing before the top progress bar? Are pace-note boxes crisp without excessive neon glow?
- **Perf log sanity**: Check stdout lines:
  - `rebonds de lumière calculés en ... s` (expected `~0.1–0.2 s`)
  - `monde prêt en ... s : N maillages, M instances` (watch for unintended spikes in mesh or instance count)
  - No WGSL/WESL shader compilation errors or warnings.
