//! Kept tests: I8 input errors, I10 report, I11 score, I12 input stored with output and best.
//! They check what sim guarantees (input handling, files, formulas), not creature behaviour.

use std::path::{Path, PathBuf};

use dna::species::SpeciesRegistry;
use sim::best::{group, rank, write_best};
use sim::founders::load_pair;
use sim::report::{read_index, simplify_curve, write_index, Row, RunReport};
use sim::runner::{expand_sweep, run_scenario};
use sim::scenario::{apply_overrides, load_scenario, parse_scenario, Creature, Scenario};
use sim::score::{score, ScoreWeights};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn test_pond() -> Scenario {
    load_scenario(&manifest().join("scenarios/test_pond.ron")).unwrap()
}

fn species(name: &str) -> String {
    manifest().join("assets/species").join(name).to_string_lossy().to_string()
}

/// A fresh empty folder under the system temp dir.
fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("sim_test_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sets(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn err_of(r: Result<Scenario, sim::SimError>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.0,
    }
}

// ---- I8 input errors ---------------------------------------------------------------------------------------------

#[test]
fn i8_bad_field_names_its_path() {
    let text = r#"( run: (seconds: 60, sped: 4.0), creatures: [] )"#;
    let e = parse_scenario(text).err().expect("unknown field must fail").0;
    assert!(e.contains("run") && e.contains("sped"), "{e}");
}

#[test]
fn i8_out_of_range_value_names_its_field() {
    let e = err_of(apply_overrides(&test_pond(), &sets(&[("world.rocks.spread", "1.5")])));
    assert!(e.contains("world.rocks.spread"), "{e}");
    let e = err_of(apply_overrides(&test_pond(), &sets(&[("run.speed", "9")])));
    assert!(e.contains("run.speed"), "{e}");
}

#[test]
fn i8_wrong_set_key_names_its_path() {
    let e = err_of(apply_overrides(&test_pond(), &sets(&[("world.rokcs.spread", "0.1")])));
    assert!(e.contains("rokcs"), "{e}");
}

#[test]
fn i8_cadence_key_in_params_is_an_error() {
    let e = err_of(apply_overrides(&test_pond(), &sets(&[("params.vision.every", "10")])));
    assert!(e.contains("every"), "{e}");
    let e = err_of(apply_overrides(&test_pond(), &sets(&[("params.needs.every", "10")])));
    assert!(e.contains("every"), "{e}");
    // The same value through update_times is fine.
    apply_overrides(&test_pond(), &sets(&[("update_times.vision_scan", "10")])).unwrap();
}

#[test]
fn i8_mother_father_signature_mismatch_names_the_species() {
    let c = Creature {
        name: "odd".into(),
        mother: species("minnow_mother.ron"),
        father: species("snail_mother.ron"),
        count: 1,
        sex_ratio: None,
    };
    let mut reg = SpeciesRegistry::default();
    match load_pair(&c, &mut reg) {
        Ok(_) => panic!("minnow and snail files share a signature; pick two species with different chains"),
        Err(e) => assert!(e.0.contains("creatures.odd") && e.0.contains("signature"), "{}", e.0),
    }
}

// ---- I10 report --------------------------------------------------------------------------------------------------

#[test]
fn i10_simplify_keeps_first_last_min_and_max() {
    let pts: Vec<[f64; 2]> = (0..1000).map(|i| [i as f64, ((i as f64) * 0.05).sin() * 50.0 + (i % 7) as f64]).collect();
    let (imin, imax) = {
        let mut mn = 0;
        let mut mx = 0;
        for (i, p) in pts.iter().enumerate() {
            if p[1] < pts[mn][1] { mn = i; }
            if p[1] > pts[mx][1] { mx = i; }
        }
        (mn, mx)
    };
    let out = simplify_curve(&pts, 64);
    assert!(out.len() <= 64, "{} nodes", out.len());
    assert_eq!(out.first(), pts.first());
    assert_eq!(out.last(), pts.last());
    assert!(out.contains(&pts[imin]) && out.contains(&pts[imax]));
    assert!(out.windows(2).all(|w| w[0][0] < w[1][0]), "order kept");
    // Short curves are kept whole.
    assert_eq!(simplify_curve(&pts[..10], 64), pts[..10].to_vec());
}

#[test]
fn i10_a_short_run_writes_every_file_and_one_index_row() {
    // 0.1 s of sim (3 ticks): the files and their keys are the contract, not what happens in the pond.
    let runs = temp_dir("i10");
    let s = apply_overrides(&test_pond(), &sets(&[("run.seconds", "0.1"), ("run.curve_nodes", "16")])).unwrap();
    let out = run_scenario(&s, "i10", Some(&runs), &mut |_| {}).unwrap();
    let folder = out.folder.clone().unwrap();
    for f in ["report.json", "scenario.ron", "metrics.jsonl", "report.html"] {
        let p = folder.join(f);
        assert!(p.is_file() && std::fs::metadata(&p).unwrap().len() > 0, "{} missing or empty", p.display());
    }
    let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("report.json")).unwrap()).unwrap();
    for key in ["input", "output", "score"] {
        assert!(doc.get(key).is_some(), "report.json has no {key}");
    }
    let o = &doc["output"];
    for key in [
        "life_lasted_s", "ended_by", "curve", "curves", "lifespans", "pregnancies", "kids", "actions", "memory", "fps", "deaths",
        "food", "ms",
    ] {
        assert!(o.get(key).is_some(), "output has no {key}");
    }
    let r = &out.report;
    assert!(r.curve.len() <= 16 && !r.curve.is_empty(), "curve has {} nodes", r.curve.len());
    assert!(r.curves.values().all(|c| c.len() <= 16));
    assert!(r.fps.curve.len() <= 16);
    // Values only: max counts frames in whole wall seconds, so it means nothing for a run under a second.
    assert!(r.fps.avg.is_finite() && r.fps.avg >= 0.0 && r.fps.max.is_finite() && r.fps.max >= 0.0);
    assert_eq!(read_index(&runs).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&runs);
}

// ---- I11 score ---------------------------------------------------------------------------------------------------

fn perfect() -> RunReport {
    let mut r = RunReport { requested_s: 600.0, requested_speed: 4.0, life_lasted_s: 600.0, species_at_start: 5, species_alive_end: 5, ..Default::default() };
    r.population.start = 100;
    r.population.end = 100;
    r.population.ratio = 1.0;
    r.population.cv_second_half = 0.0;
    r.kids.births = 50;
    r.deaths.total = 50;
    r.pregnancies.females_at_start = 40;
    r.pregnancies.mothers = 40;
    for a in ["wander", "idle", "eat", "attack", "flee", "rest", "socialize", "toilet", "sleep"] {
        r.actions.starts.insert(a.into(), 10);
    }
    r.actions.success = 90;
    r.fps.avg = 120.0;
    r.fps.achieved_speed = 4.0;
    r
}

#[test]
fn i11_a_perfect_report_scores_100() {
    let s = score(&perfect(), &ScoreWeights::default());
    assert!((s.total - 100.0).abs() < 1e-9, "{}", s.total);
    assert!((s.sim_score - 100.0).abs() < 1e-9, "{}", s.sim_score);
    assert!(s.gate.is_none());
}

#[test]
fn i11_nan_or_leaks_score_zero_with_a_reason() {
    let mut r = perfect();
    r.nan_count = 3;
    let s = score(&r, &ScoreWeights::default());
    assert_eq!((s.total, s.sim_score), (0.0, 0.0));
    assert!(s.gate.unwrap().contains("NaN"));
    let mut r = perfect();
    r.leaked_entities = 1;
    assert!(score(&r, &ScoreWeights::default()).gate.unwrap().contains("leaked"));
}

#[test]
fn i11_parts_stay_in_unit_range() {
    let mut wild = perfect();
    wild.life_lasted_s = 1e9;
    wild.population.ratio = 1e9;
    wild.population.cv_second_half = -5.0;
    wild.kids.births = 1;
    wild.deaths.total = 1_000_000;
    wild.fps.avg = f64::INFINITY;
    wild.fps.achieved_speed = 1e9;
    for r in [RunReport::default(), wild] {
        let s = score(&r, &ScoreWeights::default());
        let p = &s.parts;
        for v in [p.survival, p.stability, p.reproduction, p.behaviour, p.performance] {
            assert!((0.0..=1.0).contains(&v), "part {v}");
        }
        assert!((0.0..=100.0).contains(&s.total) && (0.0..=100.0).contains(&s.sim_score));
    }
}

#[test]
fn i11_weights_are_normalised_and_sim_score_ignores_performance() {
    let mut r = perfect();
    r.fps.avg = 0.0;
    r.fps.achieved_speed = 0.0; // performance part = 0
    let w = ScoreWeights::default();
    let doubled = ScoreWeights { survival: 0.6, stability: 0.4, reproduction: 0.3, behaviour: 0.3, performance: 0.4 };
    let (a, b) = (score(&r, &w), score(&r, &doubled));
    assert!((a.total - b.total).abs() < 1e-9, "{} vs {}", a.total, b.total);
    assert!((a.total - 80.0).abs() < 1e-9, "performance weighs 0.20: {}", a.total);
    assert!((a.sim_score - 100.0).abs() < 1e-9, "sim_score {}", a.sim_score);
}

// ---- I12 input stored with output, sweep, best -------------------------------------------------------------------

#[test]
fn i12_sweep_stores_input_with_output() {
    let runs = temp_dir("i12");
    let base = apply_overrides(&test_pond(), &sets(&[("run.seconds", "0.1")])).unwrap();
    let sweeps = vec![
        ("world.rocks.spread".to_string(), vec!["0.02".to_string(), "0.06".to_string()]),
        ("world.algae.spread".to_string(), vec!["0.1".to_string(), "0.2".to_string()]),
    ];
    let all = expand_sweep(&base, &sweeps, 2).unwrap();
    assert_eq!(all.len(), 8);
    let mut folders = Vec::new();
    for s in &all {
        folders.push(run_scenario(s, "i12", Some(&runs), &mut |_| {}).unwrap().folder.unwrap());
    }
    let rows = read_index(&runs).unwrap();
    assert_eq!(rows.len(), 8);
    for f in &folders {
        let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.join("report.json")).unwrap()).unwrap();
        let input: Scenario = serde_json::from_value(doc["input"].clone()).unwrap();
        let ron_input = load_scenario(&f.join("scenario.ron")).unwrap();
        assert_eq!(input.world, ron_input.world, "{}", f.display());
        assert_eq!(input.god_seed, ron_input.god_seed);
        assert_eq!(input.update_times, ron_input.update_times);
        assert!(!input.machine.platform.is_empty() && !input.machine.computer.is_empty());
        let key = sim::report::folder_key(&runs, f);
        assert_eq!(key.split('/').count(), 2, "run folder is <date>/<time>: {key}");
        let row = rows.iter().find(|r| r.get("folder") == Some(&key)).expect("row for folder");
        assert_eq!(row["input.world.rocks.spread"].parse::<f32>().unwrap(), input.world.rocks.spread);
        assert_eq!(row["input.world.algae.spread"].parse::<f32>().unwrap(), input.world.algae.spread);
        assert_eq!(row["god_seed"], input.god_seed.unwrap().to_string());
    }
    let mut ids: Vec<&String> = rows.iter().map(|r| &r["config_id"]).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 4, "4 configs, 2 seeds each share an id");
    let _ = std::fs::remove_dir_all(&runs);
}

fn row(id: &str, total: f64, sim: f64, date: &str) -> Row {
    let mut r = Row::new();
    for (k, v) in [
        ("date", date.to_string()),
        ("platform", "test-platform".into()),
        ("computer", "test-pc".into()),
        ("config_id", id.into()),
        ("score.total", total.to_string()),
        ("score.sim_score", sim.to_string()),
    ] {
        r.insert(k.into(), v);
    }
    r
}

#[test]
fn i12_best_ranks_by_mean_minus_half_std() {
    // a: mean 70, std 0 → 70. b: mean 75, std ≈ 14.1 → ≈ 67.9. c: mean 50 → 50.
    let rows = vec![
        row("a", 70.0, 70.0, "1"), row("a", 70.0, 70.0, "2"),
        row("b", 85.0, 85.0, "3"), row("b", 65.0, 65.0, "4"),
        row("c", 50.0, 50.0, "5"), row("c", 50.0, 50.0, "6"),
    ];
    let ranked: Vec<String> = rank(group(&rows)).into_iter().map(|g| g.config_id).collect();
    assert_eq!(ranked, ["a", "b", "c"]);
}

#[test]
fn i12_best_writes_html_and_a_loadable_scenario() {
    let runs = temp_dir("i12best");
    let base = apply_overrides(&test_pond(), &sets(&[("run.seconds", "0.1")])).unwrap();
    for s in expand_sweep(&base, &[("world.weed.spread".to_string(), vec!["0.05".into(), "0.15".into()])], 1).unwrap() {
        run_scenario(&s, "best", Some(&runs), &mut |_| {}).unwrap();
    }
    let (html, ron) = write_best(&runs, None).unwrap();
    assert!(std::fs::read_to_string(&html).unwrap().contains("<html"));
    let ron = ron.expect("best_scenario.ron");
    load_scenario(Path::new(&ron)).unwrap();
    // An index with only hand-made rows still ranks.
    write_index(&runs, &[row("x", 10.0, 10.0, "1")]).unwrap();
    assert_eq!(read_index(&runs).unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&runs);
}
