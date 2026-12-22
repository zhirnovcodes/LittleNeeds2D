# sim

The headless pond. sim puts every crate together and runs the pond with no window. It reads one scenario file (RON)
or one input file (`input.json`), runs it, prints one JSON line of metrics per sim second, and writes a run folder.
The full design is in `Documents/crates/sim.html` (sections 3, 7 and 12), the grass design in
`Documents/crates/sim-grass.html`, and this version's changes in `Documents/crates/sim-v0.1.0.html`.

Everything below runs from the workspace root (`c:\Work\LittleNeeds2D`). Examples print JSON lines only.

## Quick start

1. Run the default chain (the pond, 1 sim hour per run, a new seed each run, until you close it):

   ```
   cargo run -p sim --release --example chain
   ```

   With no file it runs `chains/pond.ron` from the data folder (section "Packages" below).
2. Open `runs/user/catalog.html`: a calendar (no day picked: every run), a table of runs sortable by time, score and
   life lasted, and the picked run's report below it.
3. Find good settings without writing any file. This runs the built-in search: 30 random-then-nudged setups, 2 seeds
   each, 300 sim seconds per run (about 1 to 3 wall minutes each):

   ```
   cargo run -p sim --release --example search
   ```

   Shorter: `... --example search -- --runs 5 --seconds 60`. Stop it any time with Ctrl+C: finished runs stay saved,
   only the search summary (`search.html`) is written at the end.
4. Rank everything run so far: `cargo run -p sim --release --example best`, then open `runs/user/best.html`.
5. Run one setup again, for longer: `cargo run -p sim --release --example run -- runs/user/<date>/<time>/input.json
   --set run.seconds=900`.

## Threads

One headless sim uses one thread (`SIM_THREADS = 1` in `runner.rs`). `build_app` sets the task pool to no workers,
so the calling thread does all the parallel loops, and every schedule runs one system at a time. The browser game
uses the same build, also on one thread. A later multithreaded game for mobile and desktop can raise `SIM_THREADS`.

To run two sims at once, start two cmd windows, one sim in each. Windows puts them on different threads. One window
runs one sim. A chain runs its cases one after another.

## Shared files and the lock

Every run adds a row to `index.csv` and rewrites `catalog.html`. Two sims can finish at the same moment, so these
writes hold a lock: `with_index_lock` takes `runs/<root>/.index.lock` (an exclusive file lock). The second sim waits
a moment. Windows frees the lock when a sim ends or crashes. The lock is never taken twice in one call. Run folders
never clash: two runs that start in the same second get `12_55_28` and `12_55_28_2`.

## Packages

A package is a folder with a `chains/` folder next to the exe. In a package, the default chain, searches and
scenarios come from the package folder, and results go to the package's `runs/` folder. Any other exe (a build from
this repository) uses `crates/sim` for its data and `runs/user` at the workspace root. No run in a package reads the
repository.

The rule is in `report.rs`: `data_dir_from` and `runs_dir_from` take the exe's folder. The portable package itself is
built by `scripts/package_sim.ps1`.

## Where results go

```
runs/
  user/                      your runs (the default outside a package)
    catalog.html             the master page: calendar, runs table, the picked report (rewritten after every run)
    index.csv                one row per run: every input value, every report number, the score
    .index.lock              the lock for index.csv and catalog.html (kept, empty)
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
`case`), and every row has a `label` (the scenario, case or candidate name).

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
| `... --example chain` | The default chain, `chains/pond.ron`. |
| `... --example chain -- crates/sim/chains/viewport.ron` | The viewport chain: the lake with LOD off, zoom 8 and zoom 4. |

Every example takes `--runs-dir DIR` to write somewhere other than the default (for example `runs/examples`).
Searches and chains take `--set key=value` on their own files (for example `--set runs=4`). The `--set` form and the
group keys are the same everywhere.

## 1. Input groups

A scenario (RON) or input.json has these groups. Any group except `creatures` may be left out. An unknown key is an
error that names its path. `--set group.key=value` changes one value (a list entry is addressed by its name, as in
`creatures.minnow.count=200`).

```ron
(
  god_seed: Some(7),                       // the only seed; left out: a time seed, written into the report
  machine: (platform: "", computer: ""),   // empty: filled from the OS and COMPUTERNAME / HOSTNAME
  run: (
    seconds: 3600, speed: 4.0,              // sim seconds; speed 0.5 to 4
    stop_on_extinction: true,
    curve_nodes: 64,                       // most points a report curve keeps (at least 4)
    sample_every_ticks: 30,
    watchdog: Some((max_ms: 40.0, for_s: 10.0, grace_s: 5.0)),   // None turns the map-time watchdog off
  ),
  world: (
    w: 1024, h: 1024,                      // texels (0.1 m), multiples of 16, at most 4096
    rocks: (spread: 0.04, size: (6.0, 20.0)),
    algae: (spread: 0.15, size: (2.0, 6.0)),   // grass, see sim-grass.html
    weed:  (spread: 0.10, size: (4.0, 12.0)),
    soil:  (bare: 0.35, scale: 64.0),      // no grass on this share of the ground; width of the bare areas in cells
    spawn: Some((chunk: 128, chunks: 4)),  // the first creatures start in 4 areas of 128 x 128 cells
  ),
  lod: (enabled: true, zoom_min: 4.0, zoom_max: 8.0, screen_px: (1920, 1080)),
  viewport: (centre: None, zoom: 8.0),     // centre in cells (None: the middle of the world); zoom px per cell
  creatures: [
    (name: "minnow", mother: "../assets/species/minnow_mother.ron", father: "../assets/species/minnow_father.ron", count: 120),
    // sex_ratio: Some(0.5) is optional
  ],
  update_times: (vision_scan: 15, needs_score: 15, stats_nutrition: 30),   // ticks; 30 ticks = 1 sim second
  bacteria: (enabled: true, kill_share: 0.1, check_s: 3.0, life_s: 3.0, start_grace_s: 10.0, slow_grace_s: 5.0, slow_hold_s: 5.0,
    slow: [(above_ms: 15.0, power: 0.5, chance: 0.15)],                          // the defaults have 3 steps
    population: [(from: 1000, chance: 0.2, power: 0.1)]),         // the defaults have 4 steps
  params: (need_ai: (cancel_margin: 0.2), actions: (flee_dist: 6.0), pathfinding: (budget: 50)),
  score_weights: (survival: 0.30, stability: 0.20, reproduction: 0.15, behaviour: 0.15, performance: 0.20),
)
```

- **god_seed** drives the world, the founders and the grass. Two runs with the same god seed start from the same pond.
  The run itself is not deterministic by design, so no two real runs are compared for equality.
- **machine** is written into every report and index row. Performance numbers only compare on the same machine.
- **run.watchdog** stops a run whose map time (colour map + physics, ms per tick) stays above `max_ms` for `for_s` wall seconds, after `grace_s`
  of start-up (section 3). It is on when the key is left out. `None` turns it off in a RON file; with `--set` (and
  in a chain's `set`) write `run.watchdog=null`.
- **world** sets how much of the world each kind covers: items are added until the sum of size² reaches
  `spread × w × h`. `spawn` puts the first creatures in a few square chunks, so they meet in a large world: one in the
  middle, the others picked by the god seed. A species uses fewer chunks when it would have under 4 animals in each.
  Left out: they start anywhere.
- **lod** turns on level of detail. The maps are at full detail near the viewport and coarser farther out. Off by
  default: a file without `lod` runs at full detail everywhere. `zoom_min` and `zoom_max` are the game's zoom range in
  px per cell, and `screen_px` is the game's fixed screen (each side 64 to 8192).
- **viewport** is where the camera is for the whole run. It never moves. `centre` is in cells, inside the world (0..=w,
  0..=h); `None` is the middle. `zoom` must be inside the lod zoom range, even when LOD is off.
- **creatures** are the god DNAs: a mother and a father species file (they must have the same chain signature), and
  the start count. Each founder is `dna::mix_founder(mother, father)`.
- **update_times** holds every cadence in one place (`maps_comfort`, `vision_scan`, `needs_score`, `path_nav_refresh`,
  `path_check`, `actions_track`, the `stats_*` keys, `dna_take`, `dna_expire`, `dna_age`, `grass_age`, `grass_seed`,
  `grass_wave`). Each one is ticks.
- **bacteria** thins out the creatures when the sim is slow or the pond crowded. On by default. At most one lives at a
  time: it removes the DNA of `kill_share × power` of the creatures at once (at random, at least one), lives `life_s`
  more sim seconds and dies. Until then nothing starts another. A creature without DNA dies at its next DNA check,
  within 10 sim seconds. None starts in the first `start_grace_s` sim seconds of the game. A map time (average ms per tick of the colour map and the physics over a wall second) above 15 / 22 / 30 ms
  starts one with a chance of 15 / 30 / 60% per wall second and power 0.5 / 0.8 / 1, but only after the map time has stayed above
  15 ms for `slow_hold_s` wall seconds in a row (not in the first `slow_grace_s` wall seconds). The FPS is not used: it changes with the time speed. Every `check_s` sim seconds a population of 1000 / 2000 / 4000 / 6000 or more
  starts one with a chance of 20 / 60 / 80 / 100% and power 0.1 / 0.2 / 0.5 / 1. `slow: []` or `population: []` turns
  that cause off. Every number is a setting. One entry of a list is addressed by its position from 0, for example
  `--set bacteria.population.1.chance=0.4` or `--set bacteria.slow.0.power=0.6`.
- **params** holds the per-crate behaviour values (physics, pathfinding, needs, need_ai, actions, stats, dna, vision)
  and `objects` (rock, algae, weed, corpse, poop). Cadences are not in `params`. `params.actions.spray_chance` (0 to 1,
  default 0.1) is the chance that a spray a male is due during Socialize really leaves DNA. Raise it for more births.

Scenarios in this folder: `scenarios/pond.ron` (the default pond, LOD on), `scenarios/lake.ron` (the pond's creature
counts × 4 on a 1024 × 640 world, so the viewport changes what runs at full detail), and `scenarios/test_pond.ron`
(small, LOD off, used by the tests).

## 2. input.json

```json
{ "format": "littleneeds.input", "version": 1,
  "scenario": { ...every input group, god seed and machine filled in... },
  "species":  { "minnow": { "mother": { ...SpeciesFile... }, "father": { ...SpeciesFile... } }, ... } }
```

The species files are inlined, so the file needs nothing else on disk. Every run folder writes one. A file whose
format is not `littleneeds.input`, or whose version is not 1, is an error (a newer file needs a newer sim). An
input.json from before the `lod` and `viewport` groups loads with LOD off. Hand-written files stay RON (scenarios,
chains, searches, species).

## 3. Watchdog

The signal is the map time: the average wall ms per tick that the colour map and the physics took in a whole wall
second (it does not depend on the time speed, unlike the FPS; the FPS curve in the report is only informational). After
`grace_s`, a stretch of seconds above `max_ms` that lasts `for_s` stops the run. A tick has 33 ms at x1. The report then has `ended_by: "low_fps"` and a `stopped` block, and
report.html shows a red note. The score is computed as usual, with survival measured up to the stop, so a slow setup
scores low (a search treats it as a bad one). Two sims in two windows slow each other a little, so their FPS is a
little lower. To compare runs, use `sim_score`, which leaves performance out.

## 4. Search and chain

A **search** file (`searches/*.ron`) names a base (a scenario or an input.json), a list of knobs on a grid, and a
budget. Each knob is `(key, min, max, step)` or `(key, values: [...])`. Values are scenario values as text, and a RON
tuple such as `"(2.0, 6.0)"` is fine. The loop is random-restart hill climbing: a candidate below `good_score` leads to
a random setup, and one at or above it to a nudge of the best so far (at most `nudge_knobs` knobs, `nudge_steps`
steps). A setup whose config was already run is drawn again (20 tries). A candidate's value is `mean − 0.5 × std`
over its `repeat` god seeds, of the full score (or the score without performance with `use_sim_score: true`).

A **chain** file (`chains/*.ron`) is a list of cases. Each case is an `input` (`.json` or `.ron`, with optional `set`
overrides) or a `search` (with optional `set` overrides on the search file). Each case writes its own folder. A case
that fails (for example a missing file) is recorded with its error, and the chain goes on. The cases run one after
another. `loops: 3` runs the whole list three times, `loops: 0` repeats it until the program is closed, and without
`loops` it runs once. A run the watchdog stops counts as finished: the chain goes on with the next one.

Chains in this folder: `chains/pond.ron` (the default: the pond, again and again) and `chains/viewport.ron` (the lake with
`lod.enabled=false`, then `viewport.zoom=8` and `viewport.zoom=4`).

Output:

- A search: its own folder `runs/user/<date>/<time>/` with `search.json`, `search.html` and the best `input.json`
  (written when the search ends), and one run folder per candidate and seed next to it. The terminal gets one JSON
  line per candidate: `candidate`, `mode` (base, random, nudge, skipped), `setup`, `value`, `best`.
- A chain: its own folder with `chain.json` (each case's status, score, run folder and error, rewritten after every
  case), and one run folder per case next to it. A search case makes its own search folder and runs.
- Every run is also a row in `index.csv` (see "Where results go").

## 5. Run folder

Every run writes a folder `runs/user/<date>/<time>/` (its local start time), with files only:

| File | Contents |
| --- | --- |
| `report.json` | `input` (every group as used), `output` (the report, below), `score` |
| `scenario.ron` | the same input as a runnable scenario |
| `input.json` | the same input with the species inlined |
| `metrics.jsonl` | the live lines, one per sim second |
| `report.html` | input and report as tables, the life and FPS curves as inline SVG, the score bars |

`index.csv` has one row per run: date, version, platform, computer, config_id, god_seed, folder, then every input value
(`input.*`), every report number (`out.*`) and the score parts (`score.*`). Lists of numbers become one cell with `;`
between the values (for example `out.lod.cells`). `config_id` is a short hash of the input without the god seed and
machine, so runs of one config on different seeds share an id. New input keys change the `config_id`, so new runs are
not grouped with older runs of the same set-up.

## 6. Report fields (`output`)

- `seed_used`, `requested_s`, `requested_speed`, `sim_s`, `wall_s`
- `threads`: threads of this sim (1). Runs written before this field read 0: they used every thread, so their
  performance scores do not compare with new ones.
- `ended_by`: `extinction`, `time` or `low_fps`. `stopped`: `{reason, at_sim_s, at_wall_s, ms_window}` (`ms_window`: map ms per tick of each slow second; old reports call it `fps_window`) when the
  watchdog stopped the run.
- `life_lasted_s`: sim time of the last death, or the full duration (or the stop time for `low_fps`).
  `species_at_start`, `species_alive_end`, `species` (start, end, extinction time per species).
- `lod`: `enabled`, `shift` (how many levels the zoom coarsens everything), `cells` (world cells whose finest level is
  0, 1, 2 and 3; the sum is w × h; with LOD off all cells are in index 3), `map_mb` (map and DNA memory per level, MiB),
  `static_overflow` (static map entries that did not fit their slot), `dna_overflow` (DNA samples in the overflow
  lists) and `dna_lost` (DNA samples dropped because a list was full).
- `bacteria`: `killed_slow` and `killed_population` (DNAs killed, by cause), `events_slow` and `events_population`
  (bacteria that appeared), `max_ms` (highest map time that caused one) and `max_population` (the highest value that caused one, 0 for none). Creatures
  killed this way are also counted in `deaths.no_dna`.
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

`cargo test --workspace --release` (the one build the repository uses; add `--test <name>` for one file). The tests
check guarantees only, at most 3 frames each, and never creature behaviour or balance.

- I8 to I17 (`tests/i8_i12.rs`, `tests/i13_i17.rs`): input errors (I8), the report (I10), the score (I11), input stored
  with output and best (I12), the search space (I13), the search rule (I14), input.json (I15), the watchdog (I16) and
  the chain (I17).
- G1 to G4 (`tests/grass.rs`): the grass rules.
- I18 to I23 (`tests/i18_i23.rs`): the lod and viewport groups and their checks (I18), the viewport reaching the maps
  and staying (I19), the report and index keys (I20), one thread per headless sim (I21), index rows kept when four
  writers add at once (I22), and the package folder rule (I23).
