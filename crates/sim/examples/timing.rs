//! Where the time of a tick goes. Runs a scenario with no report and prints one JSON line: ms per tick of each part of
//! the tick, and of the whole tick. The first ticks (building the maps) are left out and printed as start_ms.
//!
//! cargo run --workspace --release --example timing -- crates/sim/scenarios/pond.ron [--ticks 120] [--set world.w=4096 ...]

use std::time::Instant;

use actions::{ActionSet, ActionsMetrics};
use bevy_app::{App, FixedFirst, FixedLast, FixedUpdate};
use bevy_ecs::prelude::*;
use ln_core::{SimTick, TickSet};
use maps::MapsSet;
use need_based_ai::NeedAiMetrics;
use physics::{PhysicsMetrics, PhysicsSet};
use sim::grass::GrassSet;
use sim::runner::build_app;
use sim::scenario::{apply_overrides, parse_set, SimError};
use sim::SimSet;

const WARM_UP: u64 = 10;

/// One clock that runs through the tick: every lap adds the time since the lap before it to its part.
#[derive(Resource, Default)]
struct Clock {
    last: Option<Instant>,
    /// Name, summed ms, worst ms.
    parts: Vec<(&'static str, f64, f64)>,
    /// Every tick's ms per part, for the 95th percentile.
    each: Vec<Vec<f64>>,
    ticks: u64,
}

impl Clock {
    fn add(&mut self, i: usize, ms: f64) {
        if self.ticks >= WARM_UP {
            self.parts[i].1 += ms;
            self.parts[i].2 = self.parts[i].2.max(ms);
            self.each.resize_with(self.parts.len(), Vec::new);
            self.each[i].push(ms);
        }
    }
}

fn lap(i: usize) -> impl Fn(ResMut<Clock>) {
    move |mut c| {
        let now = Instant::now();
        if let Some(t) = c.last.replace(now) {
            c.add(i, (now - t).as_secs_f64() * 1000.0);
        }
    }
}

/// Adds the lap that closes `name`: after the set `name` covers, before the next one.
fn close<S: SystemSet, N: SystemSet>(app: &mut App, name: &'static str, set: S, next: Option<N>) {
    let mut c = app.world_mut().get_resource_or_init::<Clock>();
    let i = c.parts.len();
    c.parts.push((name, 0.0, 0.0));
    match next {
        Some(n) => app.add_systems(FixedUpdate, lap(i).after(set).before(n)),
        None => app.add_systems(FixedUpdate, lap(i).after(set)),
    };
}

fn tick_start(mut c: ResMut<Clock>) {
    c.last = Some(Instant::now());
}

fn self_timed(mut c: ResMut<Clock>, a: Res<ActionsMetrics>, p: Res<PhysicsMetrics>, ai: Res<NeedAiMetrics>) {
    let n = c.parts.len();
    for (i, ms) in [a.ms_run, a.ms_bite, p.density_ms, p.push_ms, p.motion_ms, ai.ms].into_iter().enumerate() {
        c.add(n - 6 + i, ms);
    }
    c.ticks += 1;
}

fn main() -> Result<(), SimError> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = || SimError("usage: timing <scenario.ron> [--ticks n] [--set key=value ...]".into());
    let (mut ticks, mut sets) = (120u64, Vec::new());
    for a in argv.get(1..).unwrap_or(&[]).chunks(2) {
        let v = a.get(1).ok_or_else(usage)?;
        match a[0].as_str() {
            "--ticks" => ticks = v.parse().map_err(|_| usage())?,
            "--set" => sets.push(parse_set(v)?),
            _ => return Err(usage()),
        }
    }
    let input = sim::input::load_any(std::path::Path::new(argv.first().ok_or_else(usage)?))?;
    let s = apply_overrides(&input.scenario, &sets)?.prepare();
    s.validate()?;
    let t0 = Instant::now();
    let mut app = build_app(&s, input.species.as_ref())?;

    app.add_systems(FixedFirst, tick_start);
    close(&mut app, "statics", MapsSet::Bake, Some(PhysicsSet::Bake));
    close(&mut app, "static_density", PhysicsSet::Bake, Some(MapsSet::Hash));
    close(&mut app, "hash", MapsSet::Hash, Some(PhysicsSet::Density));
    close(&mut app, "physics:density", PhysicsSet::Density, Some(PhysicsSet::PushOut));
    close(&mut app, "physics:push", PhysicsSet::PushOut, Some(PhysicsSet::Move));
    close(&mut app, "physics:move", PhysicsSet::Move, Some(PhysicsSet::Dynamics));
    close(&mut app, "physics:dynamics", TickSet::Physics, Some(MapsSet::Color));
    close(&mut app, "colour", MapsSet::Color, Some(MapsSet::Comfort));
    close(&mut app, "comfort", MapsSet::Comfort, Some(MapsSet::Nutrition));
    close(&mut app, "food", MapsSet::Nutrition, Some(ActionSet::Attach));
    close(&mut app, "behaviour", TickSet::Behaviour, Some(GrassSet::Run));
    close(&mut app, "grass", GrassSet::Run, Some(SimSet::Record));
    close(&mut app, "record", SimSet::Record, None::<SimSet>);
    {
        let mut c = app.world_mut().resource_mut::<Clock>();
        for n in ["own:act", "own:bite", "own:density", "own:push", "own:motion", "own:needs_ai"] {
            c.parts.push((n, 0.0, 0.0));
        }
    }
    app.add_systems(FixedLast, self_timed);

    let (mut started, mut start_ms) = (None, 0.0);
    while app.world().resource::<SimTick>().0 < WARM_UP + ticks {
        app.update();
        if started.is_none() && app.world().resource::<Clock>().ticks >= WARM_UP {
            started = Some((Instant::now(), app.world().resource::<Clock>().ticks));
            start_ms = t0.elapsed().as_secs_f64() * 1000.0;
        }
    }
    let (t, from) = started.unwrap_or((t0, 0));
    let wall = t.elapsed().as_secs_f64() * 1000.0;
    let c = app.world().resource::<Clock>();
    let n = (c.ticks - WARM_UP) as f64;
    let r = |v: f64| (v * 100.0).round() / 100.0;
    let p95 = |i: usize| {
        let mut v = c.each.get(i).cloned().unwrap_or_default();
        v.sort_by(f64::total_cmp);
        v.get(((v.len() as f64 * 0.95) as usize).min(v.len().saturating_sub(1))).copied().unwrap_or(0.0)
    };
    let parts: serde_json::Map<String, serde_json::Value> = c
        .parts
        .iter()
        .enumerate()
        .map(|(i, (k, sum, max))| (k.to_string(), serde_json::json!([r(sum / n), r(p95(i)), r(*max)])))
        .collect();
    println!(
        "{}",
        serde_json::json!({ "ticks": n, "start_ms": r(start_ms), "wall_ms_per_tick": r(wall / (c.ticks - from) as f64), "mean_p95_max_ms": parts })
    );
    Ok(())
}
