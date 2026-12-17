# sim

The headless pond. sim puts every crate together and runs the pond with no window. It reads one scenario file (RON)
or one input file (`input.json`), runs it, prints one JSON line of metrics per sim second, and writes a run folder.
The full design is in `Documents/crates/sim.html` (sections 3, 7 and 12) and the grass design in
`Documents/crates/sim-grass.html`.

Everything below runs from the workspace root (`c:\Work\LittleNeeds2D`). Examples print JSON lines only.

## Quick start

1. Find good settings without writing any file. This runs the built-in search: 30 random-then-nudged setups, 2 seeds
   each, 300 sim seconds per run (about 1 to 3 wall minutes each):

   ```
   cargo run -p sim --release --example search
   ```

   Shorter: `... --example search -- --runs 5 --seconds 60`. Stop it any time with Ctrl+C: finished runs stay saved,
   only the search summary (`search.html`) is written at the end.
2. Open `runs/user/catalog.html`: a calendar (no day picked: every run), a table of runs sortable by time, score and
   life lasted, and the picked run's report below it. Each row also links its folder and, for a search, its
   `search.html` (best score over time, every candidate, the best settings).
3. Rank everything run so far: `cargo run -p sim --release --example best`, then open `runs/user/best.html`.
4. Run one setup again, for longer: `cargo run -p sim --release --example run -- runs/user/<date>/<time>/input.json
   --set run.seconds=900`.

## Where results go

```
runs/
  user/                      your runs (the default)
    catalog.html             the master page: calendar, runs table, the picked report (rewritten after every run)
    index.csv                one row per run: every input value, every report number, the score
    best.html                from the best example: every config ranked
    best_scenario.ron        the best config, runnable
    2026_12_12/              one folder per day (local time)
      12_55_28/              one folder per run, named by its start time; files only, no sub-folders
        report.html          open this
        report.json  input.json  scenario.ron  metrics.jsonl
      12_55_20/              a search's own folder (its start time): search.html, search.json, the best input.json
      13_10_02/              a chain's own folder: chain.json
  examples/                  test runs made while developing sim (same layout); write there with
                             --runs-dir runs/examples
```

A search's or chain's runs are ordinary run folders in the same day folder. In `index.csv` they carry the search's
or chain's folder in the `search` or `chain` column (plus `search_name`, `candidate`, `mode`, or `chain_name`,
`case`), and every row has a `label` (the scenario, case or candidate name). Two runs that start in the same second
get `12_55_28` and `12_55_28_2`.

## Commands

| Command | What it does |
| --- | --- |
| `cargo run -p sim --release --example run -- crates/sim/scenarios/pond.ron [--set run.seconds=60]` | One run. Writes `runs/user/<date>/<time>/`. |
| `... --example run -- pond.ron --sweep world.rocks.spread=0.02,0.04 --repeat 3` | Every sweep combination, each with 3 god seeds. |
| `... --example run -- pond.ron --export input.json` | Writes the input (species inlined) as `input.json` and stops. Works for `.ron` and `.json`. |
| `... --example run -- input.json` | Runs an `input.json` (the species come from inside the file). |
| `... --example run -- pond.ron --print-order` | Prints the system order the built schedules run. |
| `cargo run -p sim --release --example best [-- --computer NAME --platform NAME] [-- --import run.zip]` | Ranks every saved run, writes `runs/user/best.html` and `runs/user/best_scenario.ron`. `--import` unpacks a run zip into a new run folder. |
| `... --example search` | Search with no file: the built-in `searches/auto.ron` (19 knobs, random start, new seed each launch). Add `--runs N`, `--seconds S` or `--seed N`. |
| `... --example search -- crates/sim/searches/world.ron [--set runs=4]` | A search from a file (section 4). |
| `... --example chain -- crates/sim/chains/example.ron` | A chain (section 4). |

Every example takes `--runs-dir DIR` to write somewhere other than `runs/user/` (for example `runs/examples`). Searches and chains take `--set key=value`
on their own files (for example `--set runs=4`). The `--set` form and the group keys are the same everywhere.

## 1. Input groups

A scenario (RON) or input.json has these groups. Any group except `creatures` may be left out. An unknown key is an
error that names its path. `--set group.key=value` changes one value (a list entry is addressed by its name, as in
`creatures.minnow.count=200`).

```ron
(
  god_seed: Some(7),                       // the only seed; left out: a time seed, written into the report
  machine: (platform: "", computer: ""),   // empty: filled from the OS and COMPUTERNAME / HOSTNAME
  run: (
    seconds: 600, speed: 4.0,              // sim seconds; speed 0.5 to 4
    stop_on_extinction: true,
    curve_nodes: 64,                       // most points a report curve keeps (at least 4)
    sample_every_ticks: 30,
    watchdog: Some((min_fps: 30.0, for_s: 10.0, grace_s: 5.0)),   // None turns the FPS watchdog off
  ),
  world: (
    w: 256, h: 160,                        // texels (0.1 m), multiples of 16
    rocks: (spread: 0.04, size: (6.0, 20.0)),
    algae: (spread: 0.15, size: (2.0, 6.0)),   // grass, see sim-grass.html
    weed:  (spread: 0.10, size: (4.0, 12.0)),
  ),
  creatures: [
    (name: "minnow", mother: "../assets/species/minnow_mother.ron", father: "../assets/species/minnow_father.ron", count: 120),
    // sex_ratio: Some(0.5) is optional
  ],
  update_times: (vision_scan: 15, needs_score: 15, stats_nutrition: 30),   // ticks; 30 ticks = 1 sim second
  params: (need_ai: (cancel_margin: 0.2), actions: (flee_dist: 6.0), pathfinding: (budget: 50)),
  score_weights: (survival: 0.30, stability: 0.20, reproduction: 0.15, behaviour: 0.15, performance: 0.20),
)
```

- **god_seed** drives the world, the founders and the grass. Two runs with the same god seed start from the same pond.
  The run itself is not deterministic by design, so no two real runs are compared for equality.
- **machine** is written into every report and index row. Performance numbers only compare on the same machine.
- **run.watchdog** stops a run whose headless FPS stays below `min_fps` for `for_s` wall seconds, after `grace_s`
  of start-up (section 3).
- **world** sets how much of the world each kind covers: items are added until the sum of size² reaches
  `spread × w × h`.
- **creatures** are the god DNAs: a mother and a father species file (they must have the same chain signature), and
  the start count. Each founder is `dna::mix_founder(mother, father)`.
- **update_times** holds every cadence in one place (`maps_comfort`, `vision_scan`, `needs_score`, `path_nav_refresh`,
  `path_check`, `actions_track`, the `stats_*` keys, `dna_take`, `dna_expire`, `dna_age`, `grass_age`, `grass_seed`,
  `grass_wave`). Each one is ticks.
- **params** holds the per-crate behaviour values (physics, pathfinding, needs, need_ai, actions, stats, dna, vision)
  and `objects` (rock, algae, weed, corpse, poop). Cadences are not in `params`.

## 2. input.json

```json
{ "format": "littleneeds.input", "version": 1,
  "scenario": { ...every input group, god seed and machine filled in... },
  "species":  { "minnow": { "mother": { ...SpeciesFile... }, "father": { ...SpeciesFile... } }, ... } }
```

The species files are inlined, so the file needs nothing else on disk. Every run folder writes one. A file whose
format is not `littleneeds.input`, or whose version is not 1, is an error (a newer file needs a newer sim). Hand-written
files stay RON (scenarios, chains, searches, species).

## 3. Watchdog

The FPS is the headless frame rate, measured in whole wall seconds. After `grace_s`, a stretch of seconds below
`min_fps` that lasts `for_s` stops the run. The report then has `ended_by: "low_fps"` and a `stopped` block, and
report.html shows a red note. The score is computed as usual, with survival measured up to the stop, so a slow setup
scores low (a search treats it as a bad one).

## 4. Search and chain

A **search** file (`searches/*.ron`) names a base (a scenario or an input.json), a list of knobs on a grid, and a
budget. Each knob is `(key, min, max, step)` or `(key, values: [...])`. Values are scenario values as text, and a RON
tuple such as `"(2.0, 6.0)"` is fine. The loop is random-restart hill climbing: a candidate below `good_score` leads to
a random setup, and one at or above it to a nudge of the best so far (at most `nudge_knobs` knobs, `nudge_steps`
steps). A setup whose config was already run is drawn again (20 tries). A candidate's value is `mean − 0.5 × std`
over its `repeat` god seeds, of the full score (or the score without performance with `use_sim_score: true`).

A **chain** file (`chains/*.ron`) is a list of cases. Each case is an `input` (`.json` or `.ron`, with optional `set`
overrides) or a `search` (with optional `set` overrides on the search file). Each case writes its own folder. A case
that fails (for example a missing file) is recorded with its error, and the chain goes on.

Output:

- A search: its own folder `runs/user/<date>/<time>/` with `search.json`, `search.html` and the best `input.json`
  (written when the search ends), and one run folder per candidate and seed next to it. The terminal gets one JSON
  line per candidate: `candidate`, `mode` (base, random, nudge, skipped), `setup`, `value`, `best`.
- A chain: its own folder with `chain.json` (each case's status, score, run folder and error, rewritten after every
  case), and one run folder per case next to it. A search case makes its own search folder and runs.
- Every run is also a row in `runs/user/index.csv` (see "Where results go").

## 5. Run folder

Every run writes a folder `runs/user/<date>/<time>/` (its local start time), with files only:

| File | Contents |
| --- | --- |
| `report.json` | `input` (every group as used), `output` (the report, below), `score` |
| `scenario.ron` | the same input as a runnable scenario |
| `input.json` | the same input with the species inlined |
| `metrics.jsonl` | the live lines, one per sim second |
| `report.html` | input and report as tables, the life and FPS curves as inline SVG, the score bars |

`runs/user/index.csv` has one row per run: date, platform, computer, config_id, god_seed, folder, then every input value
(`input.*`), every report number (`out.*`) and the score parts (`score.*`). `config_id` is a short hash of the input
without the god seed and machine, so runs of one config on different seeds share an id.

## 6. Report fields (`output`)

- `seed_used`, `requested_s`, `requested_speed`, `sim_s`, `wall_s`
- `ended_by`: `extinction`, `time` or `low_fps`. `stopped`: `{reason, at_sim_s, at_wall_s, fps_window}` when the
  watchdog stopped the run.
- `life_lasted_s`: sim time of the last death, or the full duration (or the stop time for `low_fps`).
  `species_at_start`, `species_alive_end`, `species` (start, end, extinction time per species).
- `grass`: final count and cover per kind, seeded, seed_blocked, died_old, eaten, curve.
- `curve` (total creatures), `curves` (per species), each `[sim_s, count]`, simplified to `curve_nodes` points.
- `population`: start, end, max, max_at_s, mean and CV over the second half, ratio.
- `lifespans`: all, born, founders, per species, `alive_at_end`.
- `pregnancies`: mothers, conceptions, rejected. `kids`: births, per species, max generation, new species.
- `actions`: starts per action, success, fail by code, canceled, forced, skipped, cancel timeouts, bites, kills.
- `memory`: max and final MB, max entities. `fps`: max, avg, worst (whole wall seconds), p99 frame ms,
  achieved speed, curve.
- `deaths`: total, by cause, by species, poop dropped. `food`: initial, spawned, regrown, decayed, eaten, left at end,
  bites per species. `ms`: mean and max time per crate group.
- `nan_count`, `leaked_entities`.

## 7. Score (0 to 100)

Any NaN or leaked entity gives **0** with the reason in `gate`. Otherwise `total = 100 × Σ wᵢ·sᵢ` over five parts, each in
[0, 1], with the weights from `score_weights` (normalised). `sim_score` is the same without performance, with the other
weights re-normalised, so runs on different machines can be compared.

| Part (weight) | sᵢ |
| --- | --- |
| Survival (0.30) | 0.5 × life_lasted / duration + 0.5 × species alive at end / species at start |
| Stability (0.20) | (1 − min(1, CV)) × min(1, 2·min(r, 1/r)), CV over the second half, r = final / start population |
| Reproduction (0.15) | 0 if no births; else 0.5 × breeding (min(1, mothers / females at start)) + 0.5 × replacement (1 − min(1, \|ln((births+1) / (deaths+1))\| / ln 4)) |
| Behaviour (0.15) | 0.5 × H / ln 9 (entropy of action starts) + 0.5 × success / (success + fail) |
| Performance (0.20) | 0.5 × min(1, avg FPS / 60) + 0.5 × min(1, achieved / requested speed) |

These are starting values. They are a first guess, to be tuned after a few runs.

## 8. Tests

`cargo test -p sim --release`. The tests check guarantees only: input errors (I8), the report (I10), the score (I11),
input stored with output and best (I12), the search space (I13), the search rule (I14), input.json (I15), the watchdog
(I16) and the chain (I17), plus the grass tests (G1 to G4). They do not check creature behaviour or balance.
