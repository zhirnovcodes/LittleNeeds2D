# ln_core (crates/core)

Bottom tier of Little Needs 2D. Units, layers, colour buckets, shared ids, need curves, Bevy-clock helpers and the fast RNG. No renderer.

## Resources inserted by `CorePlugin { seed }`

| Resource | Notes |
|---|---|
| `Time<Fixed>` | `from_hz(30)`, the sim tick |
| `Time<Virtual>` | max_delta = 8 ticks of sim time (8/30 s), speed-independent |
| `SimSpeed` | default `X1`; applied to `Time<Virtual>` when changed |
| `SimControl` | `paused`, `steps`; `step()` pauses and queues one tick |
| `SimTick(u64)` | ticks completed; incremented in `FixedFirst` |
| `SimStats` | display only: `ticks_last_frame`, `achieved_speed`, `cap_hit` |
| `FrameTicks` | internal counter for `SimStats` |
| `RngSeeder` | hands out generators; `Local<SimRng>` uses it through `FromWorld` |

## Schedules and sets

- `PreUpdate`: `apply_controls` (speed, pause, step).
- `FixedFirst`: `count_tick`.
- `FixedUpdate`: `TickSet::{Physics, Behaviour, Post}`, chained. Every simulation system lives here.
- `Last`: `measure_speed`.

`CorePlugin` needs Bevy's `TimePlugin` added first; hosts and tests use `App::new()` with `TimePlugin`.

## Components

- `Transform2 { pos: Vec2 (metres), size: f32 (texels), layer: Layer }`
- `Render` (private fields; bucket computed in `Render::new`)

## Time rules

- Simulation systems run in `FixedUpdate` and read `Res<Time>` (the fixed clock) or `SimTick`. Never `Time<Real>`.
- Rates per sim second: `DT` (1/30 s), `n * DT` for every-n systems, `ChancePerSec::new(p, n)`.
- Intervals in ticks: `every_ticks(n, offset)`, `in_slice`, `secs_to_ticks`.
- Speed and stats are read by hosts and UI only.

## Random numbers

Each system owns a generator: `fn sys(mut rng: Local<SimRng>, ...)`. No shared generator resource. For threads later: `let base = rng.next_u64();` then `SimRng::derive(base, entity.index())`. A seed exists only to rerun a failing test; runs are not reproducible.

## Layers and colours

- `Layer { Ground, LowerGrass, Crowd, HigherGrass }`; `LayerGroup { Lower, Higher }`.
- Colour buckets: 7 hue columns plus 1 grey column, times 4 brightness rows = 32 buckets. `bucket_of(Rgba8)`, `ColorMask` (one bit per bucket), `ColorRange::to_mask()`.
- Positions and sizes: `to_texel` (floor(pos * 10), y grows down), `footprint_side`.

## Shared types

`ActionId`, `Decision` (component), `VisionHit`, `VisionResult` (component), `Curve` (2 to 8 points, `linear()`, `square()`).

## Tests

`cargo test -p ln_core --release`: `tests/clock.rs` (C1 to C3), `tests/rng.rs` (C4 to C5), `tests/color.rs` (C6 to C7), `tests/curve.rs` (C8).
