use bevy_ecs::prelude::{Query, Res, ResMut, Without};
use bevy_ecs::system::Local;
use bevy_platform::time::Instant;
use ln_core::{SimRng, Transform2, Vec2};
use maps::{collision_of, DensityMap, MapStatic, PushOutMap, WorldSize};

use crate::components::{Dynamic, MoveIntent, PushSmooth, RigidBody};
use crate::config::PhysicsConfig;
use crate::plugin::PhysicsMetrics;
use crate::push_out::{mean_density_at, sample_push_at, Coverage};

/// Below this, a body with no intent and no push snaps to rest (P3).
const REST_SPEED: f32 = 0.001;
/// Below this overlap, no jitter.
const MIN_OVERLAP: f32 = 1e-3;

/// MoveIntent -> velocity (4.4). Writes only each body's own Dynamic.
pub fn move_system(
    cfg: Res<PhysicsConfig>,
    time: Res<bevy_time::Time>,
    mut m: ResMut<PhysicsMetrics>,
    mut q: Query<(&Transform2, &mut Dynamic, &MoveIntent), Without<MapStatic>>,
) {
    let t0 = Instant::now();
    let dt = time.delta_secs();
    for (t, mut d, intent) in &mut q {
        let to = intent.target - t.pos;
        let dist = to.length();
        let want = if dist < 0.01 {
            Vec2::ZERO
        } else {
            to / dist * intent.speed.min(intent.speed * dist / cfg.arrive)
        };
        let k = (cfg.move_gain * dt / d.inertia).min(1.0);
        let v = d.velocity + (want - d.velocity) * k;
        if v.is_finite() {
            d.velocity = v;
        } else {
            m.nan_fixes += 1;
        }
    }
    m.motion_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Unit vector for a stacked body: drawn once from the body's own stream, kept while it overlaps.
fn jitter_dir(base: u64, index: u32) -> Vec2 {
    let mut r = SimRng::derive(base, index);
    Vec2::from_angle(r.range_f32(0.0, std::f32::consts::TAU))
}

fn clamp_len(v: Vec2, max: f32) -> Vec2 {
    let len = v.length();
    if len > max { v * (max / len) } else { v }
}

/// Friction, push shift (divided by inertia, never into velocity), integration and the world bounds (4.4).
pub fn dynamics_system(
    cfg: Res<PhysicsConfig>,
    time: Res<bevy_time::Time>,
    ws: Res<WorldSize>,
    density: Res<DensityMap>,
    push: Res<PushOutMap>,
    mut rng: bevy_ecs::system::Local<SimRng>,
    mut base: Local<Option<u64>>,
    mut m: ResMut<PhysicsMetrics>,
    mut q: Query<
        (bevy_ecs::entity::Entity, &mut Transform2, &mut Dynamic, &mut PushSmooth, &RigidBody, Option<&MoveIntent>),
        Without<MapStatic>,
    >,
) {
    let t0 = Instant::now();
    let dt = time.delta_secs();
    let base = *base.get_or_insert_with(|| rng.next_u64());
    let (wm, hm) = (ws.w as f32 / 10.0, ws.h as f32 / 10.0);
    let mut max_speed = 0.0f32;
    for (e, mut t, mut d, mut smooth, rb, intent) in &mut q {
        let cl = collision_of(t.layer.group());
        let cov = Coverage::new(t.pos, t.size, *ws);
        let sample = sample_push_at(&push, cl, cov);
        let mut p = sample * cfg.push;
        let overlap = (mean_density_at(&density, cl, cov) - rb.density * cov.self_share(cfg.edge_share)).max(0.0);
        // 4.3 stacked bodies: a push weaker than the jitter itself is "nearly 0", so the jitter replaces it.
        let jit = cfg.jitter * overlap;
        if overlap > MIN_OVERLAP && p.length() < jit {
            p = jitter_dir(base, e.index_u32()) * jit;
        }
        let raw = clamp_len(p / d.inertia, cfg.max_push);
        // Stabiliser: move part of the way toward the new push each tick, so a push that flips sign
        // every tick (footprints snapping between texels, the jitter switching) averages out.
        let k = cfg.stabilise.clamp(0.0, 1.0);
        let mut sm = smooth.0 + (raw - smooth.0) * k;
        if !sm.is_finite() {
            sm = Vec2::ZERO;
        }
        smooth.0 = sm;
        // Dead zone: a leftover push this weak counts as none, so balanced bodies come to rest.
        let shift = if sm.length() < cfg.settle { Vec2::ZERO } else { sm };

        let old_v = d.velocity;
        let mut v = old_v * (-d.friction * dt).exp();
        let mut step = shift;
        if intent.is_none() && v.length() < REST_SPEED && shift.length() < REST_SPEED {
            v = Vec2::ZERO;
            step = Vec2::ZERO;
        }
        let mut pos = t.pos + (v + step) * dt;
        if !pos.is_finite() || !v.is_finite() {
            // Last good values: the position and velocity from before this tick.
            m.nan_fixes += 1;
            pos = t.pos;
            v = old_v;
        }

        if pos.x < 0.0 {
            pos.x = 0.0;
            v.x = v.x.max(0.0);
        } else if pos.x >= wm {
            pos.x = wm - 1e-3;
            v.x = v.x.min(0.0);
        }
        if pos.y < 0.0 {
            pos.y = 0.0;
            v.y = v.y.max(0.0);
        } else if pos.y >= hm {
            pos.y = hm - 1e-3;
            v.y = v.y.min(0.0);
        }

        t.pos = pos;
        d.velocity = v;
        max_speed = max_speed.max(v.length());
    }
    m.max_speed = max_speed;
    m.motion_ms += t0.elapsed().as_secs_f64() * 1000.0;
}
