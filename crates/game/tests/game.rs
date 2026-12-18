//! G2 (speed UI, headless), G3 (camera), G4 (smooth x0.5, unit). Guarantees and formulas only, never creature
//! behaviour.

use std::path::Path;
use std::time::Duration;

use bevy_time::TimeUpdateStrategy;
use game::app::build_headless;
use game::control::{press_pause, press_speed, press_step, speed_readout};
use game::sprites::lerp_pos;
use game::view::{clamp_camera, screen_to_world, world_to_screen, zoom_step};
use ln_core::{SimControl, SimSpeed, SimStats, SimTick, Vec2};
use maps::WorldSize;
use sim::lifecycle::SimSettings;

const STEPS: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0];
const WS: WorldSize = WorldSize { w: 256, h: 160 };

fn test_pond() -> sim::input::Input {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sim/scenarios/test_pond.ron");
    sim::input::load_any(&p).expect("test_pond.ron loads")
}

fn ticks(app: &bevy::app::App) -> u64 {
    app.world().resource::<SimTick>().0
}

/// Runs `frames` updates and returns the ticks that ran in them.
fn run_frames(app: &mut bevy::app::App, frames: u32) -> u64 {
    let t0 = ticks(app);
    for _ in 0..frames {
        app.update();
    }
    ticks(app) - t0
}

fn set_speed(app: &mut bevy::app::App, s: SimSpeed) {
    let mut speed = *app.world().resource::<SimSpeed>();
    let mut settings = app.world_mut().remove_resource::<SimSettings>().expect("SimSettings");
    press_speed(s, &mut speed, &mut settings);
    app.world_mut().insert_resource(speed);
    app.world_mut().insert_resource(settings);
}

fn set_paused(app: &mut bevy::app::App, f: impl FnOnce(&mut SimControl)) {
    let mut ctl = *app.world().resource::<SimControl>();
    f(&mut ctl);
    app.world_mut().insert_resource(ctl);
}

/// G2. At 1/30 s frames (one tick of real time each) the speed buttons give 1, 2, 3, 4 ticks a frame and x0.5 one
/// tick in three frames (1.5 ticks of time). Pause gives 0, Step gives exactly 1, and at x4 with 1/10 s frames the frame is capped at 8
/// ticks, cap_hit is set and the readout says "cap". Every check runs one or two frames after a settle frame.
#[test]
fn g2_speed_ui() {
    let input = test_pond();
    let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
    run_frames(&mut app, 1); // warm-up: the first frame has no delta

    for s in [SimSpeed::X1, SimSpeed::X2, SimSpeed::X3, SimSpeed::X4] {
        set_speed(&mut app, s);
        run_frames(&mut app, 1);
        let got = run_frames(&mut app, 1);
        assert_eq!(got as f64, s.factor(), "{}: {got} ticks in one 1/30 s frame", s.label());
    }
    set_speed(&mut app, SimSpeed::X0_5);
    run_frames(&mut app, 1);
    // 3 frames = 1.5 ticks of time: exactly 1 tick, away from the boundary that 2 frames (exactly
    // 1 tick of time, minus nanosecond rounding) sits on.
    assert_eq!(run_frames(&mut app, 3), 1, "x0.5: one tick in three 1/30 s frames");

    // Pause: no ticks.
    set_speed(&mut app, SimSpeed::X1);
    set_paused(&mut app, |c| press_pause(c));
    run_frames(&mut app, 1);
    assert_eq!(run_frames(&mut app, 2), 0, "paused");

    // Step: exactly one tick in the frame, and still paused afterwards.
    let mut ctl = *app.world().resource::<SimControl>();
    press_step(&mut ctl);
    app.world_mut().insert_resource(ctl);
    assert_eq!(run_frames(&mut app, 1), 1, "step");
    assert_eq!(run_frames(&mut app, 2), 0, "still paused after a step");

    // Cap: x4 with 1/10 s frames is 8 ticks a frame, cap_hit, and the readout says so. A fresh app, so
    // no sim time left over from the steps above adds a ninth tick to the first capped frame.
    let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
    run_frames(&mut app, 1);
    set_speed(&mut app, SimSpeed::X4);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 10.0)));
    run_frames(&mut app, 1);
    let mut per_frame = Vec::new();
    for _ in 0..2 {
        per_frame.push(run_frames(&mut app, 1));
    }
    assert!(per_frame.iter().all(|&t| t == 8), "ticks per frame at x4, 1/10 s: {per_frame:?}");
    let stats = *app.world().resource::<SimStats>();
    assert!(stats.cap_hit, "cap_hit at x4, 1/10 s");
    assert!(speed_readout(&stats).contains("cap"), "readout: {}", speed_readout(&stats));
}

/// G3. clamp_camera keeps the centre inside the world (and centres a view larger than the world), zoom_step never
/// leaves the list, and screen_to_world inverts world_to_screen.
#[test]
fn g3_camera() {
    let win = Vec2::new(1280.0, 720.0);
    for &z in &STEPS {
        let view = win / z;
        for cx in (-50..=320).step_by(7) {
            for cy in (-50..=220).step_by(7) {
                let c = clamp_camera(Vec2::new(cx as f32, cy as f32), view, WS);
                for (axis, centre, view_len, len) in [(0, c.x, view.x, WS.w as f32), (1, c.y, view.y, WS.h as f32)] {
                    if view_len >= len {
                        assert!((centre - len / 2.0).abs() < 1e-4, "axis {axis}: larger view must centre");
                    } else {
                        assert!(
                            centre >= view_len / 2.0 - 1e-4 && centre <= len - view_len / 2.0 + 1e-4,
                            "axis {axis}: centre {centre} outside the world for view {view_len}"
                        );
                    }
                }
            }
        }
    }
    for &p in &STEPS {
        for dir in [-5, -1, 0, 1, 5] {
            let z = zoom_step(&STEPS, p, dir);
            assert!(STEPS.contains(&z), "zoom_step left the list: {z}");
        }
    }
    assert_eq!(zoom_step(&STEPS, 16.0, 1), 16.0);
    assert_eq!(zoom_step(&STEPS, 1.0, -1), 1.0);
    for x in -5..40 {
        for y in -5..30 {
            let p = Vec2::new(x as f32 * 0.37, y as f32 * 0.41);
            let back = screen_to_world(world_to_screen(p, WS), WS);
            assert!((back - p).length() < 1e-4, "{p:?} -> {back:?}");
        }
    }
}

/// G4. lerp_pos gives prev at alpha 0, the midpoint at 0.5 and cur at 1.
#[test]
fn g4_lerp_pos() {
    let prev = Vec2::new(1.0, 2.0);
    let cur = Vec2::new(3.0, -2.0);
    assert_eq!(lerp_pos(prev, cur, 0.0), prev);
    assert_eq!(lerp_pos(prev, cur, 1.0), cur);
    assert!((lerp_pos(prev, cur, 0.5) - Vec2::new(2.0, 0.0)).length() < 1e-6);
}
