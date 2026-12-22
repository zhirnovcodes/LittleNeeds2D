//! sim: the headless pond. SimPlugin puts every crate together in one pinned order, reads a scenario file, builds
//! the world and the founders, runs it, and writes a run report. No window, no rendering. See README.md.

pub mod bacteria;
pub mod best;
pub mod catalog;
pub mod chain;
pub mod founders;
pub mod grass;
pub mod html;
pub mod input;
pub mod lifecycle;
pub mod map_load;
pub mod metrics;
pub mod report;
pub mod runner;
pub mod scenario;
pub mod score;
pub mod search;
pub mod soil;
pub mod tuning;
pub mod watchdog;
pub mod world_gen;

use bevy_app::{App, FixedLast, FixedUpdate, First, Last, Plugin, PreUpdate};
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy_time::{TimePlugin, Time, Virtual};
use ln_core::{apply_controls, measure_speed, CorePlugin, TickSet};
use maps::{MapsPlugin, WorldSize};
use need_based_ai::{NeedAiSet, NeedBasedAiPlugin};
use needs::NeedsPlugin;
use pathfinding::{PathSet, PathfindingPlugin};
use physics::PhysicsPlugin;
use stats::{StatsPlugin, StatsSet};
use vision::VisionPlugin;
use actions::ActionsPlugin;
use dna::DnaPlugin;

use bacteria::{bacteria_system, map_meter_system, Bacteria};
use map_load::{map_tick_system, MapMeter};
use grass::{GrassPlugin, GrassSet};
use lifecycle::{birth_system, corpse_system, decay_system, poop_system, pregnancy_system, SimSettings};
use metrics::{action_tally, frame_end, frame_start, record_tick, species_born_system, FrameLog, Recorder};
use scenario::Scenario;
use tuning::apply_tuning;

pub use scenario::{load_scenario, parse_scenario, Scenario as ScenarioInput, SimError};

/// Order inside TickSet::Post, after stats: the sim's own lifecycle, then the recorder.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SimSet {
    Lifecycle,
    Record,
}

/// Every crate plus the sim's systems, for one prepared scenario (its god seed and machine filled, see
/// Scenario::prepare). Adds TimePlugin; the runner sets TimeUpdateStrategy.
pub struct SimPlugin {
    pub scenario: Scenario,
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        let s = &self.scenario;
        let ut = &s.update_times;
        // The viewport is set once, before the maps: LodPlugin only fills in a Viewport that is not there yet.
        app.add_plugins(TimePlugin)
            .add_plugins(CorePlugin { seed: s.seed() })
            .insert_resource(s.viewport())
            .add_plugins(MapsPlugin {
                size: WorldSize { w: s.world.w, h: s.world.h },
                comfort_every: ut.maps_comfort,
                comfort_offset: 0,
                lod: s.lod_settings(),
                ..MapsPlugin::default()
            })
            .add_plugins(PhysicsPlugin { config: s.params.physics })
            .add_plugins(PathfindingPlugin)
            .add_plugins(VisionPlugin)
            .add_plugins(NeedsPlugin)
            .add_plugins(StatsPlugin)
            .add_plugins(ActionsPlugin)
            .add_plugins(NeedBasedAiPlugin)
            .add_plugins(DnaPlugin)
            .add_plugins(GrassPlugin {
                kinds: [s.params.objects.algae.clone(), s.params.objects.weed.clone()],
                every: (ut.grass_age, ut.grass_seed, ut.grass_wave),
            });
        apply_tuning(app, &s.params, ut);

        let recorder = Recorder { sample_every: (s.run.sample_every_ticks as u64).max(1), ..Default::default() };
        app.insert_resource(SimSettings { objects: s.params.objects.clone(), speed: s.run.speed })
            .insert_resource(recorder)
            .insert_resource(Bacteria::new(s.bacteria.clone(), s.seed()))
            .init_resource::<MapMeter>()
            .init_resource::<FrameLog>();

        // The one edge between crates that core and the crates do not give: pathing after the AI bridge.
        app.configure_sets(FixedUpdate, PathSet::Nav.after(NeedAiSet::Bridge))
            .configure_sets(
                FixedUpdate,
                (SimSet::Lifecycle, SimSet::Record).chain().after(StatsSet::Health).in_set(TickSet::Post),
            )
            .configure_sets(FixedUpdate, GrassSet::Run.after(decay_system).in_set(SimSet::Lifecycle))
            .add_systems(
                FixedUpdate,
                (birth_system, pregnancy_system, corpse_system, poop_system, decay_system, bacteria_system)
                    .chain()
                    .in_set(SimSet::Lifecycle),
            )
            .add_systems(FixedUpdate, (action_tally, species_born_system, record_tick).chain().in_set(SimSet::Record))
            .add_systems(PreUpdate, apply_speed.after(apply_controls))
            .add_systems(FixedLast, map_tick_system)
            .add_systems(First, frame_start)
            .add_systems(Last, (frame_end, map_meter_system).chain().after(measure_speed));
    }
}

/// Sets the relative speed every frame, after core's apply_controls (which only sets it when SimSpeed changes).
fn apply_speed(settings: bevy_ecs::prelude::Res<SimSettings>, mut virt: bevy_ecs::prelude::ResMut<Time<Virtual>>) {
    virt.set_relative_speed_f64(settings.speed);
}
