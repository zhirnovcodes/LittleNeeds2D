//! I24: the bacteria. Which step applies, one at a time, how many DNAs go, the FPS readings, and the report.
//! Guarantees only, at most 3 frames.

use std::path::PathBuf;

use bevy_app::FixedMain;
use bevy_ecs::prelude::*;
use ln_core::SimRng;
use sim::bacteria::{Bacteria, BacteriaCfg, Cause, FpsMeter, PopulationStep};
use sim::runner::build_app;
use sim::scenario::{apply_overrides, load_scenario, parse_scenario};
use stats::{DnaRef, Stats};

fn rng() -> SimRng {
    SimRng::from_seed(1)
}

#[test]
fn i24_the_default_steps() {
    let c = BacteriaCfg::default();
    let fps: Vec<_> = [20.0, 19.9, 15.0, 14.9, 10.0, 9.9].map(|f| c.fps_power(f)).to_vec();
    assert_eq!(fps, [None, Some(0.5), Some(0.5), Some(0.8), Some(0.8), Some(1.0)]);
    let chances: Vec<_> = [19.9, 14.9, 9.9].map(|f| c.fps_step(f).map(|(ch, _)| ch)).to_vec();
    assert_eq!(chances, [Some(0.15), Some(0.3), Some(0.6)]);
    let pop: Vec<_> = [999, 1000, 2000, 4000, 5999, 6000].map(|n| c.population_step(n)).to_vec();
    assert_eq!(pop, [None, Some((0.2, 0.1)), Some((0.6, 0.2)), Some((0.8, 0.5)), Some((0.8, 0.5)), Some((1.0, 1.0))]);
    assert_eq!((c.kills(1000, 1.0), c.kills(1000, 0.5), c.kills(1000, 0.1), c.kills(3, 0.1), c.kills(0, 1.0)), (100, 50, 10, 1, 0));
}

/// FPS steps with chance 1 (always), so the order is what is checked.
fn sure() -> BacteriaCfg {
    let mut c = BacteriaCfg::default();
    c.fps.iter_mut().for_each(|s| s.chance = 1.0);
    c.start_grace_s = 0.0;
    c
}

/// No bacteria starts in the first start_grace_s sim seconds, however slow or crowded; one can on the tick it ends. Pure.
#[test]
fn i24_none_in_the_start_grace() {
    let mut b = Bacteria::new(BacteriaCfg { start_grace_s: 10.0, ..sure() }, 0);
    assert_eq!(b.appears(299, Some(5.0), 6000, &mut rng()), None);
    assert!(b.appears(300, Some(5.0), 6000, &mut rng()).is_some());
}

/// An FPS step with chance 0 never starts a bacteria, however slow. Pure.
#[test]
fn i24_fps_chance_zero_never_starts_one() {
    let mut c = BacteriaCfg::default();
    c.fps.iter_mut().for_each(|s| s.chance = 0.0);
    let mut b = Bacteria::new(c, 0);
    for t in 1..50 {
        assert_eq!(b.appears(t, Some(1.0), 0, &mut rng()), None);
    }
}

/// Population is checked only every 3 s (90 ticks); nothing starts a second bacteria until the first is dead, and while it
/// lives `living` names its cause.
#[test]
fn i24_one_at_a_time() {
    let mut b = Bacteria::new(sure(), 0);
    assert_eq!(b.appears(89, None, 6000, &mut rng()), None, "not a check tick");
    assert_eq!(b.appears(90, None, 6000, &mut rng()), Some((Cause::Population(6000), 1.0)));
    assert_eq!(b.living(100), Some(Cause::Population(6000)));
    assert_eq!(b.appears(100, Some(5.0), 6000, &mut rng()), None, "one is alive");
    assert_eq!(b.appears(179, Some(5.0), 6000, &mut rng()), None, "still alive");
    assert_eq!(b.appears(180, Some(12.0), 6000, &mut rng()), Some((Cause::Fps(12.0), 0.8)), "dead after 3 s; FPS goes first");
    let mut off = Bacteria::new(BacteriaCfg { enabled: false, ..Default::default() }, 0);
    assert_eq!(off.appears(90, Some(5.0), 6000, &mut rng()), None);
}

/// One reading per whole second after the grace; a long gap between frames gives none.
#[test]
fn i24_fps_readings() {
    let mut m = FpsMeter::default();
    m.feed(0.0, 1, 1.0);
    m.feed(1.0, 13, 1.0);
    assert_eq!(m.reading, None, "in the grace");
    m.feed(2.0, 25, 1.0);
    assert_eq!(m.reading, Some(12.0));
    m.feed(60.0, 26, 1.0);
    assert_eq!(m.reading, None, "a hidden tab is not a slow sim");
}

#[test]
fn i24_bad_values_name_the_field() {
    let text = |g: &str| format!("(creatures: [(name: \"a\", mother: \"m\", father: \"f\", count: 1)], bacteria: ({g}))");
    for (g, field) in [
        ("kill_share: 2.0", "bacteria.kill_share"),
        ("check_s: 0.0", "bacteria.check_s"),
        ("population: [(from: 1, chance: 1.5, power: 1.0)]", "bacteria.population[0].chance"),
    ] {
        assert!(parse_scenario(&text(g)).unwrap_err().0.contains(field), "{field}");
    }
}

/// Every percentage and time is a setting: a single one can be changed by its key, inside the lists too.
#[test]
fn i24_each_value_can_be_set() {
    let base = load_scenario(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios/pond.ron")).unwrap();
    assert_eq!(base.bacteria, BacteriaCfg::default(), "pond.ron writes out the defaults");
    let set = [
        ("bacteria.kill_share", "0.2"),
        ("bacteria.check_s", "5"),
        ("bacteria.life_s", "7"),
        ("bacteria.fps.0.power", "0.6"),
        ("bacteria.population.1.from", "2500"),
        ("bacteria.population.1.chance", "0.4"),
    ];
    let b = apply_overrides(&base, &set.map(|(k, v)| (k.to_string(), v.to_string()))).unwrap().bacteria;
    assert_eq!((b.kill_share, b.check_s, b.life_s, b.fps[0].power), (0.2, 5.0, 7.0, 0.6));
    assert_eq!((b.population[1].from, b.population[1].chance), (2500, 0.4));
}

/// In the sim: a bacteria at the first tick removes exactly its share of the DNAs, counts it, and then waits.
#[test]
fn i24_kills_its_share_of_the_dnas_once() {
    let mut s = load_scenario(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scenarios/test_pond.ron")).unwrap();
    s.bacteria = BacteriaCfg {
        check_s: 1.0 / 30.0,
        fps: vec![],
        population: vec![PopulationStep { from: 1, chance: 1.0, power: 1.0 }],
        start_grace_s: 0.0,
        ..Default::default()
    };
    s.update_times.stats_dna_check = 100_000;
    let mut app = build_app(&s, None).unwrap();
    let with_dna = |w: &mut World| {
        let refs: Vec<Entity> = w.query_filtered::<&DnaRef, With<Stats>>().iter(w).map(|d| d.0).collect();
        refs.iter().filter(|&&d| w.get_entity(d).is_ok()).count()
    };
    let before = with_dna(app.world_mut());
    let expect = s.bacteria.kills(before, 1.0);
    app.update(); // start-up
    for _ in 0..2 {
        app.world_mut().run_schedule(FixedMain);
    }
    assert_eq!(with_dna(app.world_mut()), before - expect);
    let r = app.world().resource::<Bacteria>().report;
    assert_eq!((r.events_population, r.killed_population, r.max_population), (1, expect as u64, before as u32));
    assert_eq!((r.events_fps, r.killed_fps, r.max_fps), (0, 0, 0.0));
}
