//! The score, 0 to 100. A hard gate (any NaN or leaked entity) gives 0. Otherwise 100 × Σ wᵢ·sᵢ over five parts, each
//! in [0, 1]. sim_score leaves out performance and re-normalises the other weights, so runs on different machines
//! can be compared. Formulas and starting weights are in the spec (section 8); they are a first guess.

use serde::{Deserialize, Serialize};

use crate::report::RunReport;

/// Weights for the five parts. Normalised to sum to 1 when used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScoreWeights {
    pub survival: f64,
    pub stability: f64,
    pub reproduction: f64,
    pub behaviour: f64,
    pub performance: f64,
}

impl Default for ScoreWeights {
    fn default() -> Self {
        Self { survival: 0.30, stability: 0.20, reproduction: 0.15, behaviour: 0.15, performance: 0.20 }
    }
}

impl ScoreWeights {
    /// survival, stability, reproduction, behaviour, performance.
    pub fn values(&self) -> [f64; 5] {
        [self.survival, self.stability, self.reproduction, self.behaviour, self.performance]
    }
}

/// The five parts, each in [0, 1].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    pub survival: f64,
    pub stability: f64,
    pub reproduction: f64,
    pub behaviour: f64,
    pub performance: f64,
}

/// total: 0 to 100 with performance. sim_score: 0 to 100 without it. gate: why the score is 0, if it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Score {
    pub total: f64,
    pub sim_score: f64,
    pub parts: Parts,
    pub gate: Option<String>,
}

fn clamp01(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

/// The five parts of a report (before weighting).
pub fn parts(r: &RunReport) -> Parts {
    let duration = if r.requested_s > 0.0 { r.requested_s } else { 1.0 };
    let alive_share = if r.species_at_start > 0 { r.species_alive_end as f64 / r.species_at_start as f64 } else { 0.0 };
    let survival = 0.5 * clamp01(r.life_lasted_s / duration) + 0.5 * clamp01(alive_share);

    let p = &r.population;
    let stability = if p.start == 0 || p.ratio <= 0.0 {
        0.0
    } else {
        let spread = 1.0 - clamp01(p.cv_second_half);
        let balance = clamp01(2.0 * p.ratio.min(1.0 / p.ratio));
        spread * balance
    };

    // Reproduction = 0.5 × breeding (did the females breed) + 0.5 × replacement (births ≈ deaths).
    // +1 on both counts so a run with few deaths is not zeroed by a tiny denominator. No births at all → 0.
    let births = r.kids.births as f64;
    let deaths = r.deaths.total as f64;
    let reproduction = if births <= 0.0 {
        0.0
    } else {
        let f0 = r.pregnancies.females_at_start as f64;
        let breeding = if f0 > 0.0 { clamp01(r.pregnancies.mothers as f64 / f0) } else { 0.0 };
        let replacement = 1.0 - clamp01(((births + 1.0) / (deaths + 1.0)).ln().abs() / 4f64.ln());
        0.5 * breeding + 0.5 * replacement
    };

    let starts: Vec<f64> = r.actions.starts.values().map(|v| *v as f64).collect();
    let total: f64 = starts.iter().sum();
    let entropy = if total > 0.0 {
        -starts.iter().filter(|v| **v > 0.0).map(|v| (v / total) * (v / total).ln()).sum::<f64>()
    } else {
        0.0
    };
    let entropy_share = clamp01(entropy / 9f64.ln());
    let success = r.actions.success as f64;
    let failed: f64 = r.actions.fail.values().map(|v| *v as f64).sum();
    let success_share = if success + failed > 0.0 { success / (success + failed) } else { 0.0 };
    let behaviour = 0.5 * entropy_share + 0.5 * success_share;

    let fps_share = clamp01(r.fps.avg / 60.0);
    let speed_share = if r.requested_speed > 0.0 { clamp01(r.fps.achieved_speed / r.requested_speed) } else { 0.0 };
    let performance = 0.5 * fps_share + 0.5 * speed_share;

    Parts {
        survival: clamp01(survival),
        stability: clamp01(stability),
        reproduction: clamp01(reproduction),
        behaviour: clamp01(behaviour),
        performance: clamp01(performance),
    }
}

/// The score of a run. The gate comes first: NaN or leaked entities score 0.0 with the reason.
pub fn score(r: &RunReport, w: &ScoreWeights) -> Score {
    let mut gate = Vec::new();
    if r.nan_count > 0 {
        gate.push(format!("{} NaN values", r.nan_count));
    }
    if r.leaked_entities > 0 {
        gate.push(format!("{} leaked entities", r.leaked_entities));
    }
    let p = parts(r);
    if !gate.is_empty() {
        return Score { total: 0.0, sim_score: 0.0, parts: p, gate: Some(gate.join(", ")) };
    }
    let wv = w.values();
    let sum: f64 = wv.iter().sum();
    let n: Vec<f64> = if sum > 0.0 { wv.iter().map(|v| v / sum).collect() } else { vec![0.2; 5] };
    let s = [p.survival, p.stability, p.reproduction, p.behaviour, p.performance];
    let total: f64 = 100.0 * (0..5).map(|i| n[i] * s[i]).sum::<f64>();
    let without_perf = 1.0 - n[4];
    let sim: f64 = if without_perf > 1e-12 {
        100.0 * (0..4).map(|i| n[i] * s[i]).sum::<f64>() / without_perf
    } else {
        0.0
    };
    Score { total: finite(total), sim_score: finite(sim), parts: p, gate: None }
}

fn finite(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}
