//! lod: level-of-detail zones and fixed-size level textures around the camera, the per-texel texture and slot storage that
//! maps will move to, and the LOD testbed support. See Documents/crates/lod.html for the spec.

pub mod plugin;
pub mod settings;
pub mod slots;
pub mod state;
pub mod tex;

pub use plugin::{lod_camera_system, lod_init_system, LodPlugin};
pub use settings::{max_level, resolve_local, shift_at, shift_of, speed_shift, window_cells, world_cells, LodSettings, Viewport, Zone};
pub use slots::LodSlots;
pub use state::{centred_rect, level_used, sizes_chunks, zone_rects, ChunksExposed, LevelWindow, LodState};
pub use tex::{LodTex, LodValue, Reduce};

pub mod prelude {
    pub use crate::plugin::*;
    pub use crate::settings::*;
    pub use crate::slots::*;
    pub use crate::state::*;
    pub use crate::tex::*;
}
