//! Report tests R1 to R3. They check guarantees only: the h/m/s duration format, the extinction list built from the
//! Recorder's ticks (founders and born species, sorted by time), and the report page's Extinctions heading. Pure
//! functions and one scenario load; no frames run.

use std::path::PathBuf;

use ln_core::TICK_HZ;
use sim::html::{duration, report_html};
use sim::report::{extinctions_from, RunReport};
use sim::scenario::load_scenario;
use sim::score::Score;

/// R1: the duration is written as h/m/s, with minutes and seconds two digits once an hour or a minute is shown.
#[test]
fn r1_duration_is_hms() {
    assert_eq!(duration(3600.0), "1 h 00 m 00 s");
    assert_eq!(duration(3600.0 + 65.0), "1 h 01 m 05 s");
    assert_eq!(duration(2251.0), "37 m 31 s");
    assert_eq!(duration(5.0), "5 s");
    assert_eq!(duration(0.0), "0 s");
    assert_eq!(duration(f64::NAN), "0 s");
}

/// R2: each species that hit 0 is listed once, at its tick converted to sim seconds; founders are flagged, born
/// species are flagged as not founders, and species still alive (no tick) are left out. The list is sorted by time.
#[test]
fn r2_extinctions_list_from_extinct_at() {
    let names: Vec<String> = ["pike", "minnow", "born-7", "rock-eater"].iter().map(|s| s.to_string()).collect();
    let start = [5u32, 9, 0, 3];
    let extinct_at = [Some(2 * TICK_HZ as u64), None, Some(TICK_HZ as u64), Some(7 * TICK_HZ as u64)];
    let list = extinctions_from(&names, &start, &extinct_at);
    let got: Vec<(&str, f64, bool)> = list.iter().map(|e| (e.species.as_str(), e.at_s, e.founder)).collect();
    assert_eq!(got, vec![("born-7", 1.0, false), ("pike", 2.0, true), ("rock-eater", 7.0, true)]);
}

/// R3: the report page has an Extinctions heading, and names the founders that died out.
#[test]
fn r3_report_page_has_extinctions_heading() {
    let s = load_scenario(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios/pond.ron")).unwrap();
    let mut r = RunReport::default();
    let none = report_html(&s, &r, &Score::default());
    assert!(none.contains("<h2>Extinctions</h2>"));
    assert!(none.contains("No species went extinct"));

    r.extinctions = extinctions_from(&["pike".to_string()], &[4], &[Some(3 * TICK_HZ as u64)]);
    let some = report_html(&s, &r, &Score::default());
    assert!(some.contains("<h2>Extinctions</h2>"));
    assert!(some.contains("<strong>pike</strong> went extinct at 3 s sim"));
}

/// R4: the fps block's map time comes from the map meter: averages per tick over the run (colour and physics apart,
/// their sum the map ms), the worst window as the max, and the windows as the curve.
#[test]
fn r4_map_time_in_the_fps_block() {
    let mut m = sim::map_load::MapMeter::default();
    m.add_parts(2.0, 4.0);
    m.add_parts(1.0, 5.0);
    m.history = vec![[1.0, 6.0], [2.0, 9.0], [3.0, 3.0]];
    let mut fps = sim::report::Fps::default();
    sim::report::add_map_time(&mut fps, &m, 64);
    assert!((fps.map_ms_avg - 6.0).abs() < 1e-9);
    assert!((fps.color_ms_avg - 1.5).abs() < 1e-9);
    assert!((fps.physics_ms_avg - 4.5).abs() < 1e-9);
    assert!((fps.map_ms_max - 9.0).abs() < 1e-9);
    assert_eq!(fps.map_ms_curve, m.history);
}

/// R5: the leak count knows every entity a running pond has, Bevy's observers included: 3 frames leak nothing.
#[test]
fn r5_a_running_pond_leaks_no_entities() {
    let s = load_scenario(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios/test_pond.ron")).unwrap().prepare();
    let mut app = sim::runner::build_app(&s, None).unwrap();
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<sim::metrics::Recorder>().leaked, 0);
}
