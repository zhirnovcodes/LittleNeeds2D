# stats (crates/stats)

The seven creature stats (Satiety, Energy, Safety, Health, Comfort, Social, Toilet; 0 to 100) and the few systems that change them on their own: Safety and Comfort from the world, Social and Toilet over time, Health regen and loss, and death. Effort (Satiety and Energy spent, eating, sleeping, socialising, pooping) belongs to the sub-actions in actions. Design: `Documents/crates/stats.html`.

## Systems and sets

`StatsSet::Attach` → `StatsSet::Update` → `StatsSet::Health`, all in `TickSet::Post`, chained.
- Attach: `attach_system` (gives `StatsState` on `Added<Stats>`), `begin_tick` (clears `StatsMetrics`).
- Update, chained: Safety → Comfort → Social → Toilet → Communication → Nutrition.
- Health: regen on its slice, then the DNA check on its slice, then the death check on every tick.

Sliced systems touch creature `e` when `in_slice(e.index, n, tick)` with `dt = n × DT`. Defaults: 15 for Safety, Comfort, Social, Toilet and Health regen; 30 for Nutrition and Communication (`StatsConfig`).

## Contract

- A creature needs `Transform2`, `Stats`, `StatRates`, `Bio`, `Sex`. `Dangers` is optional and needs a `VisionResult` (its `target` indexes `VisionResult.hits`). Reads `ComfortMap` and `WorldSize` (maps).
- `Stats([f32; 7])` indexed by `StatKind` (`Satiety, Energy, Safety, Health, Comfort, Social, Toilet`). `set` and `add` clamp to 0..=100. `on_bite(stats, rates, bio, food)` adds food to Satiety and `toilet_per_bite × metabolism` to Toilet.
- DNA check: a creature with `DnaRef` whose DNA entity is gone gets Health 0 on its `StatsConfig.dna_check` slice
  (default 300 ticks), counted in `StatsMetrics.no_dna`. Creatures without `DnaRef` are not checked.
- Writes `Stats` only. Adds `Dead` and sends `Died { entity, pos, cause }` (`DeathCause::Health` or `Starved`) once per creature. Never despawns; sim spawns the corpse.
- Stats never forces an action. Forced Sleep and Toilet are actions' business (`force_action`).
- `StatsConfig` (cadences, `comfort_ring`) and `StatsMetrics { updated, died, starved, ms }` (this tick; display only, nothing reads it).
- Not deterministic by design: starvation rolls use a per-system `SimRng`.

## Tests and example

`cargo test -p stats --release`: `tests/s1_s8.rs` (S5 moved to needs) and `tests/s10_s11.rs` (DNA check).
`cargo run -p stats --release --example run -- --creatures 2000 --seconds 60`: JSON lines only, one per 10 sim seconds.
