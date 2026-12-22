//! The camera system that moves the windows, and the start-up build.

use bevy_app::{App, FixedFirst, Plugin, Startup};
use bevy_ecs::message::MessageWriter;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Local, Res, ResMut};
use bevy_math::IVec2;
use bevy_time::{Time, Virtual};
use ln_core::{clock_speed, count_tick, Lod, TexRect, WorldSize};

use crate::settings::{shift_at, LodSettings, Viewport};
use crate::state::{placement, zone_rects, ChunksExposed, LodState};

/// Inserts LodSettings, Viewport (init_resource, so a host's value wins), LodState and the
/// ChunksExposed message. Needs WorldSize in the app.
pub struct LodPlugin {
    pub settings: LodSettings,
}

impl Plugin for LodPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.settings.clone())
            .init_resource::<Viewport>()
            .init_resource::<LodState>()
            .add_message::<ChunksExposed>()
            .add_systems(Startup, lod_init_system)
            .add_systems(FixedFirst, lod_camera_system.after(count_tick));
    }
}

/// Cells of whole chunks: [c0, c1) in chunk units.
fn chunks_rect(c0: IVec2, c1: IVec2, chunk: i32) -> TexRect {
    TexRect {
        x0: c0.x * chunk,
        y0: c0.y * chunk,
        x1: c1.x * chunk,
        y1: c1.y * chunk,
    }
}

/// The whole window of a level, as one message.
fn whole(lod: Lod, st: &LodState) -> ChunksExposed {
    let o = st.levels[lod.0 as usize].origin_chunk;
    let s = st.levels[lod.0 as usize].size_chunks.as_ivec2();
    ChunksExposed {
        lod,
        rect: chunks_rect(o, o + s, st.chunk as i32),
    }
}

/// Builds the state from the settings and viewport, and exposes every active window.
pub fn lod_init_system(
    settings: Res<LodSettings>,
    world: Res<WorldSize>,
    vp: Res<Viewport>,
    mut state: ResMut<LodState>,
    mut out: MessageWriter<ChunksExposed>,
) {
    *state = LodState::build(&settings, *world, &vp);
    for lod in Lod::ALL {
        if state.levels[lod.0 as usize].active {
            out.write(whole(lod, &state));
        }
    }
}

/// The shift wanted but not used yet, and since when (real time). See LodSettings::shift_settle_s.
#[derive(Default)]
pub struct Settle(Option<(u8, bevy_platform::time::Instant)>);

/// Remembers the inputs of the last build. The first run records them without rebuilding,
/// because lod_init_system already built from the same resources.
#[derive(Default)]
pub struct BuiltFrom(Option<(LodSettings, WorldSize)>);

/// Moves the level textures to the viewport and sets the shift from the zoom and the sim speed (speed_shift). Runs in FixedFirst,
/// before the maps fill. A level that turns on, or every used level when the shift changes (each
/// zone's hi changed), is exposed whole; a move exposes only the newly covered chunks.
pub fn lod_camera_system(
    settings: Res<LodSettings>,
    world: Res<WorldSize>,
    vp: Res<Viewport>,
    virt: Option<Res<Time<Virtual>>>,
    mut state: ResMut<LodState>,
    mut built: Local<BuiltFrom>,
    mut settle: Local<Settle>,
    mut out: MessageWriter<ChunksExposed>,
) {
    let speed = clock_speed(virt.as_deref());
    let changed = match &built.0 {
        None => false,
        Some((s, w)) => s != &*settings || w != &*world,
    };
    if built.0.is_none() || changed {
        built.0 = Some((settings.clone(), *world));
    }
    if changed {
        let generation = state.generation + 1;
        *state = LodState::build_at(&settings, *world, &vp, speed);
        state.generation = generation;
        for lod in Lod::ALL {
            if state.levels[lod.0 as usize].active {
                out.write(whole(lod, &state));
            }
        }
        return;
    }

    let chunk = state.chunk as i32;
    let want = shift_at(vp.zoom, speed, &settings, *world);
    // A new shift is used once it has been wanted for shift_settle_s; meanwhile the old one stays.
    let shift = if want == state.shift || settings.shift_settle_s <= 0.0 {
        settle.0 = None;
        want
    } else {
        match settle.0 {
            Some((s, since)) if s == want => {
                if since.elapsed().as_secs_f32() >= settings.shift_settle_s {
                    settle.0 = None;
                    want
                } else {
                    state.shift
                }
            }
            _ => {
                settle.0 = Some((want, bevy_platform::time::Instant::now()));
                state.shift
            }
        }
    };
    let shift_changed = shift != state.shift;
    state.shift = shift;
    state.zone_rects = zone_rects(&settings, *world, &vp, shift);
    for lod in Lod::ALL {
        let i = lod.0 as usize;
        let (active, origin) = placement(&settings, *world, &vp, lod, shift);
        let size = state.levels[i].size_chunks.as_ivec2();
        let win = &mut state.levels[i];
        if !active {
            // Not used: keep it on the camera so it is placed when it turns on.
            win.active = false;
            win.origin_chunk = origin;
            continue;
        }
        if !win.active || shift_changed {
            // Turning on, or the zones' levels changed: place it and expose it whole.
            win.active = true;
            win.origin_chunk = origin;
            out.write(ChunksExposed {
                lod,
                rect: chunks_rect(origin, origin + size, chunk),
            });
            continue;
        }
        let old = win.origin_chunk;
        if old == origin {
            continue;
        }
        win.origin_chunk = origin;
        let d = origin - old;
        if d.x.abs() >= size.x || d.y.abs() >= size.y {
            out.write(ChunksExposed {
                lod,
                rect: chunks_rect(origin, origin + size, chunk),
            });
            continue;
        }
        // Column strip (full new height), then the row strip over the rest of the width.
        let mut rest_x0 = origin.x;
        let mut rest_x1 = origin.x + size.x;
        if d.x != 0 {
            let (c0, c1) = if d.x > 0 {
                (origin.x + size.x - d.x, origin.x + size.x)
            } else {
                (origin.x, origin.x - d.x)
            };
            out.write(ChunksExposed {
                lod,
                rect: chunks_rect(IVec2::new(c0, origin.y), IVec2::new(c1, origin.y + size.y), chunk),
            });
            if d.x > 0 {
                rest_x1 -= d.x;
            } else {
                rest_x0 -= d.x;
            }
        }
        if d.y != 0 {
            let (r0, r1) = if d.y > 0 {
                (origin.y + size.y - d.y, origin.y + size.y)
            } else {
                (origin.y, origin.y - d.y)
            };
            out.write(ChunksExposed {
                lod,
                rect: chunks_rect(IVec2::new(rest_x0, r0), IVec2::new(rest_x1, r1), chunk),
            });
        }
    }
}
