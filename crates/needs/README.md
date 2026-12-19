# needs (crates/needs)

Picks each creature's one current action from what is in view. Every creature carries advertisers ("this colour range, on this layer group, offers action A, which changes my stats by these deltas"). About every 0.5 sim s each creature scores every advertiser it can see, plus its self-advertised ones (Sleep, Toilet), and writes the winner into core's `Decision`. Nothing above the idle threshold means Wander. Design: `Documents/crates/needs.html`.

## Systems and sets

`NeedsSet::Attach` → `NeedsSet::Interrupt` → `NeedsSet::Score`, all in `TickSet::Behaviour`, after `VisionSet::Scan`.
- Attach: `attach_system` registers each advertiser's colour in the creature's `VisionTargets` (appended, never reordered) and gives the creature a `Decision` and a `NeedsState` (which scores on its first tick).
- Interrupt: `interrupt_system` asks for a re-score on the next tick when Safety has fallen by `safety_drop` since the last score, or when `Decision.finished` is set.
- Score: `score_system` re-scores creatures whose slice is due (`in_slice`, every `NeedsConfig.every` ticks) and any that asked for it.

## Contract

- A creature needs `Transform2`, `Stats`, `NeedCurves`, `Advertisers`. With any `look_for` advertiser it also needs `NearSightedVision` (vision then adds `VisionResult`). `Dead` creatures are skipped.
- Reads `Transform2`, `VisionResult`, `LongVisionResult` (optional), `Stats`. Appends to `VisionTargets`. Writes `Decision` and `NeedsState`.
- Near and long vision: `score_system` takes a `Seen { near: &VisionResult, long: Option<&LongVisionResult> }`. `find_hit` looks up an advertiser's colour in the near result first, then in the long one (flag `long` true when that is the source), and returns None only when neither result holds the colour. `choose(...)` returns a `Choice { decision, forced, long }` and `decide` is the decision alone.
- Needs never knows what happens to the `Decision`. In this crate and the Needs tab the decision is the current action. In the game, actions adds it to the action chain.
- Forced advertisers (`force_at`) win outright. Ties go to the lower advertiser index. The current action's score is multiplied by `1 + stickiness`.
- `NeedsConfig` (cadence, idle threshold, stickiness, Safety drop) and `NeedsMetrics { scored, interrupts, forced, wander, long, ms }` (this tick; display only, nothing reads it). `long` counts creatures whose winner was seen through long-range vision.
- Not deterministic by design. There are no RNG draws in the scoring.

## Tests and example

`cargo test --workspace --release` (`--test n1_n8`, `--test n9_n11` for one file): `tests/n1_n8.rs` (the approved N1 to N8) and `tests/n9_n11.rs` (near wins over long for the same colour; long-range candidates scored by the same formula; an app with a long-range creature choosing the algae 5 m away).
`cargo run --release --example run -- --creatures 2000 --seconds 60`: JSON lines only, one per 10 sim seconds. `--long <cells>` gives every creature a long-range result of that range (the example's stand-in for `LongRangeVision`); `--lod --world 1024 --zoom 6` turns the level textures on; the JSON carries `long` (creatures that chose through it).
