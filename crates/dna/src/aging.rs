//! Ageing. A fetus ages from below zero; a creature ages from 0 and its settings follow the age curves.
//! aged() is pure. Old age never kills: death belongs to stats.

use bevy_ecs::component::Component;
use bevy_ecs::prelude::{Query, Res, ResMut, With, Without};
use bevy_platform::time::Instant;
use ln_core::{Curve, SimTick, Transform2, DT};
use stats::{Bio, StatRates};

use crate::plugin::{DnaConfig, DnaMetrics};
use crate::repro::{Fertile, Fetus};

/// Age in sim seconds: below zero on a fetus, where it counts up to the birth at 0.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Age(pub f32);

/// The adult values the curves multiply: taken from the expressed DNA at build time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgedBase {
    pub size: f32,
    pub max_speed: f32,
    pub metabolism: f32,
    pub recovery: f32,
    pub health_regen: f32,
}

/// What ageing sets at one age.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgedValues {
    pub size: f32,
    pub max_speed: f32,
    pub metabolism: f32,
    pub recovery: f32,
    pub health_regen: f32,
}

/// The five age curves (size, max_speed, metabolism, recovery, health_regen), the lifespan, the maturity age and the base.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Aging {
    pub lifespan: f32,
    /// Age (sim s) from which the creature breeds (see is_mature).
    pub maturity: f32,
    pub curves: [Curve; 5],
    pub base: AgedBase,
}

/// Pure: the creature breeds at this age (age >= maturity).
pub fn is_mature(a: &Aging, age: f32) -> bool {
    age >= a.maturity
}

/// x = clamp(age / lifespan, 0, 1), read on the curves' 0..=100 axis as x × 100; each value = base × curve(x).
pub fn aged(a: &Aging, age: f32) -> AgedValues {
    let x = if a.lifespan > 0.0 { (age / a.lifespan).clamp(0.0, 1.0) } else { 1.0 };
    let t = x * 100.0;
    let c = &a.curves;
    AgedValues {
        size: a.base.size * c[0].sample(t),
        max_speed: a.base.max_speed * c[1].sample(t),
        metabolism: a.base.metabolism * c[2].sample(t),
        recovery: a.base.recovery * c[3].sample(t),
        health_regen: a.base.health_regen * c[4].sample(t),
    }
}

/// Fetuses: Age += dt; the females' cooldowns count down. Parallel, each entity writes only itself.
pub fn age_fetus_system(
    cfg: Res<DnaConfig>,
    mut metrics: ResMut<DnaMetrics>,
    mut fetus: Query<&mut Age, With<Fetus>>,
    mut fertile: Query<&mut Fertile>,
) {
    let t0 = Instant::now();
    let dt = DT * cfg.age_speed;
    fetus.par_iter_mut().for_each(|mut a| a.0 += dt);
    fertile.par_iter_mut().for_each(|mut f| f.ready_in -= dt);
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Creatures: Age += dt every tick; every age_every_ticks the size, Bio and health_regen are written from aged().
pub fn age_creature_system(
    tick: Res<SimTick>,
    cfg: Res<DnaConfig>,
    mut metrics: ResMut<DnaMetrics>,
    mut q: Query<(&mut Age, &Aging, &mut Transform2, &mut Bio, &mut StatRates), Without<Fetus>>,
) {
    let t0 = Instant::now();
    let dt = DT * cfg.age_speed;
    let write = tick.0 % cfg.age_every_ticks.max(1) as u64 == 0;
    q.par_iter_mut().for_each(|(mut age, aging, mut t, mut bio, mut rates)| {
        age.0 += dt;
        if write {
            let v = aged(aging, age.0);
            t.size = v.size;
            bio.max_speed = v.max_speed;
            bio.metabolism = v.metabolism;
            bio.recovery = v.recovery;
            rates.health_regen = v.health_regen;
        }
    });
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat() -> Aging {
        let flat = Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).unwrap();
        Aging {
            lifespan: 100.0,
            maturity: 0.0,
            curves: [flat.clone(), flat.clone(), flat.clone(), flat.clone(), flat],
            base: AgedBase { size: 8.0, max_speed: 1.5, metabolism: 1.0, recovery: 1.0, health_regen: 0.5 },
        }
    }

    #[test]
    fn flat_curves_keep_the_base() {
        let a = flat();
        let v = aged(&a, 40.0);
        assert!((v.size - 8.0).abs() < 1e-4 && (v.max_speed - 1.5).abs() < 1e-4);
    }

    #[test]
    fn age_is_clamped_to_the_lifespan() {
        let a = flat();
        assert_eq!(aged(&a, 100.0), aged(&a, 900.0));
        assert_eq!(aged(&a, -5.0), aged(&a, 0.0));
    }
}
