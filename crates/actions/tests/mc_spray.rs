//! The spray chance follows Comfort (maturity-comfort spec, section D): MC-11 (the formula, pure) and MC-12 (one
//! Intercourse step rolls with the comfort chance). No frames.

use arrayvec::ArrayVec;
use ln_core::{Layer, Lod, SimRng, Vec2};
use lod::{LodSettings, LodState, Viewport};
use maps::{ColorMap, NutritionMap, WorldSize};
use pathfinding::{Path, PathStatus};
use bevy_ecs::entity::Entity;
use stats::{Bio, Stats};

use actions::io::ActionInput;
use actions::subs::drift::Drift;
use actions::subs::intercourse::{self, spray_chance_at};
use actions::{ActionRates, ActionsConfig};

/// MC-11: spray_chance_at(base, comfort) = clamp(base × comfort / 50, 0, 1). Pure.
#[test]
fn mc11_spray_chance_follows_comfort_over_50() {
    let cases = [(0.1f32, 50.0f32, 0.1f32), (0.1, 100.0, 0.2), (0.1, 0.0, 0.0), (0.8, 100.0, 1.0)];
    for (base, comfort, want) in cases {
        let got = spray_chance_at(base, comfort);
        assert!((got - want).abs() <= 1e-6, "spray_chance_at({base}, {comfort}) = {got}, want {want}");
    }
}

/// Runs one Intercourse step where a spray is due, at spray_chance 1, for a male with the given Comfort. True when a
/// spray request comes out.
fn spray_in_one_step(comfort: f32) -> bool {
    let ws = WorldSize::V0;
    let st = LodState::build(&LodSettings::default(), ws, &Viewport::default());
    let food = NutritionMap::new(&st);
    let color = ColorMap::new(&st);
    // Stats order: Satiety, Energy, Safety, Health, Comfort, Social, Toilet. Social 60 is above spray_social 50.
    let stats = Stats([50.0, 50.0, 50.0, 100.0, comfort, 60.0, 0.0]);
    let bio = Bio { max_speed: 1.0, metabolism: 1.0, recovery: 1.0 };
    let rates = ActionRates { spray_social: 50.0, spray_every: 1.0, ..ActionRates::default() };
    let cfg = ActionsConfig { spray_chance: 1.0, ..ActionsConfig::default() };
    let path = Path { nodes: ArrayVec::new(), cursor: 0, status: PathStatus::Arrived, goal: Vec2::ZERO, partial: false, lod: Lod::L3 };
    let pos = Vec2::new(3.0, 3.0);
    let input = ActionInput {
        me: Entity::from_raw_u32(1).expect("entity"),
        pos,
        size: 1.0,
        layer: Layer::Ground,
        target: None,
        stats: &stats,
        bio: &bio,
        rates: &rates,
        cfg: &cfg,
        in_step: 0.0,
        cancel: false,
        track_due: false,
        path: &path,
        food: &food,
        color: &color,
        st: &st,
        world: ws,
        own: maps::footprint(pos, 1.0, ws),
        own_colour: None,
    };
    let mut next_spray = 0.0; // due now
    let mut drift = Drift::NEW;
    let out = intercourse::update(90.0, &mut next_spray, &mut drift, &input, &mut SimRng::from_seed(7));
    out.spawn.is_some()
}

/// MC-12: one Intercourse step with a spray due and spray_chance 1: at Comfort 0 the chance is 0, so no spawn; at
/// Comfort 60 it is 1.2, clamped to 1, so a spawn.
#[test]
fn mc12_intercourse_rolls_with_the_comfort_chance() {
    assert!(!spray_in_one_step(0.0), "Comfort 0: no spray");
    assert!(spray_in_one_step(60.0), "Comfort 60: a spray");
}
