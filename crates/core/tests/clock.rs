//! C1–C3: the clock, pause and step, the tick cap. Scenario functions take &mut App so a
//! shared test bed can run them too.

use std::time::Duration;

use bevy_app::{App, FixedUpdate};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Res, ResMut};
use bevy_time::{Fixed, Time, TimePlugin, TimeUpdateStrategy, Virtual};
use ln_core::{CorePlugin, SimControl, SimSpeed, SimStats, SimTick, TickSet};

/// One real frame at 60 fps, in nanoseconds as the spec gives it.
const FRAME: Duration = Duration::from_nanos(16_666_667);
/// C1's frame: 20 ms divides exactly at every speed, so no nanoseconds are lost to rounding.
const C1_FRAME: Duration = Duration::from_millis(20);

#[derive(Resource, Default)]
struct Probe {
    log: Vec<(u64, TickSet)>,
}

fn probe_physics(t: Res<SimTick>, mut p: ResMut<Probe>) {
    p.log.push((t.0, TickSet::Physics));
}

fn probe_behaviour(t: Res<SimTick>, mut p: ResMut<Probe>) {
    p.log.push((t.0, TickSet::Behaviour));
}

fn probe_post(t: Res<SimTick>, mut p: ResMut<Probe>) {
    p.log.push((t.0, TickSet::Post));
}

/// Headless app: TimePlugin for Bevy's clock, CorePlugin, and probes in each FixedUpdate set.
pub fn setup_app(seed: u64) -> App {
    let mut app = App::new();
    app.add_plugins(TimePlugin)
        .add_plugins(CorePlugin { seed })
        .init_resource::<Probe>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .add_systems(
            FixedUpdate,
            (
                probe_physics.in_set(TickSet::Physics),
                probe_behaviour.in_set(TickSet::Behaviour),
                probe_post.in_set(TickSet::Post),
            ),
        );
    app
}

fn set_frame(app: &mut App, d: Duration) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(d));
}

/// Warm-up with zero real time applies the speed (PreUpdate) without moving the clock.
fn set_speed_and_warm_up(app: &mut App, speed: SimSpeed) {
    set_frame(app, Duration::ZERO);
    app.insert_resource(speed);
    app.update();
}

/// C1: run `frames` real frames of 20 ms at `speed`; return the tick count.
pub fn c1_clock_at_speed(app: &mut App, speed: SimSpeed, frames: u32) -> u64 {
    set_speed_and_warm_up(app, speed);
    set_frame(app, C1_FRAME);
    for _ in 0..frames {
        app.update();
    }
    app.world().resource::<SimTick>().0
}

/// C1: the probes saw every tick once, with the sets in order P, B, Post.
pub fn c1_check_order(app: &App, ticks: u64) {
    let log = &app.world().resource::<Probe>().log;
    assert_eq!(log.len() as u64, ticks * 3, "three probes per tick");
    for (i, chunk) in log.chunks(3).enumerate() {
        let k = i as u64 + 1;
        assert_eq!(
            chunk,
            [(k, TickSet::Physics), (k, TickSet::Behaviour), (k, TickSet::Post)],
            "tick {k} ran its sets out of order"
        );
    }
}

/// C2: paused for 3 frames adds no ticks.
pub fn c2_paused_adds_nothing(app: &mut App) {
    set_speed_and_warm_up(app, SimSpeed::X1);
    set_frame(app, FRAME);
    app.world_mut().resource_mut::<SimControl>().paused = true;
    app.update(); // the pause reaches Bevy's clock in PreUpdate; this frame may still run
    let before = app.world().resource::<SimTick>().0;
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<SimTick>().0, before, "paused clock ran ticks");
}

/// C2: with the clock paused, one step() adds exactly 1 tick, and the next update adds 0.
pub fn c2_step_adds_one(app: &mut App) {
    c2_paused_adds_nothing(app);
    let before = app.world().resource::<SimTick>().0;
    app.world_mut().resource_mut::<SimControl>().step();
    app.update();
    assert_eq!(app.world().resource::<SimTick>().0, before + 1, "step must add exactly 1");
    app.update();
    assert_eq!(app.world().resource::<SimTick>().0, before + 1, "the update after a step must add 0");
}

/// C2: step() while running pauses the clock and adds 1. The step frame's own running time is
/// added in First, before PreUpdate can pause, so the step is started from a frame with less than
/// one tick of overstep. Then exactly 1 tick comes from the step and none from the running time.
pub fn c2_step_while_running(app: &mut App) {
    set_speed_and_warm_up(app, SimSpeed::X1);
    set_frame(app, FRAME);
    // Run until the accumulated overstep is nearly empty, so the step frame's running time adds no tick.
    while app.world().resource::<Time<Fixed>>().overstep() >= Duration::from_millis(16) {
        app.update();
    }
    let before = app.world().resource::<SimTick>().0;
    app.world_mut().resource_mut::<SimControl>().step();
    app.update();
    assert_eq!(app.world().resource::<SimTick>().0, before + 1, "step while running must add exactly 1");
    assert!(app.world().resource::<Time<Virtual>>().is_paused(), "step must leave the clock paused");
    app.update();
    assert_eq!(app.world().resource::<SimTick>().0, before + 1, "paused clock ran after the step");
}

/// C2: three steps over three updates add 3.
pub fn c2_three_steps(app: &mut App) {
    c2_paused_adds_nothing(app);
    let before = app.world().resource::<SimTick>().0;
    for _ in 0..3 {
        app.world_mut().resource_mut::<SimControl>().step();
    }
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<SimTick>().0, before + 3, "three steps must add 3");
}

/// C3: one frame of 1 s runs exactly 8 ticks and sets cap_hit; the next 16.7 ms frame banks nothing.
pub fn c3_tick_cap(app: &mut App, speed: SimSpeed, max_next_frame_ticks: u64) {
    set_speed_and_warm_up(app, speed);
    set_frame(app, Duration::from_secs(1));
    let before = app.world().resource::<SimTick>().0;
    app.update();
    let ticks = app.world().resource::<SimTick>().0 - before;
    assert_eq!(ticks, 8, "a 1 s frame must run exactly 8 ticks at {speed:?}");
    assert!(app.world().resource::<SimStats>().cap_hit, "cap_hit not set at {speed:?}");

    set_frame(app, FRAME);
    let before = app.world().resource::<SimTick>().0;
    app.update();
    let ticks = app.world().resource::<SimTick>().0 - before;
    assert!(
        ticks <= max_next_frame_ticks,
        "next frame ran {ticks} ticks at {speed:?}, at most {max_next_frame_ticks} allowed (nothing banked)"
    );
    assert!(!app.world().resource::<SimStats>().cap_hit, "cap_hit set on a normal frame");
}

/// C3: after a full real second of 1 s frames, achieved speed is 8/30 within 1 %.
pub fn c3_achieved_speed(app: &mut App) {
    set_speed_and_warm_up(app, SimSpeed::X1);
    set_frame(app, Duration::from_secs(1));
    for _ in 0..3 {
        app.update();
    }
    let got = app.world().resource::<SimStats>().achieved_speed as f64;
    let want = 8.0 / 30.0;
    assert!(
        (got - want).abs() / want <= 0.01,
        "achieved speed {got} is not within 1 % of {want}"
    );
}

#[test]
fn c1_clock_every_speed() {
    let cases = [
        (SimSpeed::X0_5, 6000),
        (SimSpeed::X1, 3000),
        (SimSpeed::X2, 1500),
        (SimSpeed::X3, 1000),
        (SimSpeed::X4, 750),
    ];
    for (speed, frames) in cases {
        let mut app = setup_app(1);
        let ticks = c1_clock_at_speed(&mut app, speed, frames);
        assert_eq!(ticks, 1800, "{speed:?}: 60 sim s must be 1,800 ticks");
        c1_check_order(&app, ticks);
    }
}

#[test]
fn c2_pause_and_step() {
    c2_paused_adds_nothing(&mut setup_app(1));
    c2_step_adds_one(&mut setup_app(1));
    c2_step_while_running(&mut setup_app(1));
    c2_three_steps(&mut setup_app(1));
}

#[test]
fn c3_tick_cap_and_speed() {
    c3_tick_cap(&mut setup_app(1), SimSpeed::X1, 1);
    c3_tick_cap(&mut setup_app(1), SimSpeed::X4, 2);
    c3_achieved_speed(&mut setup_app(1));
}

/// C4, SpeedCadence's promise: with every = 1 it runs every tick; it never waits more than `every` ticks; on a frame's
/// last tick it runs once half of them have passed. Frames of 2 ticks at every = 4 then each do one pass.
#[test]
fn c4_speed_cadence() {
    use ln_core::SpeedCadence;
    let mut c = SpeedCadence::default();
    assert!((1..=6).all(|t| c.due(t, 1, false)), "every = 1: every tick");

    // Frames of 2 ticks, every = 4: one run per frame, on its last tick.
    let mut c = SpeedCadence::default();
    let runs: Vec<u64> = (1..=8).filter(|&t| c.due(t, 4, t % 2 == 0)).collect();
    assert_eq!(runs, vec![1, 4, 6, 8]);

    // Never on the last tick: every 4th tick, the same as tick % 4.
    let mut c = SpeedCadence::default();
    let runs: Vec<u64> = (1..=9).filter(|&t| c.due(t, 4, false)).collect();
    assert_eq!(runs, vec![1, 5, 9]);

    // A frame of 5 ticks: the run at 4 ticks, none on the last tick 1 tick later.
    let mut c = SpeedCadence::default();
    assert!(c.due(0, 4, true));
    let runs: Vec<u64> = (1..=5).filter(|&t| c.due(t, 4, t == 5)).collect();
    assert_eq!(runs, vec![4]);
}
