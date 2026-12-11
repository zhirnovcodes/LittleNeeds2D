# vision (crates/vision)

Near-sighted vision: each creature reads the full-resolution colour presence masks in a circle of `range` texels around itself, skipping the texels its own body covers. For each target it counts matching texels and keeps the nearest one. Grass hides what lies beneath it (`ColorMap::seen_mask`). A creature is scanned once every `VisionConfig.every` ticks (15 by default), spread over the ticks by entity index. Writes `VisionResult` only; never moves a body. Design: `Documents/crates/vision.html`.

## Systems and sets

`VisionSet::Scan` runs in `TickSet::Behaviour`, after `MapsSet::Color`: `attach_system` (gives a `VisionResult` to a creature on its first `NearSightedVision`) then `scan_system` (the circle scan, `par_iter_mut`, sets `tick`).

## Contract

- A creature needs `Transform2`, `NearSightedVision { range, groups }`, `VisionTargets` (up to 8 `VisionTarget { mask, group }`).
- `VisionResult { hits, scanned, tick }` on the creature: `hits[i]` answers target `i` (`count`, `nearest` texel, `dist` in metres, `f32::INFINITY` when none). Targets whose group is not read stay at count 0.
- `range` is in texels (1 texel = 0.1 m). The view is a plain circle with no facing.
- `VisionConfig { every }` (tunable), `VisionMetrics { scans, texels, scan_ms }` (display only, this tick).
- `scan::View`, `scan::scan` and `scan::in_view` are the pure scan, usable without ECS.

## Tests and example

`cargo test -p vision --release`: `tests/v1_v7.rs`.
`cargo run -p vision --release --example run -- --creatures 2000 --ranges 10,20,40 --ticks 150`: JSON lines only, one per range.
