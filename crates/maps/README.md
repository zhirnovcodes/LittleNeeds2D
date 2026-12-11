# maps (crates/maps)

Per-texel buffers of the world and the position hash. Filled by tile-phase passes, with one writer per texel at any time. No clock of its own: systems run in `FixedUpdate`.

## Geometry

- World: `WorldSize { w, h }` in texels, default `WorldSize::V0` = 256 x 160. Each side a multiple of 16, at most 4096.
- Row-major: `i = y * w + x`, row 0 first. y grows down (D8).
- Footprint: `side(size) = max(1, ceil(size))` texels per side, centred; even sizes extend right and down. `footprint(pos, size, ws)`.
- Tiles are 16 x 16. Write window = tile grown by `MARGIN = 8`, clipped to the world.

## Resources

| Resource | Written by | Read by |
|---|---|---|
| `WorldSize` | plugin | all |
| `ColorMap` (4 layers: `rgba` + `mask`) | `color_map_fill_system` every tick | vision, needs, game, host |
| `ComfortMap` (Ground, Crowd) | `comfort_map_fill_system` | stats |
| `DensityMap` (Ground, Crowd) | physics (not filled here) | physics, pathfinding |
| `PushOutMap` (Ground, Crowd) | physics (not filled here) | physics |
| `PositionHash` (Ground, Crowd only, D4) | `position_hash_system` every tick | actions, physics, host |
| `StaticBase` (baked statics: colour, comfort, density, version) | `static_bake_system` (colour, comfort); physics (density) | fills |
| `FillMode` (`Phased` default, `Plain`) | host, tests | fills |
| `MapsMetrics` | fills, hash | host, example |

## Components

- `ComfortSource(f32)` (constructor clamps to -1..=1). LowerGrass sources write the Ground map, HigherGrass the Crowd map (D5).
- `MapStatic` (never moves; baked into `StaticBase`, still hashed).

## Systems and sets

| Order | System | Set | Runs |
|---|---|---|---|
| 1 | `static_bake_system` | `MapsSet::Bake` (TickSet::Physics) | when `statics_changed` |
| 2 | `position_hash_system` | `MapsSet::Hash` (TickSet::Physics) | every tick |
| 3 | `color_map_fill_system` | `MapsSet::Color` (TickSet::Behaviour) | every tick |
| 4 | `comfort_map_fill_system` | `MapsSet::Comfort` (TickSet::Behaviour) | `every_ticks(comfort_every, offset)` or when `base_version_changed` |

`MapsPlugin { size, comfort_every: 15, comfort_offset: 0 }` needs core's `CorePlugin` first. Physics runs after `MapsSet::Hash` in the same tick (density bake and the rest).

## Fill rule

Entities are binned by centre texel into tiles. An entity whose write (footprint, plus 1 texel for comfort) leaves its owner's window goes to `TileBins::oversize`, painted serially first. The rest are painted in four phases by tile parity, so two tiles of one phase never share a texel. `TileWriter` asserts this in debug builds.

Colour: within a layer, last writer wins; the mask ORs every entity's bucket. Comfort: footprint gets the value, its 1-texel ring gets half, sums are stored raw and `ComfortMap::read` clamps to -1..=1.

## Position hash

Per collision layer: entries (one per entity, centre texel clamped into the world), `slots` (entry indices sorted tile-major by cell), `off` (one start per cell plus sentinel), `big` (footprints reaching more than 8 texels from the centre). `cell(x, y)` returns entry indices. `query_rect(rect, out)` returns every entity whose footprint intersects `rect`, each once.

## Testkit (feature `testkit`)

`testkit::spawn_random(world, ws, n, seed)` (random entities plus 3 oversize ones) and `testkit::drift_system` (host-only motion). Not part of the simulation.

## Tests

`cargo test -p maps --release`: `tests/m1_m7.rs`. The `testkit` feature is enabled for tests through a dev-dependency on this crate, so M4 runs in plain `cargo test`.

## Example

`cargo run -p maps --release --features testkit --example run -- --entities 2000 --seed 7 --ticks 300` prints JSON lines only.
