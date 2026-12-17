---
name: tests
description: Little Needs 2D test rule set. Use whenever writing, reviewing, rewriting or listing tests for any crate (core, maps, physics, pathfinding, vision, stats, needs, need_based_ai, actions, dna, sim, game, testbed), including the test list in a crate's tech document. Tests check only guarantees, run at most 3 frames, are deterministic, and never test behaviour, balance or timing.
---

# Test rules

Tests in this project are quick, deterministic checks of what the code promises. A test runs in well under a second and fails only when a guarantee breaks, never because of species data, balance or machine speed.

## What to test

1. **Only what the code promises.** Formulas, input validation and error messages, the files a run writes and their keys, invariants, and connections (system A's output reaches system B). Each test checks one claim that the crate's doc or code makes.
2. **Never emergent behaviour or balance.** Not "the pike eats the minnow", "fish reach an area after N s" or "a population survives". The run report and score judge those, not pass/fail tests.
3. **If nobody promised it, delete the test.** A passing test is not a reason to keep it.

Good: "vision finds a red colour range in a texel holding red and blue", "with these stats needs picks Eat", "a 1-frame Bite on an empty cell returns Fail(Gone) and sends no bite".
Bad: "20 fish with different needs reach an area within N s", "in a pond of 55 fish one eats another".

## How fast

4. **At most 3 frames after setup.** Prefer a pure function call (0 frames) or one frame.
5. **Set the state up directly; don't play up to it.** Put a running action on the chain at the step under test, set Age or Stats, fill the map. Don't walk a creature somewhere first.
6. **Shrink timers and cadences to 1–3 ticks in the test config.** For example `step_time`, `cancel_timeout`, `action_timeout`, every-n cadences, `comfort_every`, `spray_every`, `track_every`. Test a cadence formula once, by comparing every tick (n = 1) with every 3 ticks (n = 3).
7. **Keep the data small.** At most a few hundred entities and a handful of seeds.
8. **Sim runs inside tests last 0.1 s (3 ticks)** (`run.seconds = 0.1`) and check only files, keys and index rows.

## How to check

9. **Compare against the exact value from the formula.** Allow only a tiny tolerance for float rounding (around 1e-4 to 1e-6). Don't pick inputs that sit exactly on a threshold: 0.35 − 0.15 is not ≥ 0.2 in f32.
10. **Deterministic.** Use fixed seeds. Never assert on wall-clock time, fps or milliseconds. When a feature reads the clock, pass it a fake one (for example `sim::runner::run_input_clocked`).
11. **No benchmarks, no statistics over many random runs, no long soak runs, no golden hashes.** The sim is not deterministic by design.

## Checklist for a new or reviewed test

- Which documented guarantee does it check? Name it in the test's doc comment.
- How many frames after setup? It must be 3 or fewer.
- Does any assert depend on time, speed, balance or a random outcome? Then rewrite or delete the test.
- Does it fail only when that guarantee breaks?
