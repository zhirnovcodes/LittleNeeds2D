//! Intercourse: mill about slowly near where it started (Drift) and gain Social until the target. While Social >= spray_social (and spray_every > 0),
//! every spray_every s it sends one SpawnRequest { kind: Dna } with the chance spray_chance_at(cfg.spray_chance, Comfort), half a body length ahead of the actor. The sub-action never
//! checks sex: females have spray_social 0, so they never spray.

use ln_core::{SimRng, Vec2, DT};
use stats::StatKind;

use crate::bite::{SpawnKind, SpawnRequest};
use crate::io::{edge_m, ActionInput, ActionOutput, StepState};
use crate::subs::drift::Drift;

/// Tolerance for the float countdown, seconds.
const EPS: f32 = 1e-3;

/// The chance that a due spray sends DNA: base × comfort / 50, clamped to 0..=1. Neutral Comfort (50) keeps the base.
pub fn spray_chance_at(base: f32, comfort: f32) -> f32 {
    (base * comfort / 50.0).clamp(0.0, 1.0)
}

pub fn update(until_social: f32, next_spray: &mut f32, drift: &mut Drift, i: &ActionInput, rng: &mut SimRng) -> ActionOutput {
    if i.cancel {
        return ActionOutput::canceled(i);
    }
    let social = i.stats.get(StatKind::Social);
    if social >= until_social {
        return ActionOutput { state: StepState::Success, ..ActionOutput::stop(i) };
    }
    let mut out = drift.step(i, rng);
    out.stat_rate[StatKind::Social.index()] += i.rates.social_gain;
    let r = i.rates;
    if r.spray_social > 0.0 && r.spray_every > 0.0 && social >= r.spray_social {
        *next_spray -= DT;
        if *next_spray <= EPS {
            if rng.next_f32() < spray_chance_at(i.cfg.spray_chance, i.stats.get(StatKind::Comfort)) {
                let pos = spray_pos(i.pos, i.target.map(|t| t.pos), i.size);
                out.spawn = Some(SpawnRequest { kind: SpawnKind::Dna, parent: i.me, pos, layer: i.layer });
            }
            *next_spray = r.spray_every;
        }
    }
    out
}

/// Half a body length from pos towards the target. No target: the actor's own position.
pub fn spray_pos(pos: Vec2, target: Option<Vec2>, size: f32) -> Vec2 {
    let Some(t) = target else { return pos };
    let d = t - pos;
    let len = d.length();
    if len < 1e-4 {
        return pos;
    }
    pos + d / len * edge_m(size)
}

pub fn disable(i: &ActionInput) -> ActionOutput {
    ActionOutput::stop(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spray_pos_is_half_a_body_ahead() {
        // edge_m is the centre-to-edge distance, which is half a body length.
        let p = spray_pos(Vec2::new(1.0, 1.0), Some(Vec2::new(3.0, 1.0)), 10.0);
        let edge = edge_m(10.0);
        assert!((p.x - (1.0 + edge)).abs() < 1e-5 && (p.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn spray_pos_without_target_stays_put() {
        assert_eq!(spray_pos(Vec2::new(2.0, 2.0), None, 10.0), Vec2::new(2.0, 2.0));
        assert_eq!(spray_pos(Vec2::new(2.0, 2.0), Some(Vec2::new(2.0, 2.0)), 10.0), Vec2::new(2.0, 2.0));
    }
}
