use bevy_ecs::prelude::{Res, ResMut};
use ln_core::{Vec2, TEXELS_PER_METRE};
use ln_core::{IVec2, Lod};
use maps::{CollisionLayer, DensityMap, PushOutMap, TexRect, WorldSize};

use crate::config::PhysicsConfig;
use crate::plugin::PhysicsMetrics;

/// Every tick, for every texel of both layers (a gather: each cell writes only itself):
/// g = central-difference gradient of density, outside the world = bank_density;
/// PushOut = [-g.x, -g.y, |g|], pointing from dense to sparse. Bodies deposit a pyramid (see
/// Coverage::deposit), so the gradient is non-zero inside them too, pointing to the nearest edge.
pub fn push_out_system(
    cfg: Res<PhysicsConfig>,
    ws: Res<WorldSize>,
    density: Res<DensityMap>,
    mut push: ResMut<PushOutMap>,
    mut m: ResMut<PhysicsMetrics>,
) {
    let t0 = bevy_platform::time::Instant::now();
    let (w, h) = (ws.w as i32, ws.h as i32);
    let bank = cfg.bank_density;
    let mut max_density = 0.0f32;
    for cl in 0..2 {
        let d = &density.layers[cl];
        let at = |x: i32, y: i32| -> f32 {
            if x < 0 || y < 0 || x >= w || y >= h {
                bank
            } else {
                *d.texel_ref(Lod::L3, IVec2::new(x, y))
            }
        };
        let out = &mut push.layers[cl];
        for y in 0..h {
            for x in 0..w {
                let gx = (at(x + 1, y) - at(x - 1, y)) * 0.5;
                let gy = (at(x, y + 1) - at(x, y - 1)) * 0.5;
                *out.texel_mut(Lod::L3, IVec2::new(x, y)) = [-gx, -gy, (gx * gx + gy * gy).sqrt()];
                max_density = max_density.max(*d.texel_ref(Lod::L3, IVec2::new(x, y)));
            }
        }
    }
    m.max_density = max_density;
    m.push_ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Average push (dx, dy) over a clipped footprint, in density-gradient units. Zero for an empty footprint.
pub fn sample_push(push: &PushOutMap, cl: CollisionLayer, fp: TexRect) -> Vec2 {
    let n = fp.w().max(0) * fp.h().max(0);
    if n == 0 {
        return Vec2::ZERO;
    }
    let g = &push.layers[cl as usize];
    let mut s = Vec2::ZERO;
    for (x, y) in fp.cells() {
        let p = *g.texel_ref(Lod::L3, IVec2::new(x, y));
        s.x += p[0];
        s.y += p[1];
    }
    s / n as f32
}

/// Mean density under a clipped footprint. Zero for an empty footprint.
pub fn mean_density(density: &DensityMap, cl: CollisionLayer, fp: TexRect) -> f32 {
    let n = fp.w().max(0) * fp.h().max(0);
    if n == 0 {
        return 0.0;
    }
    let g = &density.layers[cl as usize];
    let mut s = 0.0f32;
    for (x, y) in fp.cells() {
        s += *g.texel_ref(Lod::L3, IVec2::new(x, y));
    }
    s / n as f32
}

/// The exact square a body covers, in texel units: side max(1, size) texels, centred on its position.
/// Texels on the square's edges are covered only partly. Using the same area weights to add density
/// and to read the push makes both continuous in position: moving a fraction of a texel changes the
/// push a little, never in one jump, so a body pressed against a rock finds a resting point instead of
/// stepping in and out every tick. The body's own density still cancels exactly (same square both ways).
#[derive(Clone, Copy, Debug)]
pub struct Coverage {
    lo: Vec2,
    hi: Vec2,
    centre: Vec2,
    half: f32,
    /// Texels touched, clipped to the world.
    pub rect: TexRect,
}

impl Coverage {
    pub fn new(pos: Vec2, size: f32, ws: WorldSize) -> Self {
        let side = if size.is_finite() { size.max(1.0) } else { 1.0 };
        let c = pos * TEXELS_PER_METRE;
        let lo = c - Vec2::splat(side * 0.5);
        let hi = c + Vec2::splat(side * 0.5);
        let rect = TexRect {
            x0: (lo.x.floor() as i32).max(0),
            y0: (lo.y.floor() as i32).max(0),
            x1: (hi.x.ceil() as i32).min(ws.w as i32),
            y1: (hi.y.ceil() as i32).min(ws.h as i32),
        };
        Self { lo, hi, centre: c, half: side * 0.5, rect }
    }

    /// Covered share of texel (x, y), 0..1.
    #[inline]
    pub fn weight(&self, x: i32, y: i32) -> f32 {
        let wx = ((x + 1) as f32).min(self.hi.x) - (x as f32).max(self.lo.x);
        let wy = ((y + 1) as f32).min(self.hi.y) - (y as f32).max(self.lo.y);
        wx.max(0.0) * wy.max(0.0)
    }

    /// The pyramid profile at texel (x, y): 1 at the centre, falling linearly to `edge_share` at the
    /// square's edge (square distance, so the slope points straight to the nearest edge).
    #[inline]
    pub fn shape(&self, x: i32, y: i32, edge_share: f32) -> f32 {
        let e = edge_share.clamp(0.0, 1.0);
        let d = (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - self.centre).abs().max_element();
        let t = if self.half > 0.0 { (d / self.half).min(1.0) } else { 0.0 };
        1.0 - (1.0 - e) * t
    }

    /// Share of the body's density deposited on texel (x, y): covered area times the pyramid profile.
    #[inline]
    pub fn deposit(&self, x: i32, y: i32, edge_share: f32) -> f32 {
        self.weight(x, y) * self.shape(x, y, edge_share)
    }

    /// The weighted mean of the body's own deposit under its own square, per unit of density.
    pub fn self_share(&self, edge_share: f32) -> f32 {
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for (x, y) in self.rect.cells() {
            let w = self.weight(x, y);
            a += w * self.deposit(x, y, edge_share);
            b += w;
        }
        if b > 0.0 { a / b } else { 0.0 }
    }

    /// Every touched texel with its weight.
    pub fn cells(self) -> impl Iterator<Item = (i32, i32, f32)> {
        self.rect.cells().map(move |(x, y)| (x, y, self.weight(x, y)))
    }
}

/// Area-weighted average push (dx, dy) under a body's exact square, in density-gradient units.
pub fn sample_push_at(push: &PushOutMap, cl: CollisionLayer, cov: Coverage) -> Vec2 {
    let g = &push.layers[cl as usize];
    let (mut s, mut wsum) = (Vec2::ZERO, 0.0f32);
    for (x, y, w) in cov.cells() {
        let p = *g.texel_ref(Lod::L3, IVec2::new(x, y));
        s += Vec2::new(p[0], p[1]) * w;
        wsum += w;
    }
    if wsum > 0.0 { s / wsum } else { Vec2::ZERO }
}

/// Area-weighted mean density under a body's exact square.
pub fn mean_density_at(density: &DensityMap, cl: CollisionLayer, cov: Coverage) -> f32 {
    let g = &density.layers[cl as usize];
    let (mut s, mut wsum) = (0.0f32, 0.0f32);
    for (x, y, w) in cov.cells() {
        s += *g.texel_ref(Lod::L3, IVec2::new(x, y)) * w;
        wsum += w;
    }
    if wsum > 0.0 { s / wsum } else { 0.0 }
}
