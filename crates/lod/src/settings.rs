//! Camera viewport, LOD settings, and the pure window / shift / level rules (rev 2: sizes from the zoom range,
//! see Documents/crates/maps-v0.1.0.html section 2).
//!
//! Level 3's window holds the screen at zoom_max plus 2 chunks. Each coarser level's window is twice the
//! side of the next finer one (with the same texel count), capped at the map. Zone z (A, B, C) is the window
//! of level 3 - z, centred on the camera. A cell in zone z has every level from max_level(z, shift) down to 0;
//! systems ask with a local index 0..=3 that resolve_local maps to round(local x max / 3).
//! shift is how many levels the viewport no longer fits in: zooming out moves every zone up a level.

use bevy_ecs::resource::Resource;
use bevy_math::{UVec2, Vec2};
use ln_core::{Lod, WorldSize};
use serde::{Deserialize, Serialize};

/// Where the camera looks: the viewport position, zoom included. Written by the host (and later by
/// the game) every frame.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Default)]
pub struct Viewport {
    /// Metres.
    pub centre: Vec2,
    /// Metres. Info only: the windows come from the settings, not from this.
    pub size_m: Vec2,
    /// Screen px per cell.
    pub zoom: f32,
}

/// A cell's zone: A inside window 3, B inside window 2, C inside window 1, D everywhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    A = 0,
    B = 1,
    C = 2,
    D = 3,
}

impl Zone {
    pub const ALL: [Zone; 4] = [Zone::A, Zone::B, Zone::C, Zone::D];
}

/// LOD settings. Textures are allocated from these once; changing them reallocates.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LodSettings {
    /// Off: one level-3 texture over the whole world; every cell has only level 3.
    pub enabled: bool,
    /// Px per cell at the game's furthest zoom.
    pub zoom_min: f32,
    /// Px per cell at the game's closest zoom. Level 3 is sized for the screen at this zoom.
    pub zoom_max: f32,
    /// The fixed game screen.
    pub screen_px: UVec2,
    /// Texture step and alignment, in cells. A multiple of 8.
    pub chunk: u32,
    /// 0..=3. Every zone is at least this many levels coarser (the testbed's level picker: 3 - level).
    #[serde(default)]
    pub min_shift: u8,
    /// Real seconds a new shift (from the zoom or the speed) must stay wanted before it is used: a zoom gesture then
    /// rebuilds the maps once, when it stops, not at every step it crosses. 0: at once (headless runs and tests).
    #[serde(default)]
    pub shift_settle_s: f32,
}

impl Default for LodSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            zoom_min: 4.0,
            zoom_max: 8.0,
            screen_px: UVec2::new(1920, 1080),
            chunk: 64,
            min_shift: 0,
            shift_settle_s: 0.0,
        }
    }
}

/// Smallest multiple of chunk that is >= v.
pub fn round_up_chunk(v: u32, chunk: u32) -> u32 {
    v.div_ceil(chunk) * chunk
}

/// The world in cells, rounded up to whole chunks.
pub fn world_cells(s: &LodSettings, world: WorldSize) -> UVec2 {
    UVec2::new(round_up_chunk(world.w, s.chunk), round_up_chunk(world.h, s.chunk))
}

/// Level 3's window in cells, per axis: round_up_chunk(screen_px / zoom_max + 2 chunks), capped at the map.
fn window3(s: &LodSettings, world: WorldSize) -> UVec2 {
    let want = (s.screen_px.as_vec2() / s.zoom_max).ceil().as_uvec2() + UVec2::splat(2 * s.chunk);
    let w3 = UVec2::new(round_up_chunk(want.x, s.chunk), round_up_chunk(want.y, s.chunk));
    w3.min(world_cells(s, world))
}

/// Cells covered by level `lod`'s texture, fixed for the run:
///   window(3) = round_up_chunk(screen_px / zoom_max + 2 chunks)
///   window(k) = min(window(3) * 2^(3 - k), map)   for k = 2, 1
///   window(0) = map
/// Level 3 is also capped at the map (a small map needs no bigger texture).
pub fn window_cells(lod: Lod, s: &LodSettings, world: WorldSize) -> UVec2 {
    let map = world_cells(s, world);
    if lod.0 == 0 {
        return map;
    }
    (window3(s, world) * (1 << (3 - lod.0 as u32))).min(map)
}

/// The smallest shift s in 0..=3 whose window, window(3 - s), holds the viewport at `zoom`:
/// screen_px / zoom + 2 chunks per axis, but never more than the map: a map smaller than the screen fits whole, at
/// level 3. Level 0 is the map, so 3 is the fallback.
/// The result is at least s.min_shift (capped at 3).
pub fn shift_of(zoom: f32, s: &LodSettings, world: WorldSize) -> u8 {
    let map = world_cells(s, world).as_vec2();
    let need = (s.screen_px.as_vec2() / zoom.max(1e-6) + Vec2::splat(2.0 * s.chunk as f32)).min(map);
    let mut shift = 3u8;
    for k in 0..3u8 {
        let w = window_cells(Lod(3 - k), s, world).as_vec2();
        if need.x <= w.x && need.y <= w.y {
            shift = k;
            break;
        }
    }
    shift.max(s.min_shift.min(3))
}

/// Extra shift at a sim speed: every zone one level coarser at x2 and above, two at x4 and above. Maps then cost about
/// the same per real second at x2 or x4 as at x1 (a level has a quarter of the texels of the next finer one).
pub fn speed_shift(speed: f64) -> u8 {
    if speed >= 4.0 {
        2
    } else if speed >= 2.0 {
        1
    } else {
        0
    }
}

/// The shift in use: shift_of the zoom, at least speed_shift of the speed, at most 3. LOD off: 0.
pub fn shift_at(zoom: f32, speed: f64, s: &LodSettings, world: WorldSize) -> u8 {
    if !s.enabled {
        return 0;
    }
    shift_of(zoom, s, world).max(speed_shift(speed)).min(3)
}

/// The finest level a zone has at a shift: max(0, 3 - zone - shift). The zone has every level from
/// 0 up to it (viewport zone at shift 0: L3..L0; the next zone: L2..L0; ...; zone D: L0).
pub fn max_level(zone: Zone, shift: u8) -> Lod {
    Lod((3i32 - zone as i32 - shift as i32).max(0) as u8)
}

/// The global level for a local detail (0 = coarsest wanted ..= 3 = finest wanted) where the finest
/// level present is `max`: round(local * max / 3). local * max / 3 is never x.5, so no ties.
///   max 3: local 3 2 1 0 -> L3 L2 L1 L0      max 2: -> L2 L1 L1 L0
///   max 1: -> L1 L1 L0 L0                    max 0: -> L0 for every local
pub fn resolve_local(local: u8, max: Lod) -> Lod {
    let local = local.min(3) as u32;
    Lod(((local * max.0 as u32 * 2 + 3) / 6) as u8)
}
