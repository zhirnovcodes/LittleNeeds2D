//! Tests I18 to I23 (sim-v0.1.0 section 9): input groups lod and viewport, the viewport reaching the maps, the report's
//! new keys, one thread per headless sim, safe index rows with two sims at once, and the portable package's folders.
//! They check guarantees (checks, files, keys, thread ids, folders), never behaviour or timing. At most 3 frames each.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread::ThreadId;

use bevy_app::{FixedMain, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_math::IVec2;
use ln_core::{Lod, WorldSize};
use lod::{zone_rects, LodState, Viewport, Zone};
use sim::report::{append_index, data_dir_from, read_index, runs_dir_from, Row};
use sim::runner::{build_app, run_scenario};
use sim::scenario::{apply_overrides, load_scenario, parse_scenario, Scenario};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A fresh empty folder under the system temp dir.
fn temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("sim_i18_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sets(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A minimal scenario text: one creature group, every other group left out, plus `extra` groups.
fn text_with(extra: &str) -> String {
    format!("(creatures: [(name: \"minnow\", mother: \"m.ron\", father: \"f.ron\", count: 10)], {extra})")
}

fn err_text(text: &str) -> String {
    match parse_scenario(text) {
        Ok(_) => panic!("expected an error for {text}"),
        Err(e) => e.0,
    }
}

// ---- I18 input groups ----------------------------------------------------------------------------------------------

/// I18: a zoom outside lod.zoom_min..=lod.zoom_max is an error that names viewport.zoom.
#[test]
fn i18_zoom_out_of_range_names_the_field() {
    assert!(err_text(&text_with("viewport: (zoom: 2.0)")).contains("viewport.zoom"));
    assert!(err_text(&text_with("viewport: (zoom: 20.0)")).contains("viewport.zoom"));
}

/// I18: LOD has no switch: an old file with `lod: (enabled: ...)` is an error that names the key.
#[test]
fn i18_lod_enabled_key_is_refused() {
    assert!(err_text(&text_with("lod: (enabled: false)")).contains("enabled"));
}

/// I18: a centre outside the world (cells) is an error that names viewport.centre; the default centre is fine.
#[test]
fn i18_centre_outside_the_world_names_the_field() {
    // The default world is 256 x 160 cells.
    assert!(err_text(&text_with("viewport: (centre: Some((300.0, 10.0)))")).contains("viewport.centre"));
    assert!(parse_scenario(&text_with("viewport: (centre: None)")).is_ok());
}

/// I18: the lod ranges and screen size are checked, each error naming its field.
#[test]
fn i18_lod_ranges_name_their_fields() {
    assert!(err_text(&text_with("lod: (zoom_min: 0.0)")).contains("lod.zoom_min"));
    assert!(err_text(&text_with("lod: (zoom_min: 6.0, zoom_max: 5.0)")).contains("lod.zoom_max"));
    assert!(err_text(&text_with("lod: (screen_px: (32, 1080))")).contains("lod.screen_px"));
}

/// I18: an unknown key in either group is an error that names the group and the key.
#[test]
fn i18_unknown_keys_fail_with_their_path() {
    let e = err_text(&text_with("lod: (zoom: 3.0)"));
    assert!(e.contains("lod") && e.contains("zoom"), "{e}");
    let e = err_text(&text_with("viewport: (zoom: 8.0, centr: None)"));
    assert!(e.contains("centr"), "{e}");
}

/// I18: an override that leaves the range is refused with the field's name (checks run after --set too).
#[test]
fn i18_override_out_of_range_is_refused() {
    let base = parse_scenario(&text_with("")).unwrap();
    let e = apply_overrides(&base, &sets(&[("viewport.zoom", "2")])).err().expect("expected an error").0;
    assert!(e.contains("viewport.zoom"), "{e}");
}

/// I18: a file without the groups loads with the default LOD, at zoom 8; an old input.json (no groups) does the same.
#[test]
fn i18_file_without_groups_loads_with_default_lod() {
    let s = parse_scenario(&text_with("")).unwrap();
    assert_eq!(s.viewport.zoom, 8.0);
    let old: Scenario = serde_json::from_value(serde_json::json!({
        "creatures": [{ "name": "minnow", "mother": "m.ron", "father": "f.ron", "count": 3 }]
    }))
    .unwrap();
    old.validate().unwrap();
}

// ---- I19 the viewport reaches the maps and stays ---------------------------------------------------------------------

/// I19: 3 ticks on a 512 x 320 world (the lake scenario, shrunk) with no creatures: LodState has the zones of the
/// viewport, and the Viewport resource is what the scenario gave (nothing moved it).
#[test]
fn i19_viewport_reaches_the_maps_and_stays() {
    let base = load_scenario(&manifest().join("scenarios/lake.ron")).unwrap();
    let mut s = apply_overrides(&base, &sets(&[("world.w", "512"), ("world.h", "320")])).unwrap();
    for c in &mut s.creatures {
        c.count = 0;
    }
    let mut app = build_app(&s, None).unwrap();
    app.update(); // the first frame: Startup builds LodState from the viewport
    for _ in 0..3 {
        app.world_mut().run_schedule(FixedMain);
    }
    let settings = s.lod_settings();
    let vp = s.viewport();
    let world = WorldSize { w: s.world.w, h: s.world.h };
    let st = app.world().resource::<LodState>();
    assert_eq!(st.zone_rects, zone_rects(&settings, world, &vp, st.shift));
    // The default centre is the middle of the lake: (256, 160) cells. Zone A is the window of level 3 - shift around it.
    assert_eq!(st.zone_rects[0], st.level_rect(Lod(3 - st.shift)));
    assert_eq!(st.zone_of(IVec2::new(256, 160)), Zone::A);
    assert_eq!(*app.world().resource::<Viewport>(), vp);
}

// ---- I20 the report has the new keys ---------------------------------------------------------------------------------

/// I20: a 0.1 s run: threads and the lod keys are in the report and the index row, and lod.cells sums to w x h.
#[test]
fn i20_report_and_index_have_the_new_keys() {
    let base = load_scenario(&manifest().join("scenarios/pond.ron")).unwrap();
    let s = apply_overrides(&base, &sets(&[("run.seconds", "0.1"), ("run.speed", "1"), ("world.w", "256"), ("world.h", "160")])).unwrap();
    let root = temp_dir("report");
    let out = run_scenario(&s, "i20", Some(&root), &mut |_| {}).unwrap();
    let cells_total = (s.world.w as u64) * (s.world.h as u64);
    assert_eq!(out.report.threads, 1);
    // This world is smaller than the screen, so at x1 every cell is at full detail.
    assert_eq!(out.report.lod.cells, [0, 0, 0, cells_total]);

    let rows = read_index(&root).unwrap();
    assert_eq!(rows.len(), 1);
    let row: &Row = &rows[0];
    for key in [
        "out.threads",
        "out.lod.shift",
        "out.lod.cells",
        "out.lod.map_mb",
        "out.lod.static_overflow",
        "out.lod.dna_overflow",
        "out.lod.dna_lost",
    ] {
        assert!(row.contains_key(key), "index row has no {key}");
    }
    assert_eq!(row["out.threads"], "1");
    let cells: Vec<u64> = row["out.lod.cells"].split(';').map(|v| v.parse().unwrap()).collect();
    assert_eq!(cells.iter().sum::<u64>(), cells_total);
}

// ---- I21 one thread per headless sim ---------------------------------------------------------------------------------

#[derive(Component)]
struct Probe;

/// The thread ids a probe system saw, through a par_iter over the probes.
#[derive(Resource, Default)]
struct Seen(Mutex<HashSet<ThreadId>>);

fn probe(q: Query<&Probe>, seen: Res<Seen>) {
    q.par_iter().for_each(|_| {
        seen.0.lock().unwrap().insert(std::thread::current().id());
    });
}

/// I21: with one frame and one tick, a parallel loop over 300 entities runs only on the calling thread.
#[test]
fn i21_headless_sim_stays_on_one_thread() {
    let s = load_scenario(&manifest().join("scenarios/test_pond.ron")).unwrap();
    let mut app = build_app(&s, None).unwrap();
    app.init_resource::<Seen>();
    app.world_mut().spawn_batch((0..300).map(|_| Probe));
    app.add_systems(FixedUpdate, probe);
    app.update();
    app.world_mut().run_schedule(FixedMain);
    let seen = app.world().resource::<Seen>().0.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the probe did not run");
    assert_eq!(seen, HashSet::from([std::thread::current().id()]));
}

// ---- I22 two sims lose no index rows ---------------------------------------------------------------------------------

/// I22: 4 threads each add 5 rows to one runs folder (as 4 sims would): the index has all 20.
#[test]
fn i22_concurrent_index_rows_are_all_kept() {
    let root = temp_dir("index");
    let handles: Vec<_> = (0..4)
        .map(|t| {
            let root = root.clone();
            std::thread::spawn(move || {
                for i in 0..5 {
                    let mut row = Row::new();
                    row.insert("date".into(), "2026-12-20 12:00:00".into());
                    row.insert("label".into(), format!("t{t}_{i}"));
                    row.insert("folder".into(), format!("2026-12-20/12_00_{t}{i}"));
                    append_index(&root, row).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let rows = read_index(&root).unwrap();
    assert_eq!(rows.len(), 20);
    let labels: HashSet<String> = rows.iter().map(|r| r["label"].clone()).collect();
    assert_eq!(labels.len(), 20);
}

// ---- I23 the package finds its own files -----------------------------------------------------------------------------

/// I23: a folder with chains/ is its own data folder, and its runs go to its runs/; one without falls back to the
/// repository.
#[test]
fn i23_package_folder_is_its_own_data_folder() {
    let repo_data = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_runs = repo_data.join("..").join("..").join("runs").join("user");

    let pkg = temp_dir("pkg");
    std::fs::create_dir_all(pkg.join("chains")).unwrap();
    assert_eq!(data_dir_from(Some(&pkg)), pkg);
    assert_eq!(runs_dir_from(Some(&pkg)), pkg.join("runs"));

    let plain = temp_dir("plain");
    assert_eq!(data_dir_from(Some(&plain)), repo_data);
    assert_eq!(runs_dir_from(Some(&plain)), repo_runs);
    assert_eq!(data_dir_from(None), repo_data);
    assert_eq!(runs_dir_from(None), repo_runs);
}
