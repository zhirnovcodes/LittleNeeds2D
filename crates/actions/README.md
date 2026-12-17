# actions (crates/actions)

Action chains made of sub-actions. Every creature has a chain: the action it runs now and a queue of waiting ones. The owner (the game, a test, the Actions tab) adds orders with three calls: `push`, `force`, `cancel`. Actions knows nothing about needs or why an action was chosen. Design: `Documents/crates/actions.html`.

## Systems and sets

`ActionSet::Attach` → `ActionSet::Run` → `ActionSet::Stamp` → `ActionSet::Apply`, all in `TickSet::Behaviour`, after `PathSet::Follow` and `MapsSet::Nutrition`.

- Attach: `attach_system` gives a creature with `ActionRates` its `ActionChain`, a standing `MoveIntent`, a `PathRequest` (own position, its collision layer) and a `Path` that starts Arrived.
- Run: `run_system`, one chain per creature in parallel. Per creature: pending force or cancel, start, update the current step, then the stat changes (rate × DT plus once-only; every sub-action pays its own costs, an empty chain pays the Idle cost), `MoveIntent` and `PathRequest` (only when they change), then bites and spawns into per-thread buffers.
- Stamp: `stamp_system`, single writer: clears last tick's squares, stamps this tick's bites into the `BiteMap`.
- Apply: `apply_creatures_system` (each creature takes its footprint's hurt minus its own bite, and gains from its own bite), `apply_food_system` (each Edible loses what the biters took from its share), `despawn_eaten_system`, `emit_spawns_system` (sends `SpawnRequest`).

## Contract

- Reads: `Transform2`, `Path`, `NutritionMap`, `ColorMap`, `BiteMap`, `WorldSize`, `Stats`, `Bio`, `StatRates`.
- Writes: `ActionChain` (own), own `Stats` (the stat changes), `MoveIntent`, `PathRequest` (only when the value changes), `BiteMap` (Stamp only), own `Edible` (Apply only).
- Sends `SpawnRequest { kind, parent, pos, layer }`. `SpawnKind::Poop`: sim spawns the entity. `SpawnKind::Dna`: dna sprays the parent's DNA at `pos` (half a body length ahead of the actor, towards its target; the actor's own position without a target).
- Calls: `ActionChain::push` (false when the queue of 4 is full), `force` (applied at the next run: stops the current action, clears the queue, runs the order), `cancel`. Read: `last`, `current_action()`, `is_idle()`.
- Orders: `Order { action, target: Option<Target> }`, where `Target { pos, layer }`. Ids in `ids.rs`: Idle 1, Eat 2, Attack 3, Flee 4, Rest 5, Socialize 6, Toilet 7, Sleep 8; Wander 0 is core's.
- Sub-actions: MoveTo (Target, Random, Away), PathTo, Bite, Sleep, Intercourse, DropPoop, Idle. Idle and Intercourse mill about slowly (`subs/drift.rs`: a random point within `ActionsConfig::idle_radius` of where the step started, at `idle_speed` × the walk speed, a pause of `idle_pause` s between moves, paying the move cost while walking). Intercourse gains Social (`ActionRates::social_gain`). While Social >= `ActionRates::spray_social` (0 = never) it sends one `SpawnRequest { kind: Dna }` every `spray_every` seconds (`Sub::Intercourse { until_social, next_spray, drift }`). It never checks sex: the DNA builder gives males the spray rates and females 0.
- Bites: a `Bite` covers a square of `bite_size` texels per side on one collision layer. Creatures lose `bite_power` × the share of their footprint under it. Food gives at most `bite_power` per bite, shared between biters and foods. A biter never hurts itself. No kill feedback: a victim's colour goes and a corpse (food) appears.
- `ActionsConfig` (arrive 0.2 m, reach 0.3 m, wander radius 4 m, flee 6 m, cover bonus 2 m, full Satiety 95) and `ActionsMetrics` (this tick: running per action, started, forced, canceled, success, fail by code, bites, kills, ms of run and bite systems; display only).
- Not deterministic by design: each creature draws from `SimRng::derive(seed ^ tick, index)`.

### Choices made where the spec is open

- Eat makes at most 8 bites (`EAT_BITES`). Attack gives up after 255 bites (Fail Timeout).
- `ActionInput` also carries the creature's `Entity` (SpawnRequest needs it as parent) and the world size (clamping).
- PathTo counts the route's Arrived or Failed status only when the route was solved for a goal within 1 m of the point. A route still solved for an older goal is ignored until pathfinding re-solves it.
- An Attack that succeeds hands Eat on the same cell to the front of the queue; if the queue is full, its last entry is dropped to make room.
- Forced and canceled orders both count as canceled; a force replaces any pending call made earlier in the same tick.

## Tests and example

`cargo test -p actions --release`: `tests/a1_a11.rs` (the approved A1 to A11, plus the actions half of dna's D6: `d6_actions_spray_requests_follow_social_and_rates`).
`cargo run -p actions --release --example run -- --creatures 2000 --seconds 60`: JSON lines only, one per 10 sim seconds: `t`, `running` (per action id), `success`, `fail` (gone, nopath, timeout, unreachable), `bites`, `kills`, `food`, `us_per_creature`, `ms_per_tick`.
