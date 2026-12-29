# Resume

Branch `claude/busy-dirac-uh2vli`. Never merge to `main` or tag without the user's approval.
Older notes, Windows setup and known pitfalls: [docs/REPRISE.md](docs/REPRISE.md).

## Status

The four visual lots are merged here, but **the merged tree has never been compiled**. Start with:

    cargo check --locked -p game_engine -p editor_app
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked

Likely trouble spots: `game_engine/src/{lib,scene,loading}.rs`, where conflicts were merged by hand.
Last version whose `world_gen` and `exporters` tests passed after merging: `e6a4623`.

| Lot | In the branch | Left to do |
|---|---|---|
| Trees | Branching species, foliage sheets, baked impostors, undergrowth, foliage material | Judge in game, tune, measure FPS |
| Ground, light | Per-pixel ground blending, gravel ruts, corrected orthophoto | Snowy summits visible tens of km away, shadows less black, sun presets, captures |
| Props, car | Spectators behind tape, service area, valley props, rocky outcrops, facades, wider car, mud, Sculta car parts | Check in game, budgets |
| HUD, pause menu | First compiling state only | Compare with the mockups, finish every widget and menu entry, captures |

Stopped mid-edit, unverified, saved as patches (`git apply --3way docs/wip/<name>.patch`):
`trees.patch` and `ground.patch`. Review them first, then delete `docs/wip/`.

## User requests to respect

- HUD like the mockup: stage/split/time/delta/position (top left), progress bar with splits, pacenote
  cards, minimap with contours and grip (top right), tyre temperatures and gauges (bottom left),
  tachometer, hybrid boost and fuel (bottom right). Real simulated values only.
- Pause menu like the mockup: resume, restart, options and audio, controls, photo mode, telemetry and
  leaderboard, quit; live standings; tyre state; input hints. No dead buttons.
- The two mockups are not in the repository: ask the user for them again.
- Scene target: tall layered spruces, spectators behind red and white tape, rocky banks, rutted
  gravel, muddy modern rally hatchback, blue mountains. Trees were judged very ugly before this work.
- Original names and design: no real brands or drivers.
- Real Alpine summits must be visible on the horizon.
- `AC_TIME_1` stays in A → B Assetto Corsa exports.
- Sculta is authorised (`node <sculta clone>/bin/sculta.mjs`); sources in `world_gen/assets/models`.
- Do not wait for CI. Push small steps often: the user tests in parallel. Keep messages very short.

## Tips

- Never build `game_engine` in release just for captures: thin LTO takes over 10 minutes. Use dev.
- Fast visual check: `cargo run --release -p world_gen --example preview -- <dir> <filter> [project]`.
- No more than two agents compiling at once on 4 cores.

## Never tested

ksEditor and Assetto Corsa, a real Android device, the editor's automatic download before `F5`,
the Satellite background, and imagery outside France.
