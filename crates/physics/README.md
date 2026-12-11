# physics (crates/physics)

Bodies spread by density, no collisions. Every body adds its density to its collision layer's map; the push-out field is the negative gradient of that density, so crowds and rocks push bodies apart. Push-out shifts position (divided by inertia), never velocity. Friction, move intents and the world bounds are handled in the same tick.

## Resources and components

| Item | Notes |
|---|---|
| `RigidBody { density }` | takes part in physics; density per texel of the footprint |
| `Dynamic { inertia, velocity, friction }` | a moving body; statics (`MapStatic`) have none |
| `MoveIntent { target, speed }` | caller-owned; physics never removes it |
| `PhysicsConfig` | push, max_push, move_gain, arrive, jitter, bank_density |
| `PhysicsMetrics` | per-tick ms of density / push-out / motion, counts, max density and speed, non-finite fixes |
| `DensityMap`, `PushOutMap`, `StaticBase.density` | defined in maps; filled here |

## Systems and order

Inside `TickSet::Physics`: `MapsSet::Bake`, `PhysicsSet::Bake` (static density, when `StaticBase.version` changes), `MapsSet::Hash`, `PhysicsSet::Density` (copy statics, add bodies through maps' `TileBins` and `run_fill`), `PhysicsSet::PushOut` (gather over every texel), `PhysicsSet::Move`, `PhysicsSet::Dynamics` (friction, push shift, integration, bounds).

Lower bodies (Ground, LowerGrass) fill Ground; Higher bodies (Crowd, HigherGrass) fill Crowd. The groups never push each other.

## Tests and example

`cargo test -p physics --release`: `tests/p1_p7.rs`.

`cargo run -p physics --release --example run -- --scenario random --bodies 2000 --ticks 600` and `-- --bench` (P8). JSON lines only.

## Scenario builders

`physics::scenario` holds the body builders used by tests, the example and the testbed presets (random world, pile, rock wall). They are not part of the simulation.
