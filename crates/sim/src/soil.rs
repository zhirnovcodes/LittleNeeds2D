//! Soil: which cells grass can grow on. One Perlin noise over the world, the same for every kind of grass, leaves
//! `bare` of the ground without any. The god seed moves the pattern, so each world has its own.

use bevy_ecs::resource::Resource;
use ln_core::{IVec2, SimRng, Vec2};
use maps::{perlin2, WorldSize};

use crate::scenario::SoilCfg;

const SOIL_SALT: u64 = 0x0050_11A5;
/// Samples per side for finding the noise value that leaves the wanted share bare.
const SAMPLES: u32 = 128;

#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct Soil {
    offset: Vec2,
    scale: f32,
    /// Cells with noise below this are bare.
    level: f32,
}

impl Soil {
    /// Grass grows everywhere.
    pub const ALL: Self = Self { offset: Vec2::ZERO, scale: 1.0, level: f32::NEG_INFINITY };

    pub fn new(cfg: &SoilCfg, ws: WorldSize, seed: u64) -> Self {
        let mut rng = SimRng::from_seed(seed ^ SOIL_SALT);
        let mut soil = Self {
            offset: Vec2::new(rng.range_f32(0.0, 1000.0), rng.range_f32(0.0, 1000.0)),
            scale: cfg.scale,
            level: f32::NEG_INFINITY,
        };
        if cfg.bare > 0.0 {
            let at = |i: u32, side: u32| ((i as f32 + 0.5) / SAMPLES as f32 * side as f32) as i32;
            let mut v: Vec<f32> = (0..SAMPLES * SAMPLES)
                .map(|i| soil.noise(IVec2::new(at(i % SAMPLES, ws.w), at(i / SAMPLES, ws.h))))
                .collect();
            v.sort_unstable_by(f32::total_cmp);
            soil.level = v[((v.len() as f32 * cfg.bare) as usize).min(v.len() - 1)];
        }
        soil
    }

    fn noise(&self, cell: IVec2) -> f32 {
        perlin2((cell.as_vec2() + Vec2::splat(0.5)) / self.scale + self.offset)
    }

    /// True if grass can grow on the cell.
    pub fn grows(&self, cell: IVec2) -> bool {
        self.noise(cell) >= self.level
    }
}
