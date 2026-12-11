# need_based_ai

Joins needs and actions; neither knows the other. Spec: `Documents/crates/need_based_ai.html`.

## Contract

- Reads: `Decision` (needs), `NeedsState` (to know a decision is fresh), `ActionChain` (actions), `NeedAiParams` (optional, from DNA).
- Writes: `ActionChain` through `push` / `force` / `cancel` only, and its own `NeedAiState`.
- Does not write `Decision`: actions sets `finished` when its chain runs dry, needs clears it.

## Rules, on each fresh decision (first match wins)

1. Chain idle: push it (Start).
2. Same action as running: keep it, priority = new score (Keep). A met need's score falls, so others can win.
3. `Decision.forced`: force it (Force).
4. Score >= priority + cancel margin: force it (Preempt).
5. Otherwise: drop it (Drop).

Every tick: an action ordered here and still running after `action_timeout` (10 s) is cancelled (TimedOut).

Margin: `NeedAiParams.cancel_margin` if present, else `NeedAiConfig.cancel_margin` (0.2).

## Order

`TickSet::Behaviour`: `NeedsSet::Score` -> `NeedAiSet::{Attach, Bridge}` -> `ActionSet::Attach`.

## Run

- Tests: `cargo test -p need_based_ai --release` (B1-B9).
- Example: `cargo run -p need_based_ai --release --example run -- --creatures 2000 --seconds 60` (JSON lines only).
