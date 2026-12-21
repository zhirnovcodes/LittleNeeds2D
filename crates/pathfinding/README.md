# pathfinding (crates/pathfinding)

A* on a coarse nav grid of 4 x 4-texel nodes built from `maps`' `DensityMap`. Cost is 1 plus mean density; a node whose densest texel reaches `block_density` (20) is a wall; everything beyond the map edge is a wall. Produces paths only, never moves a body. Runs in `TickSet::Behaviour` on `FixedUpdate`. Design: `Documents/crates/pathfinding.html`.

## Systems and sets

`PathSet::Nav` (`build_nav_system`, refreshes rows `row % nav_every == tick % nav_every`, skipping the 64-cell chunks whose density has not changed since, from `DensityMap.changed`; a density writer that leaves `DensityMap.version` at 0 has every chunk changed) then `PathSet::Queue` (`queue_system`) then `PathSet::Solve` (`solve_system`, up to `budget` requests per tick) then `PathSet::Follow` (`follow_system`, cursor advance, blocked checks, partial re-requests).

## Contract

- `PathRequest { goal, layer }` on a body: set or change it to ask for a route.
- `Path { nodes, cursor, status, goal, partial }`; `Path::current()` is `Some` only when `Ready`. Callers move straight toward the goal while it is `Queued`.
- `NavConfig` (tunables), `PathMetrics` (display only).

## Tests and example

`cargo test -p pathfinding --release`: `tests/f1_f6.rs`.
`cargo run -p pathfinding --release --example run -- --requests 1000 --rocks 20 --ticks 300`: JSON lines only.
