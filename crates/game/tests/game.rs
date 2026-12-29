//! G2 (speed UI, headless), G3 (camera), G4 (smooth x0.5, unit). Guarantees and formulas only, never creature
//! behaviour.

use std::path::Path;
use std::time::Duration;

use bevy_time::TimeUpdateStrategy;
use game::app::build_headless;
use game::control::{layer_alphas, press_pause, press_speed, speed_by};
use game::sprites::lerp_pos;
use game::ui::bridge::{parse_commands, Command};
use game::ui::panel::health_step;
use game::ui::select::pick;
use game::view::{clamp_camera, ease, screen_to_world, world_to_screen, View, ViewTarget};
use ln_core::{SimControl, SimSpeed, SimStats, SimTick, Vec2};
use maps::WorldSize;
use sim::lifecycle::SimSettings;

const ZOOMS: [f32; 6] = [0.1, 0.5, 1.0, 4.0, 8.0, 16.0];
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
/// tick in three frames (1.5 ticks of time). Pause gives 0, a step exactly 1, and at x4 with 1/10 s frames the frame is capped at 8
/// ticks, cap_hit is set. Every check runs one or two frames after a settle frame.
#[test]
fn g2_speed_ui() {
    let input = test_pond();
    // Each speed in its own App: warm-up and settle frames are the setup, then one checked frame.
    for s in [SimSpeed::X1, SimSpeed::X2, SimSpeed::X3, SimSpeed::X4] {
        let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
        run_frames(&mut app, 1); // warm-up: the first frame has no delta
        set_speed(&mut app, s);
        run_frames(&mut app, 1);
        let got = run_frames(&mut app, 1);
        assert_eq!(got as f64, s.factor(), "{}: {got} ticks in one 1/30 s frame", s.label());
    }
    // x0.5: 3 frames = 1.5 ticks of time: exactly 1 tick, away from the boundary that 2 frames (exactly
    // 1 tick of time, minus nanosecond rounding) sits on.
    let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
    run_frames(&mut app, 1); // warm-up
    set_speed(&mut app, SimSpeed::X0_5);
    run_frames(&mut app, 1); // settle (setup)
    assert_eq!(run_frames(&mut app, 3), 1, "x0.5: one tick in three 1/30 s frames");

    // Pause: no ticks.
    let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
    run_frames(&mut app, 1); // warm-up
    set_paused(&mut app, |c| press_pause(c));
    run_frames(&mut app, 1);
    assert_eq!(run_frames(&mut app, 2), 0, "paused");

    // Step: exactly one tick in the frame, and still paused afterwards. Its own App: warm-up and pause (setup), then 3 frames.
    let mut app = build_headless(&input, Duration::from_secs_f64(1.0 / 30.0)).expect("headless app");
    run_frames(&mut app, 1); // warm-up
    set_paused(&mut app, |c| press_pause(c));
    run_frames(&mut app, 1); // settle (setup)
    let mut ctl = *app.world().resource::<SimControl>();
    ctl.step();
    app.world_mut().insert_resource(ctl);
    assert_eq!(run_frames(&mut app, 1), 1, "step");
    assert_eq!(run_frames(&mut app, 2), 0, "still paused after a step");

    // Cap: x4 with 1/10 s frames is 8 ticks a frame and cap_hit. A fresh app, so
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
}

/// G3. clamp_camera keeps the centre inside the world, zoom_to stays in
/// its range and keeps the point under the cursor, and screen_to_world inverts world_to_screen.
#[test]
fn g3_camera() {
    for cx in (-50..=320).step_by(7) {
        for cy in (-50..=220).step_by(7) {
            let p = Vec2::new(cx as f32, cy as f32);
            let c = clamp_camera(p, WS);
            let inside = |v: Vec2| (0.0..=WS.w as f32).contains(&v.x) && (0.0..=WS.h as f32).contains(&v.y);
            assert!(inside(c), "centre {c} outside the world");
            assert!(!inside(p) || c == p, "a centre inside the world must not move");
        }
    }
    // Zoom: clamped to the range, and the point under the cursor stays still.
    let range = (0.1, 16.0);
    for &from in &ZOOMS {
        for to in [0.0, 0.1, 0.37, 5.0, 100.0] {
            let mut t = ViewTarget(View { centre: Vec2::new(100.0, 80.0), texel_px: from });
            let off = Vec2::new(30.0, -20.0);
            let before = t.0.centre + off / t.0.texel_px;
            t.zoom_to(to, off, range);
            assert!((range.0..=range.1).contains(&t.0.texel_px), "zoom {} outside the range", t.0.texel_px);
            let after = t.0.centre + off / t.0.texel_px;
            assert!((after - before).length() < 1e-2, "{from} -> {to}: the point moved {before:?} -> {after:?}");
        }
    }
    // Slide: k 0 stays, k 1 arrives, anything between stays between.
    let a = View { centre: Vec2::ZERO, texel_px: 1.0 };
    let b = View { centre: Vec2::new(10.0, 0.0), texel_px: 4.0 };
    assert_eq!(a.slide(&b, 0.0), a);
    assert!((a.slide(&b, 1.0).texel_px - 4.0).abs() < 1e-4 && a.slide(&b, 1.0).centre == b.centre);
    let mid = a.slide(&b, 0.5);
    assert!(mid.centre.x > 0.0 && mid.centre.x < 10.0 && mid.texel_px > 1.0 && mid.texel_px < 4.0);
    assert!(ease(10.0, 0.0) == 0.0 && ease(10.0, 0.1) > 0.0 && ease(10.0, 100.0) <= 1.0);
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

/// G5. The page's commands parse; a bad list gives none. Speed steps stop at the ends. The Layer slider's ends hide one
/// side completely and 0 hides nothing. Health has four steps.
#[test]
fn g5_ui_rules() {
    let got = parse_commands(r#"[{"c":"play"},{"c":"zoom","z":2,"x":1,"y":-3.5},{"c":"new_run","seed":5}]"#);
    assert_eq!(got, vec![Command::Play, Command::Zoom { z: 2.0, x: 1.0, y: -3.5 }, Command::NewRun { seed: 5 }]);
    assert!(parse_commands("").is_empty() && parse_commands("[{").is_empty());

    assert_eq!(speed_by(SimSpeed::X1, 1), SimSpeed::X2);
    assert_eq!(speed_by(SimSpeed::X4, 1), SimSpeed::X4);
    assert_eq!(speed_by(SimSpeed::X0_5, -1), SimSpeed::X0_5);

    assert_eq!(layer_alphas(-1.0, 0.0), (0.0, 0.0));
    assert_eq!(layer_alphas(0.0, 0.0), (1.0, 0.0));
    assert_eq!(layer_alphas(1.0, 0.0), (1.0, 1.0));

    assert_eq!([100.0, 75.0, 74.9, 50.0, 25.0, 24.9, 0.0].map(health_step), [0, 0, 1, 1, 2, 3, 3]);

    // A click takes the nearest body it is on; a small body has a least radius.
    let bodies = [('a', Vec2::new(0.0, 0.0), 20.0), ('b', Vec2::new(12.0, 0.0), 2.0)];
    assert_eq!(pick(Vec2::new(5.0, 0.0), 3.0, bodies.into_iter()), Some('a'));
    assert_eq!(pick(Vec2::new(11.0, 0.0), 3.0, bodies.into_iter()), Some('b'));
    assert_eq!(pick(Vec2::new(40.0, 0.0), 3.0, bodies.into_iter()), None);
}

/// G6. Shapes: every plant picture is separate 2 x 2 spots, every poop has gaps in its square, and things differ.
#[test]
fn g6_shapes() {
    use game::shapes::{grass_mask, poop_mask, PX};
    let count = |m: &game::shapes::Mask| m.iter().flatten().filter(|&&b| b).count();
    for seed in 0..64 {
        let m = grass_mask(seed);
        let n = count(&m);
        assert!(n % 4 == 0 && (8 * 4..=14 * 4).contains(&n), "seed {seed}: {n} painted px are not 8 to 14 spots");
        let p = count(&poop_mask(seed));
        assert!(p > PX * PX / 4 && p < PX * PX * 9 / 10, "seed {seed}: poop paints {p} px");
        assert!(m != grass_mask(seed + 1) && poop_mask(seed) != poop_mask(seed + 1), "seeds {seed} and the next look the same");
    }
}

/// Hidden tab: the low LOD preset keeps everything but min_shift, which goes to the coarsest value (3); the switch
/// remembers the user's value while hidden and gives it back when visible.
#[test]
fn hidden_tab_low_lod() {
    use game::visibility::{low_lod, step_min_shift, LOW_MIN_SHIFT};
    let base = lod::LodSettings { min_shift: 1, shift_settle_s: 0.5, ..Default::default() };
    let low = low_lod(&base);
    assert_eq!(low.min_shift, LOW_MIN_SHIFT);
    assert_eq!(LOW_MIN_SHIFT, 3);
    assert_eq!((low.zoom_min, low.zoom_max, low.screen_px, low.chunk, low.shift_settle_s), (base.zoom_min, base.zoom_max, base.screen_px, base.chunk, base.shift_settle_s));
    let (now, saved) = step_min_shift(true, 1, None);
    assert_eq!((now, saved), (3, Some(1)));
    assert_eq!(step_min_shift(true, 3, saved), (3, Some(1)));
    assert_eq!(step_min_shift(false, 3, saved), (1, None));
    assert_eq!(step_min_shift(false, 2, None), (2, None));
}

/// Menu > Open file: bad JSON, and JSON that is not a settings file, come back as an error text, not a panic; the
/// page's open_file command parses.
#[test]
fn open_file_errors_and_command() {
    assert!(game::input::check_text("{ not json").is_err());
    assert!(game::input::check_text("{}").is_err());
    assert!(!game::input::open_text("").unwrap_err().is_empty());
    assert_eq!(
        parse_commands(r#"[{"c":"open_file","text":"{}"}]"#),
        vec![Command::OpenFile { text: "{}".into() }]
    );
}

/// A creature and its corpse are drawn with the same rule: the footprint square of Transform2.size.
#[test]
fn sprite_size_is_footprint() {
    use game::sprites::sprite_size;
    assert_eq!(sprite_size(1.7), Vec2::splat(2.0));
    assert_eq!(sprite_size(0.25), Vec2::splat(1.0));
    assert_eq!(sprite_size(4.5), Vec2::splat(5.0));
}

/// G7. Atlas: pictures never overlap, keep a 1 px empty border, lie inside the sheet and keep their pixels; the real sheet
/// has a rect for every creature type and fits WebGL2.
#[test]
fn g7_atlas_packing() {
    use game::atlas::{pack, Pic, SpriteAtlas, BORDER, SHEET_W};
    let pics: Vec<Pic> = [(32u32, 32u32), (16, 16), (8, 8), (16, 16), (4, 4), (32, 32)]
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| Pic { w, h, rgba: (0..w * h * 4).map(|k| (k as usize * 7 + i * 31) as u8 | 1).collect() })
        .collect();
    let p = pack(&pics, 128);
    for (i, (pic, r)) in pics.iter().zip(&p.rects).enumerate() {
        assert_eq!((r.width(), r.height()), (pic.w, pic.h));
        assert!(r.max.x + BORDER <= p.w && r.max.y + BORDER <= p.h && r.min.x >= BORDER && r.min.y >= BORDER);
        for row in 0..pic.h {
            let at = (((r.min.y + row) * p.w + r.min.x) * 4) as usize;
            assert_eq!(&p.rgba[at..at + (pic.w * 4) as usize], &pic.rgba[(row * pic.w * 4) as usize..((row + 1) * pic.w * 4) as usize]);
        }
        for (j, o) in p.rects.iter().enumerate().filter(|(j, _)| *j != i) {
            let grown = bevy::math::URect::new(r.min.x - BORDER, r.min.y - BORDER, r.max.x + BORDER, r.max.y + BORDER);
            assert!(grown.intersect(*o).is_empty(), "pictures {i} and {j} touch");
        }
    }
    let names: Vec<String> = creatures::load_types().unwrap().into_iter().map(|c| c.name).collect();
    let (real, have) = SpriteAtlas::build_pics(&names);
    assert!(have.iter().all(|h| h.is_some()));
    let q = pack(&real, SHEET_W);
    assert!(q.h <= 1024 && q.w <= 4096);
}

/// A creature's size lives in Transform.scale: custom_size is the shared unit, and the drawn side is unchanged.
#[test]
fn size_parts_keep_drawn_size() {
    use game::sprites::{size_parts, sprite_size, UNIT_SIZE};
    for size in [0.25, 1.7, 4.5] {
        let (custom, scale) = size_parts(size);
        assert_eq!(custom, Some(UNIT_SIZE));
        assert_eq!(scale.truncate() * UNIT_SIZE, sprite_size(size));
        assert_eq!(scale.z, 1.0);
    }
}

/// G8. The perf line has the sprite and material counts.
#[test]
fn g8_perf_json_counts() {
    let v: serde_json::Value = serde_json::from_str(&game::perf::perf_json(1.0, 60.0, 16.0, 10, 5, 1.0, 1.0, false, 30, game::perf::DrawCounts { sprites: 123, materials: 4, new_materials: 2 })).unwrap();
    assert_eq!(v["sprites"], 123);
    assert_eq!(v["materials"], 4);
    assert_eq!(v["new_materials"], 2);
}
