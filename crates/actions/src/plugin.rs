//! ActionsPlugin: the config and metrics, the attach system (a new creature gets its chain, intent and
//! route), and the run system (one chain per creature, in parallel).

use arrayvec::ArrayVec;
use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Added, Commands, Local, Query, Res, ResMut, Without};
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_platform::time::Instant;
use bevy_utils::Parallel;
use ln_core::{RngSeeder, SimRng, SimTick, Transform2, TickSet, DT};
use maps::{collision_of, ColorMap, MapsSet, NutritionMap, WorldSize};
use pathfinding::{NavConfig, Path, PathRequest, PathSet, PathStatus};
use physics::{MoveIntent, PhysicsConfig};
use stats::{Bio, Dead, StatKind, Stats};

use crate::bite::{apply_creatures_system, apply_food_system, despawn_eaten_system, emit_spawns_system, stamp_system, BiteMap, Gathered, SpawnRequest};
use crate::chain::{advance, ActionChain, Counts, Ctx, Emit};
use crate::ids::COUNT;
use crate::rates::ActionRates;
use crate::ActionSet;

/// Tunables. The defaults from the spec.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ActionsConfig {
    /// Metres past the footprint edge: MoveTo success.
    pub arrive: f32,
    /// Metres past the footprint edge: bite reach.
    pub reach: f32,
    /// Metres: Wander's random radius.
    pub wander_radius: f32,
    /// Metres: Flee's distance.
    pub flee_dist: f32,
    /// Metres of score: a grass-covered candidate scores this much better.
    pub cover_bonus: f32,
    /// Eat stops at this Satiety.
    pub full_satiety: f32,
}

impl Default for ActionsConfig {
    fn default() -> Self {
        Self {
            arrive: 0.2,
            reach: 0.3,
            wander_radius: 4.0,
            flee_dist: 6.0,
            cover_bonus: 2.0,
            full_satiety: 95.0,
        }
    }
}

/// Values of this tick (the counters are reset each tick; hosts add them up). Nothing reads them in the simulation.
#[derive(Resource, Default, Clone, Copy, Debug)]
pub struct ActionsMetrics {
    pub running: [u32; COUNT],
    pub started: u32,
    pub forced: u32,
    pub canceled: u32,
    pub success: u32,
    pub fail: [u32; 4],
    pub bites: u32,
    pub kills: u32,
    pub ms_run: f64,
    pub ms_bite: f64,
}

/// Seed for the per-creature generators, drawn from the core seeder.
#[derive(Resource, Clone, Copy, Debug)]
pub struct ActionsSeed(pub u64);

/// Needs CorePlugin, MapsPlugin, PhysicsPlugin and PathfindingPlugin added before this plugin.
pub struct ActionsPlugin;

/// StatKind order, for indexing stat_rate and stat_once.
const KINDS: [StatKind; 7] = [
    StatKind::Satiety,
    StatKind::Energy,
    StatKind::Safety,
    StatKind::Health,
    StatKind::Comfort,
    StatKind::Social,
    StatKind::Toilet,
];

impl Plugin for ActionsPlugin {
    fn build(&self, app: &mut App) {
        assert!(app.world().contains_resource::<NutritionMap>(), "ActionsPlugin needs MapsPlugin (NutritionMap)");
        assert!(app.world().contains_resource::<ColorMap>(), "ActionsPlugin needs MapsPlugin (ColorMap)");
        assert!(app.world().contains_resource::<PhysicsConfig>(), "ActionsPlugin needs PhysicsPlugin");
        assert!(app.world().contains_resource::<NavConfig>(), "ActionsPlugin needs PathfindingPlugin");
        assert!(app.world().contains_resource::<RngSeeder>(), "ActionsPlugin needs CorePlugin (RngSeeder)");
        let ws = *app.world().resource::<WorldSize>();
        let seed = app.world_mut().resource_mut::<RngSeeder>().make().next_u64();
        app.insert_resource(ActionsConfig::default())
            .init_resource::<ActionsMetrics>()
            .insert_resource(ActionsSeed(seed))
            .insert_resource(BiteMap::new(ws))
            .init_resource::<Gathered>()
            .add_message::<SpawnRequest>()
            .configure_sets(
                FixedUpdate,
                (ActionSet::Attach, ActionSet::Run, ActionSet::Stamp, ActionSet::Apply)
                    .chain()
                    .in_set(TickSet::Behaviour),
            )
            .configure_sets(FixedUpdate, ActionSet::Attach.after(PathSet::Follow).after(MapsSet::Nutrition))
            .add_systems(FixedUpdate, attach_system.in_set(ActionSet::Attach))
            .add_systems(FixedUpdate, run_system.in_set(ActionSet::Run))
            .add_systems(FixedUpdate, stamp_system.in_set(ActionSet::Stamp))
            .add_systems(
                FixedUpdate,
                (apply_creatures_system, apply_food_system, despawn_eaten_system, emit_spawns_system)
                    .chain()
                    .in_set(ActionSet::Apply),
            );
    }
}

/// A creature with ActionRates gets its chain, its intent (standing still) and its route (no goal yet).
/// The route starts Arrived, so the first goal request is solved only once it moves past replan_dist.
pub fn attach_system(
    mut commands: Commands,
    q: Query<(Entity, &Transform2), (Added<ActionRates>, Without<ActionChain>)>,
) {
    for (e, t) in &q {
        commands.entity(e).insert((
            ActionChain::default(),
            MoveIntent { target: t.pos, speed: 0.0 },
            PathRequest { goal: t.pos, layer: collision_of(t.layer.group()) },
            Path {
                nodes: ArrayVec::new(),
                cursor: 0,
                status: PathStatus::Arrived,
                goal: t.pos,
                partial: false,
            },
        ));
    }
}

#[derive(Default)]
pub struct Tally {
    running: [u32; COUNT],
    counts: Counts,
}

/// One chain per living creature, in parallel. Writes only its own Stats, ActionChain, MoveIntent and
/// PathRequest; bites and spawns go to the per-thread buffers.
pub fn run_system(
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    seed: Res<ActionsSeed>,
    cfg: Res<ActionsConfig>,
    nut: Res<NutritionMap>,
    color: Res<ColorMap>,
    gathered: Res<Gathered>,
    mut metrics: ResMut<ActionsMetrics>,
    mut tally: Local<Parallel<Tally>>,
    mut q: Query<
        (Entity, &Transform2, &mut Stats, &Bio, &ActionRates, &Path, &mut ActionChain, &mut MoveIntent, &mut PathRequest),
        Without<Dead>,
    >,
) {
    let t0 = Instant::now();
    let (ws, cfg) = (*ws, *cfg);
    let (nut, color) = (&*nut, &*color);
    let base = seed.0 ^ tick.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let g = &*gathered;
    let tl = &*tally;
    q.par_iter_mut().for_each(|(e, t, mut s, bio, rates, path, mut chain, mut mi, mut pr)| {
        let mut rng = SimRng::derive(base, e.index_u32());
        let mut out = Emit::default();
        {
            let ctx = Ctx {
                me: e,
                t: *t,
                stats: &s,
                bio,
                rates,
                path,
                food: nut,
                color,
                cfg: &cfg,
                world: ws,
            };
            advance(&mut chain, &ctx, &mut rng, &mut out);
        }
        // Step 5: stat changes, rate per s times DT, plus the once-only part.
        for k in 0..7 {
            let d = out.stat_rate[k] * DT + out.stat_once[k];
            if d != 0.0 {
                s.add(KINDS[k], d);
            }
        }
        // Step 6: intent and route, written only when they change.
        if let Some(m) = out.move_to {
            if mi.target != m.target || mi.speed != m.speed {
                *mi = m;
            }
        }
        if let Some(goal) = out.path_goal {
            if pr.goal != goal {
                pr.goal = goal;
            }
        }
        // Step 7: signals.
        chain.my_bite = out.bite;
        if let Some(b) = out.bite {
            g.bites.scope(|v| v.push(b));
        }
        for sp in out.spawns.iter() {
            g.spawns.scope(|v| v.push(*sp));
        }
        let running = chain.current_action();
        tl.scope(|t| {
            t.counts.add(&out.counts);
            if let Some(a) = running {
                if (a.0 as usize) < COUNT {
                    t.running[a.0 as usize] += 1;
                }
            }
        });
    });

    let mut sum = Tally::default();
    for t in tally.iter_mut() {
        sum.counts.add(&t.counts);
        for k in 0..COUNT {
            sum.running[k] += t.running[k];
        }
    }
    tally.clear();
    metrics.running = sum.running;
    metrics.started = sum.counts.started;
    metrics.forced = sum.counts.forced;
    metrics.canceled = sum.counts.canceled;
    metrics.success = sum.counts.success;
    metrics.fail = sum.counts.fail;
    metrics.bites = 0;
    metrics.kills = 0;
    metrics.ms_bite = 0.0;
    metrics.ms_run = t0.elapsed().as_secs_f64() * 1000.0;
}
