//! Rev 4 tests: I13 search space, I14 search rule, I15 input.json, I16 FPS watchdog, I17 chain.
//! They check what sim guarantees (grids, the search rule, files, the watchdog, the chain's files). They do not check
//! balance or how fast the pond runs. The simulation is not deterministic, so no test compares two real runs.

use std::collections::HashSet;
use std::path::PathBuf;

use dna::species::{file_to_dna, parse_species};
use ln_core::SimRng;
use sim::chain::{run_chain, Case, CaseResult, ChainFile};
use sim::input::{load_input, parse_input, save_input, species_of, FORMAT};
use sim::report::{config_id, read_index};
use sim::input::Input;
use sim::report::RunDest;
use sim::runner::{build_app, run_input_clocked};
use sim::scenario::{load_scenario, Scenario};
use sim::search::{nudge, random_setup, search_loop, Candidate, KnobFile, Mode, SearchFile, SearchSpace, Setup};
use sim::watchdog::{Stop, Watchdog, WatchdogCfg};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn test_pond() -> Scenario {
    load_scenario(&manifest().join("scenarios/test_pond.ron")).unwrap()
}

/// A fresh empty folder under the system temp dir.
fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("sim_test_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn knob_space() -> SearchSpace {
    SearchSpace::from_file(&[
        KnobFile { key: "world.rocks.spread".into(), min: Some(0.0), max: Some(0.10), step: Some(0.01), values: None },
        KnobFile { key: "world.algae.spread".into(), min: Some(0.05), max: Some(0.30), step: Some(0.05), values: None },
        KnobFile {
            key: "world.algae.size".into(),
            min: None,
            max: None,
            step: None,
            values: Some(vec!["(2.0, 6.0)".into(), "(4.0, 10.0)".into()]),
        },
        KnobFile { key: "creatures.minnow.count".into(), min: Some(40.0), max: Some(200.0), step: Some(20.0), values: None },
        KnobFile { key: "creatures.pike.count".into(), min: Some(1.0), max: Some(8.0), step: Some(1.0), values: None },
        KnobFile {
            key: "update_times.vision_scan".into(),
            min: None,
            max: None,
            step: None,
            values: Some(vec!["5".into(), "10".into(), "15".into(), "30".into()]),
        },
    ])
    .unwrap()
}

/// The spawn chunks lie inside the world, do not overlap, the first one holds the middle, and every founder is in one.
#[test]
fn i25_founders_start_in_the_spawn_chunks() {
    use sim::founders::spawn_spots;
    use sim::scenario::SpawnCfg;
    for (w, h, chunk, chunks, want) in [(2048, 2048, 128, 4, 4), (256, 160, 128, 4, 1), (64, 64, 128, 4, 1), (384, 128, 128, 9, 3)] {
        let cfg = SpawnCfg { chunk, chunks };
        let spots = spawn_spots(maps::WorldSize { w, h }, Some(&cfg), &mut SimRng::from_seed(3));
        assert_eq!(spots.len(), want, "{w}x{h}");
        let mid = ln_core::Vec2::new(w as f32, h as f32) / 20.0;
        assert!(spots[0].0.cmple(mid).all() && spots[0].1.cmpge(mid).all(), "{w}x{h}: the first holds the middle");
        for (i, a) in spots.iter().enumerate() {
            assert!(a.0.min_element() > 0.0 && a.1.x < w as f32 / 10.0 && a.1.y < h as f32 / 10.0, "{w}x{h}: {a:?}");
            assert!(a.0.cmplt(a.1).all(), "{w}x{h}: empty spot {a:?}");
            for b in &spots[..i] {
                assert!(a.1.cmple(b.0 + 1e-3).any() || b.1.cmple(a.0 + 1e-3).any(), "{w}x{h}: {a:?} overlaps {b:?}");
            }
        }
    }
    let mut s = test_pond();
    (s.world.w, s.world.h) = (512, 512);
    s.world.spawn = Some(SpawnCfg { chunk: 64, chunks: 3 });
    let mut app = build_app(&s, None).unwrap();
    let world = app.world_mut();
    let mut q = world.query_filtered::<&ln_core::Transform2, bevy_ecs::query::With<sim::lifecycle::Lifespan>>();
    // On the 64-cell grid around the middle, the founders fill at most 3 squares.
    let squares: HashSet<(i32, i32)> =
        q.iter(world).map(|t| ((t.pos * 10.0 - 256.0) / 64.0 + 0.5).floor()).map(|c| (c.x as i32, c.y as i32)).collect();
    assert!(squares.contains(&(0, 0)) && squares.len() <= 3, "{squares:?}");
}

/// Every picked position is a real grid position, its text reads back as the grid value, and it is inside the range.
fn check_on_grid(space: &SearchSpace, setup: &Setup) {
    for (k, idx) in &setup.picks {
        let knob = &space.knobs[*k];
        assert!(*idx < knob.len(), "{}: position {idx} is off the grid", knob.key);
        if let Some(v) = knob.number(*idx) {
            let back: f64 = knob.text(*idx).parse().unwrap();
            assert!((back - v).abs() < 1e-9, "{}: text {} is not the grid value {v}", knob.key, knob.text(*idx));
            let (min, step, n) = match &knob.grid {
                sim::search::Grid::Range { min, step, n } => (*min, *step, *n),
                _ => unreachable!(),
            };
            assert!(v >= min - 1e-9 && v <= min + (n - 1) as f64 * step + 1e-9, "{}: {v} is outside the range", knob.key);
            let steps = (v - min) / step;
            assert!((steps - steps.round()).abs() < 1e-6, "{}: {v} is not on the step grid", knob.key);
        }
    }
}

// ---- I13 search space ---------------------------------------------------------------------------------------------

#[test]
fn i13_random_setups_stay_on_the_grid_and_change_few_knobs() {
    let space = knob_space();
    let mut rng = SimRng::from_seed(42);
    for _ in 0..1000 {
        let s = random_setup(&space, &mut rng, 4);
        assert!(!s.picks.is_empty() && s.picks.len() <= 4, "{} knobs changed", s.picks.len());
        check_on_grid(&space, &s);
    }
}

#[test]
fn i13_nudges_change_few_knobs_by_few_steps_and_stay_on_the_grid() {
    let space = knob_space();
    // The base sits in the middle of every knob, so nudges can go both ways.
    let base_idx: Vec<usize> = space.knobs.iter().map(|k| k.len() / 2).collect();
    let mut rng = SimRng::from_seed(43);
    for _ in 0..1000 {
        let from = random_setup(&space, &mut rng, 4);
        let to = nudge(&space, &base_idx, &from, &mut rng, 2, 1);
        check_on_grid(&space, &to);
        let mut changed = 0;
        for k in 0..space.knobs.len() {
            let (a, b) = (from.current(&base_idx, k) as i64, to.current(&base_idx, k) as i64);
            if a != b {
                changed += 1;
                assert!((a - b).abs() <= 1, "knob {k} moved {} steps", (a - b).abs());
            }
        }
        assert!(changed <= 2, "{changed} knobs changed");
    }
}

#[test]
fn i13_the_same_search_seed_gives_the_same_sequence() {
    let space = knob_space();
    let base_idx: Vec<usize> = space.knobs.iter().map(|k| k.len() / 2).collect();
    let sequence = |seed: u64| -> Vec<Setup> {
        let mut r = SimRng::from_seed(seed);
        let mut out = Vec::new();
        for _ in 0..200 {
            let s = random_setup(&space, &mut r, 4);
            out.push(nudge(&space, &base_idx, &s, &mut r, 2, 1));
        }
        out
    };
    assert_eq!(sequence(9), sequence(9));
    assert_ne!(sequence(9), sequence(10));
}

// ---- I14 search rule ----------------------------------------------------------------------------------------------

#[test]
fn i14_search_rule_random_below_good_nudge_from_best_no_repeats() {
    let base = test_pond();
    let space = knob_space();
    let base_idx = space.base_indexes(&base).unwrap();
    let file = SearchFile { base: "unused".into(), seed: 5, runs: 30, repeat: 1, good_score: 60.0, random_knobs: 3, nudge_knobs: 2, nudge_steps: 1, ..Default::default() };

    // The stub: every third candidate scores 70 (at or above good_score), the others score below it.
    let mut n = 0usize;
    let mut stub_ids: Vec<String> = Vec::new();
    let cands: Vec<Candidate> = search_loop(
        &file,
        &space,
        &base,
        &base_idx,
        |cfg, _i, _mode| {
            let v = if n % 3 == 0 { 70.0 } else { ((n * 37) % 55) as f64 };
            n += 1;
            stub_ids.push(config_id(cfg));
            Ok(v)
        },
        |_| {},
    )
    .unwrap();

    assert_eq!(cands.len(), 30);
    assert_eq!(cands[0].mode, Mode::Base);
    // Every config the stub saw is a different one.
    let unique: HashSet<&String> = stub_ids.iter().collect();
    assert_eq!(unique.len(), stub_ids.len(), "a config was run twice");
    assert!(cands.iter().filter(|c| c.value.is_some()).all(|c| c.mode != Mode::Skipped));

    let (mut randoms, mut nudges) = (0, 0);
    let mut best_so_far: Option<f64> = None;
    for (pos, c) in cands.iter().enumerate() {
        if pos > 0 {
            let prev = &cands[pos - 1];
            match prev.value {
                Some(v) if v < 60.0 => assert_eq!(c.mode, Mode::Random, "after {v} the next candidate must be random"),
                Some(_) => assert_eq!(c.mode, Mode::Nudge, "after a score at or above good_score the next must be a nudge"),
                None => assert_eq!(c.mode, Mode::Random),
            }
        }
        match c.mode {
            Mode::Random => randoms += 1,
            Mode::Nudge => {
                nudges += 1;
                // The nudge starts from the best so far: the earliest candidate with the highest value before it.
                let mut best: Option<&Candidate> = None;
                for p in &cands[..pos] {
                    if let Some(v) = p.value {
                        if best.map_or(true, |b| v > b.value.unwrap()) {
                            best = Some(p);
                        }
                    }
                }
                let best = best.expect("a nudge needs a best so far");
                let mut changed = 0;
                for k in 0..space.knobs.len() {
                    let (a, b) = (best.setup.current(&base_idx, k) as i64, c.setup.current(&base_idx, k) as i64);
                    if a != b {
                        changed += 1;
                        assert!((a - b).abs() <= file.nudge_steps as i64, "nudge moved knob {k} too far");
                    }
                }
                assert!(changed <= file.nudge_knobs as usize, "nudge changed {changed} knobs");
            }
            _ => {}
        }
        if let Some(v) = c.value {
            best_so_far = Some(best_so_far.map_or(v, |b: f64| b.max(v)));
        }
        assert_eq!(c.best_so_far, best_so_far, "candidate {} keeps the best value", c.index);
    }
    assert!(randoms > 0 && nudges > 0, "the stub should exercise both paths ({randoms} random, {nudges} nudge)");
}

// ---- I15 input.json -----------------------------------------------------------------------------------------------

#[test]
fn i15_save_then_load_gives_the_same_scenario_and_species_and_needs_no_files() {
    let dir = temp_dir("i15");
    let species_dir = dir.join("species");
    std::fs::create_dir_all(&species_dir).unwrap();

    // Copies of the species files, so the test can delete them later.
    let mut s = test_pond();
    for c in &mut s.creatures {
        for (field, path) in [("mother", &mut c.mother), ("father", &mut c.father)] {
            let src = PathBuf::from(path.clone());
            let dst = species_dir.join(format!("{}_{field}.ron", c.name));
            std::fs::copy(&src, &dst).unwrap();
            *path = dst.display().to_string();
        }
    }
    let prepared = s.prepare();
    let species = species_of(&prepared).unwrap();
    let json = dir.join("input.json");
    save_input(&json, &prepared, &species).unwrap();

    let loaded = load_input(&json).unwrap();
    // Creature paths are stored as bare file names (species are inlined; no machine paths in the file).
    let mut expected = prepared.clone();
    for c in &mut expected.creatures {
        for p in [&mut c.mother, &mut c.father] {
            *p = PathBuf::from(p.as_str()).file_name().unwrap().to_string_lossy().to_string();
        }
    }
    assert_eq!(loaded.scenario, expected, "the scenario survives the round trip");
    let back = loaded.species.clone().expect("input.json inlines its species");
    for c in &prepared.creatures {
        let text = std::fs::read_to_string(species_dir.join(format!("{}_mother.ron", c.name))).unwrap();
        let from_file = file_to_dna(&parse_species(&text).unwrap()).unwrap();
        let from_json = file_to_dna(&back[&c.name].mother).unwrap();
        assert_eq!(from_file, from_json, "{} mother DNA", c.name);
    }

    // With every species file deleted, the input still loads and its founders can be built.
    std::fs::remove_dir_all(&species_dir).unwrap();
    let again = load_input(&json).unwrap();
    assert!(build_app(&again.scenario, again.species.as_ref()).is_ok(), "founders from inlined species");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn i15_a_newer_version_is_a_clear_error() {
    let text = serde_json::json!({ "format": FORMAT, "version": 99, "scenario": {}, "species": {} }).to_string();
    let e = parse_input(&text).err().expect("version 99 must not load").0;
    assert!(e.contains("version 99") && e.contains("not supported"), "{e}");
    let text = serde_json::json!({ "format": "something.else", "version": 1, "scenario": {}, "species": {} }).to_string();
    let e = parse_input(&text).err().expect("another format must not load").0;
    assert!(e.contains("format"), "{e}");
}

// ---- I16 map-time watchdog ----------------------------------------------------------------------------------------

/// Feeds the watchdog every 0.1 s of wall time up to `until`, 3 ticks per 0.1 s, with the cumulative map ms given by
/// `ms_at` (a function of wall time). Returns the first stop.
fn feed_until(cfg: &WatchdogCfg, ms_at: impl Fn(f64) -> f64, until: f64) -> Option<Stop> {
    let mut d = Watchdog::new(cfg);
    let mut k = 0u32;
    loop {
        let t = k as f64 / 10.0;
        if t > until + 1e-9 {
            return None;
        }
        if let Some(s) = d.feed(t, ms_at(t), k as u64 * 3) {
            return Some(s);
        }
        k += 1;
    }
}

fn cfg() -> WatchdogCfg {
    WatchdogCfg { max_ms: 40.0, for_s: 10.0, grace_s: 5.0 }
}

/// Cumulative ms of a run that costs `ms` per tick (30 ticks per wall second) in each stretch of `slow_from..slow_to`.
fn cost(slow_from: f64, slow_to: f64, fast: f64, slow: f64) -> impl Fn(f64) -> f64 {
    move |t: f64| {
        let per_s = |ms: f64| ms * 30.0;
        let a = t.min(slow_from);
        let b = (t.min(slow_to) - slow_from).max(0.0);
        let c = (t - slow_to).max(0.0);
        per_s(fast) * a + per_s(slow) * b + per_s(fast) * c
    }
}

#[test]
fn i16_no_stop_during_the_grace() {
    // 100 ms per tick the whole time, but everything up to 5 s is grace.
    assert!(feed_until(&cfg(), cost(0.0, 1e9, 5.0, 100.0), 5.0).is_none());
}

#[test]
fn i16_a_dip_shorter_than_for_s_does_not_stop() {
    // 5 ms per tick, then 100 ms for 8 s, then 5 ms again.
    assert!(feed_until(&cfg(), cost(10.0, 18.0, 5.0, 100.0), 30.0).is_none());
}

#[test]
fn i16_a_dip_of_for_s_stops_at_the_right_time() {
    // 5 ms per tick until 10 s, then 100 ms for ever. The slow stretch starts at 10 s and lasts for_s (10 s): stop at 20 s.
    let stop = feed_until(&cfg(), cost(10.0, 1e9, 5.0, 100.0), 30.0).expect("a 10 s slow stretch must stop the run");
    assert!((stop.at_wall_s - 20.0).abs() < 1e-6, "stopped at {}", stop.at_wall_s);
    assert_eq!(stop.ms_window.len(), 10);
    assert!(stop.ms_window.iter().all(|f| (f - 100.0).abs() < 1e-6));
    assert!(stop.reason.contains("40 ms per tick"), "{}", stop.reason);
}

#[test]
fn i16_the_fps_does_not_matter_only_the_map_ms() {
    // Few ticks per wall second (a low FPS) at a cheap tick never stops: 1 tick per 0.1 s at 5 ms.
    let mut d = Watchdog::new(&cfg());
    for k in 0..300u32 {
        assert!(d.feed(k as f64 / 10.0, k as f64 * 5.0, k as u64).is_none());
    }
}

#[test]
fn i16_a_window_without_ticks_is_not_slow() {
    let mut d = Watchdog::new(&WatchdogCfg { max_ms: 40.0, for_s: 1.0, grace_s: 0.0 });
    for k in 0..40u32 {
        assert!(d.feed(k as f64, 1000.0, 7).is_none());
    }
}

#[test]
fn i16_a_run_group_without_the_key_has_the_watchdog_on() {
    let run = |text: &str| sim::scenario::parse_ron::<sim::scenario::Run>(text, "run").unwrap().watchdog;
    assert_eq!(run("(seconds: 60)"), Some(WatchdogCfg::default()));
    assert_eq!(run("(seconds: 60, watchdog: None)"), None, "None still turns it off");
}

#[test]
fn i16_none_is_no_watchdog() {
    assert!(Watchdog::for_cfg(&None).is_none());
}

#[test]
fn i16_a_slow_run_ends_with_low_fps_in_its_report() {
    // A fake wall clock: every frame takes 1 s. max_ms is so small that any measured tick is above it; with no grace and
    // for_s 2, the watchdog stops it on the third frame (the run is 0.1 s, 3 ticks, as all sim runs in tests).
    let mut s = test_pond();
    s.run.seconds = 0.1;
    s.run.watchdog = Some(WatchdogCfg { max_ms: 1e-9, for_s: 2.0, grace_s: 0.0 });
    let dir = temp_dir("i16");
    let dest = RunDest { root: &dir, extra: Vec::new() };
    let mut wall = 0.0;
    let mut clock = || {
        wall += 1.0;
        wall
    };
    let out = run_input_clocked(&Input { scenario: s, species: None }, "i16_slow", Some(&dest), &mut |_| {}, &mut clock).unwrap();
    assert_eq!(out.report.ended_by, "low_fps");
    let st = out.report.stopped.clone().expect("the report records the stop");
    assert!(st.at_sim_s < 1.0 && !st.reason.is_empty(), "stopped at {} s sim", st.at_sim_s);
    assert!(out.score.total.is_finite(), "the score is still computed");
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.folder.unwrap().join("report.json")).unwrap()).unwrap();
    assert_eq!(doc["output"]["ended_by"], "low_fps");
    assert!(doc["output"]["stopped"]["reason"].is_string());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- I17 chain ----------------------------------------------------------------------------------------------------

fn short_case(name: &str, sets: &[&str]) -> Case {
    let path = manifest().join("scenarios/test_pond.ron").display().to_string();
    let mut set: Vec<String> = vec!["run.seconds=0.1".into()];
    set.extend(sets.iter().map(|s| s.to_string()));
    Case { name: name.into(), input: Some(path), search: None, set }
}

#[test]
fn i17_chain_runs_the_good_cases_in_order_and_logs_the_bad_one() {
    let runs = temp_dir("i17");
    let chain = ChainFile {
        name: "i17".into(),
        loops: 1,
        cases: vec![
            short_case("first", &[]),
            Case { name: "bad".into(), input: Some("missing_input.json".into()), search: None, set: vec![] },
            short_case("third", &["creatures.minnow.count=20"]),
        ],
    };
    let mut seen: Vec<CaseResult> = Vec::new();
    let out = run_chain(&chain, &runs, &runs, &mut |_| {}, &mut |c| seen.push(c.clone())).unwrap();

    let names: Vec<&str> = out.cases.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["first", "bad", "third"]);
    let status: Vec<&str> = out.cases.iter().map(|c| c.status.as_str()).collect();
    assert_eq!(status, ["ok", "error", "ok"]);
    assert!(out.cases[1].error.as_ref().unwrap().contains("missing_input.json"));
    assert_eq!(seen.len(), 3, "every case is reported as it ends");

    // Each good case has its own flat run folder <date>/<time> with its files; the bad one has none.
    for c in [&out.cases[0], &out.cases[2]] {
        let key = c.folder.as_ref().expect("folder of a good case");
        assert_eq!(key.split('/').count(), 2, "run folder is <date>/<time>: {key}");
        let f = runs.join(key);
        for file in ["input.json", "report.json", "report.html", "metrics.jsonl"] {
            assert!(f.join(file).is_file(), "{} missing in {}", file, c.name);
        }
        assert!(std::fs::read_dir(&f).unwrap().all(|e| e.unwrap().path().is_file()), "no nested folders in {key}");
        let inp = load_input(&f.join("input.json")).unwrap();
        assert_eq!(inp.scenario.run.seconds, 0.1);
    }
    assert!(out.cases[1].folder.is_none());
    let chain_json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.folder.join("chain.json")).unwrap()).unwrap();
    assert_eq!(chain_json["cases"].as_array().unwrap().len(), 3);

    // index.csv has the good cases, in order, with chain and case columns.
    let rows = read_index(&runs).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["case"], "first");
    assert_eq!(rows[1]["case"], "third");
    assert!(rows.iter().all(|r| r.get("chain").map(|c| !c.is_empty()).unwrap_or(false)));
    let _ = std::fs::remove_dir_all(&runs);
}

/// I17: `loops` runs the whole list again, every run in its own folder. Left out, the list runs once.
#[test]
fn i17_loops_repeat_the_cases() {
    let runs = temp_dir("i17_loops");
    let chain = ChainFile { name: "loops".into(), loops: 2, cases: vec![short_case("a", &["god_seed=null"])] };
    let out = run_chain(&chain, &runs, &runs, &mut |_| {}, &mut |_| {}).unwrap();
    assert_eq!(out.cases.len(), 2);
    assert!(out.cases.iter().all(|c| c.status == "ok" && c.ended.is_some()), "{:?}", out.cases);
    assert_ne!(out.cases[0].folder, out.cases[1].folder);
    assert_eq!(sim::scenario::parse_ron::<ChainFile>("(name: \"x\")", "chain").unwrap().loops, 1);
    let _ = std::fs::remove_dir_all(&runs);
}

/// I17: a chain that repeats for ever still ends when every case fails.
#[test]
fn i17_endless_chain_of_failing_cases_ends() {
    let runs = temp_dir("i17_bad");
    let bad = Case { name: "bad".into(), input: Some("missing_input.json".into()), search: None, set: vec![] };
    let chain = ChainFile { name: "bad".into(), loops: 0, cases: vec![bad] };
    let out = run_chain(&chain, &runs, &runs, &mut |_| {}, &mut |_| {}).unwrap();
    assert_eq!(out.cases.len(), 1);
    let _ = std::fs::remove_dir_all(&runs);
}
