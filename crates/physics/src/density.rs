use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::{Query, Res, ResMut, With, Without};
use bevy_ecs::system::Local;
use bevy_platform::time::Instant;
use ln_core::{Transform2, Vec2};
use maps::tiles::{run_fill, BinItem, FillMode, TileBins, TileWriter};
use maps::{CollisionMask, DensityMap, LayerGrid, MapStatic, StaticBase, WorldSize};

use crate::components::{Dynamic, RigidBody};
use crate::plugin::PhysicsMetrics;
use crate::push_out::Coverage;

/// Bin payload: density, layer mask, position (m), size (texels).
type Payload = (f32, CollisionMask, Vec2, f32);

/// Adds the body's density to every layer in its mask, weighted by the share of each texel its exact
/// square covers (see Coverage), so density moves smoothly as the body moves.
fn add_density(layers: &mut [LayerGrid<f32>; 2], it: &BinItem<Payload>, w: TileWriter, ws: WorldSize) {
    let (density, mask, pos, size) = it.p;
    let cov = Coverage::new(pos, size, ws);
    for cl in mask.layers() {
        let g = &mut layers[cl as usize];
        for (x, y, k) in cov.cells() {
            w.check(x, y);
            let i = g.idx(x as u32, y as u32);
            *g.at_mut(i) += density * k;
        }
    }
}

/// Rare: rebuild the static density from scratch (serial plain loop). Runs when StaticBase.version changes.
pub fn density_bake_system(
    ws: Res<WorldSize>,
    mut base: ResMut<StaticBase>,
    statics: Query<(&Transform2, &RigidBody), With<MapStatic>>,
) {
    for l in base.density.iter_mut() {
        l.clear();
    }
    for (t, rb) in &statics {
        for cl in rb.layers.layers() {
            let g = &mut base.density[cl as usize];
            for (x, y, k) in Coverage::new(t.pos, t.size, *ws).cells() {
                let i = g.idx(x as u32, y as u32);
                *g.at_mut(i) += rb.density * k;
            }
        }
    }
}

/// Every tick: copy the static density, then add every moving body through the tile phases.
pub fn density_fill_system(
    ws: Res<WorldSize>,
    mode: Res<FillMode>,
    base: Res<StaticBase>,
    mut map: ResMut<DensityMap>,
    mut bins: Local<TileBins<Payload>>,
    mut m: ResMut<PhysicsMetrics>,
    q: Query<(Entity, &Transform2, &RigidBody), (With<Dynamic>, Without<MapStatic>)>,
) {
    let t0 = Instant::now();
    for c in 0..2 {
        map.layers[c].copy_from(&base.density[c]);
    }
    // Ring 1: the exact square can reach one texel past the whole-texel footprint.
    bins.rebuild(*ws, 1, q.iter().map(|(e, t, rb)| (e, t.layer, t.pos, t.size, (rb.density, rb.layers, t.pos, t.size))));
    m.bodies = bins.len() as u32;
    m.oversize = bins.oversize.len() as u32;
    run_fill(*ws, &bins, *mode, |it, w| add_density(&mut map.layers, it, w, *ws));
    m.density_ms = t0.elapsed().as_secs_f64() * 1000.0;
}
