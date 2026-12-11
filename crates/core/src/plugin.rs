use bevy_app::{App, FixedFirst, FixedUpdate, Last, Plugin, PreUpdate};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{Fixed, Time, Virtual};

use crate::rng::RngSeeder;
use crate::time::{apply_controls, count_tick, measure_speed, max_delta, FrameTicks, SimControl, SimSpeed, SimStats, SimTick, TickSet, TICK_HZ};

/// Configures Bevy's clock and the FixedUpdate sets.
pub struct CorePlugin {
    /// The game passes a time-based seed; tests pass a fixed one.
    pub seed: u64,
}

impl Plugin for CorePlugin {
    fn build(&self, app: &mut App) {
        // Needs Bevy's TimePlugin: hosts and tests add it (plus App::new() for the schedules).
        app.insert_resource(Time::<Fixed>::from_hz(TICK_HZ))
            .init_resource::<Time<Virtual>>()
            .init_resource::<SimSpeed>()
            .init_resource::<SimControl>()
            .init_resource::<SimTick>()
            .init_resource::<SimStats>()
            .init_resource::<FrameTicks>()
            .insert_resource(RngSeeder::new(self.seed))
            .configure_sets(FixedUpdate, (TickSet::Physics, TickSet::Behaviour, TickSet::Post).chain())
            .add_systems(PreUpdate, apply_controls)
            .add_systems(FixedFirst, count_tick)
            .add_systems(Last, measure_speed);
        app.world_mut()
            .resource_mut::<Time<Virtual>>()
            .set_max_delta(max_delta());
    }
}
