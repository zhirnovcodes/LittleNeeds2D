# actions (crates/actions)

Action chains made of sub-actions. Every creature has a chain: the action it runs now and a queue of waiting ones. The owner (the game, a test, the Actions tab) adds orders with three calls: `push`, `force`, `cancel`. Actions knows nothing about needs or why an action was chosen. Design: `Documents/crates/actions.html`.

## Systems and sets

`ActionSet::Attach` → `ActionSet::Run` → `ActionSet::Stamp` → `ActionSet::Apply`, all in `TickSet::Behaviour`, after `PathSet::Follow` and `MapsSet::Nutrition`.

- Attach: `attach_system` gives a creature with `ActionRates` its `ActionChain`, a standing `MoveIntent`, a `PathRequest` (own position, its collision layer) and a `Path` that starts Arrived.
- Run: `run_system`, one chain per creature in parallel. Per creature: pending force or cancel, start, update the current step, then the stat changes (rate × DT plus once-only; every sub-action pays its own costs, an empty chain pays the Idle cost), `MoveIntent` and `PathRequest` (only when they change), then bites and spawns into per-thread buffers.
- Stamp: `stamp_system`, single writer: clears the texels stamped last tick (`BiteMap.dirty`), then stamps this tick's bites per level. Hurt is added in full to each texel of the square; want is added per cell (`per × cells`). Both are written at each cell's hi level only (`LodState::hi_at`), and `bytes_bite` and `bites_per_level` are metrics.
- The `BiteMap` (`hurt` and `want`, per collision layer, one `LodTex<f32>` each) follows the LOD textures: `bite_ensure_system` reallocates it when the sides change or the LOD generation moves, and the testbed logs that.
- Apply: `apply_creatures_system` (each creature takes its footprint's hurt minus its own bite, and gains from its own bite), `apply_food_system` (each Edible loses what the biters took from its share), `despawn_eaten_system`, `emit_spawns_system` (sends `SpawnRequest`).

## Contract

- Reads: `Transform2`, `Path`, `NutritionMap`, `ColorMap`, `BiteMap`, `WorldSize`, `Stats`, `Bio`, `StatRates`.
- Writes: `ActionChain` (own), own `Stats` (the stat changes), `MoveIntent`, `PathRequest` (only when the value changes), `BiteMap` (Stamp only), own `Edible` (Apply only).
- Sends `SpawnRequest { kind, parent, pos, layer }`. `SpawnKind::Poop`: sim spawns the entity. `SpawnKind::Dna`: dna sprays the parent's DNA at `pos` (half a body length ahead of the actor, towards its target; the actor's own position without a target).
- Calls: `ActionChain::push` (false when the queue of 4 is full), `force` (applied at the next run: stops the current action, clears the queue, runs the order), `cancel`. Read: `last`, `current_action()`, `is_idle()`.
- Orders: `Order { action, target: Option<Target> }`, where `Target { pos, layer }`. Ids in `ids.rs`: Idle 1, Eat 2, Attack 3, Flee 4, Rest 5, Socialize 6, Toilet 7, Sleep 8; Wander 0 is core's.
- Sub-actions: MoveTo (Target, Random, Away), PathTo, Bite, Sleep, Intercourse, DropPoop, Idle. Idle and Intercourse mill about slowly (`subs/drift.rs`: a random point within `ActionsConfig::idle_radius` of where the step started, at `idle_speed` × the walk speed, a pause of `idle_pause` s between moves, paying the move cost while walking). Intercourse gains Social (`ActionRates::social_gain`). While Social >= `ActionRates::spray_social` (0 = never) every `spray_every` seconds it sends one `SpawnRequest { kind: Dna }` with the chance `ActionsConfig::spray_chance` (0 to 1) (`Sub::Intercourse { until_social, next_spray, drift }`). It never checks sex: the DNA builder gives males the spray rates and females 0.
- Bites: a `Bite { cell, layer, size, power, hurt }` covers a square of `size` cells per side (odd) on one collision layer. `hurt` is `power × hit_factor` for Attack and 0 for Eat (Eat hurts nobody). `hit_factor(p, n2, size)` is `min(1, m)` and `min(a/m)` with m = p/15 × n2 and a = size², 0 when p = 0; an empty colour mask uses p = 15 (A16).
- Creature body loss: Σ(hurt − own) × cells / n over the footprint, so a biter never hurts itself. Food (Edible) loses min(total, want) × base × cells / total, where total is the food in its texel. Eat gives food at most `bite_power` per bite, shared between the biters. No kill feedback: a victim's colour goes and a corpse (food) appears.
- Tracking: an Attack whose target's colour is gone runs one `vision::scan` search within `track_radius × 10` cells (`io::search`) and follows what it finds while the target's presence (`seen_at`, own paint subtracted) stays above 0. An empty mask (food) has no colour to lose.
- Flee cover: `away_point` adds `cover_bonus × in_range(ColorMask::ALL) / 15` at each candidate's hi level, so a point under weed scores higher.
- `ActionsConfig` (arrive 0.2 m, reach 0.3 m, wander radius 4 m, flee 6 m, cover bonus 2 m, full Satiety 95) and `ActionsMetrics` (this tick: running per action, started, forced, canceled, success, fail by code, bites, kills, `bites_per_level` (per LOD level of the bite's cell), `bytes_bite` (bytes of the BiteMap per level), ms of run and bite systems; display only).
- `ActionInput` carries `st: &LodState`, the creature's own footprint (`own`) and its own colour (`own_colour`), which `seen_at` and `search` use.
- Not deterministic by design: each creature draws from `SimRng::derive(seed ^ tick, index)`.

### Choices made where the spec is open

- Attack succeeds when the target no longer has the prey's colour; Eat when it no longer has food, or the creature is full. Time never makes a Bite step succeed. Both give up after 255 bites (Fail Timeout).
- Food left with less than 0.25 nutrition after a bite (`CRUMBS`) is used up.
- An Attack follows prey that slips out of reach, up to `track_radius` further. Beyond that, or after `step_time.bite` (10 s) without a bite, it fails Unreachable.
- `ActionInput` also carries the creature's `Entity` (SpawnRequest needs it as parent) and the world size (clamping).
- PathTo counts the route's Arrived or Failed status only when the route was solved for a goal within 1 m of the point. A route still solved for an older goal is ignored until pathfinding re-solves it.
- An Attack that succeeds hands Eat on the same cell to the front of the queue; if the queue is full, its last entry is dropped to make room.
- Forced and canceled orders both count as canceled; a force replaces any pending call made earlier in the same tick.

## Tests and example

Run the tests with the whole workspace: `cargo test --workspace --release` (`--test a1_a11` for one file).
- `tests/a1_a11.rs`: the approved A1 to A11, plus the actions half of dna's D6 (`d6_actions_spray_requests_follow_social_and_rates`). A8 was rewritten as one fixed scene (the weed band, argmax over candidates by distance plus cover). A10 reads the `want` map rather than `hurt`, since Eat hurts nobody.
- `tests/a16_a21.rs`: A16 hit_factor rows; A17 attack on LOD (the hurt lands on the level the prey's cell has); A18 Eat conserves food; A19 no old bite is left after the camera moves; A20 tracking on a coarse level, own colour ignored; A21 an attack depends on the target's colour only.

`cargo run --release --example run -- --creatures 2000 --seconds 60`: JSON lines only, one per 10 sim seconds: `t`, `running` (per action id), `success`, `fail` (gone, nopath, timeout, unreachable), `bites`, `kills`, `food`, `bites_per_level`, `bytes_bite`, `us_per_creature`, `ms_per_tick`. Flags: `--lod` (turns LOD on, with the camera zoomed in), `--world N` (square world of N cells per side, default 256 x 160), `--zoom Z`.
