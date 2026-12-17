use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::lifecycle::RemovedComponents;
use bevy_ecs::prelude::{Added, Changed, Or, Query, Res, ResMut, With};
use bevy_ecs::resource::Resource;
use bevy_ecs::system::Local;
use ln_core::{Layer, Render, Transform2, Vec2};

use crate::color_map::{colour_item, paint, ColorLayer, ColourItem};
// `paint` is shared by the per-tick colour fill and the static bake.
use crate::comfort::{add_comfort, ComfortSource};
use crate::cover::TexelCover;
use crate::shape::BlobShape;
use crate::grid::{LayerGrid, WorldSize};
use crate::plugin::MapsMetrics;
use crate::tiles::{run_fill, FillMode, TileBins};

/// Never moves. Baked into StaticBase, skipped by per-tick fills (but still in the position hash).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct MapStatic;

/// Baseline for the per-tick fills. Colour and comfort are baked by maps; density by physics (D6).
#[derive(Resource)]
pub struct StaticBase {
    pub color: [ColorLayer; 4],
    pub comfort: [LayerGrid<f32>; 2],
    /// Written by physics' own bake system.
    pub density: [LayerGrid<f32>; 2],
    /// +1 after every maps bake.
    pub version: u64,
}

impl StaticBase {
    pub fn new(ws: WorldSize) -> Self {
        Self {
            color: [
                ColorLayer::new(ws),
                ColorLayer::new(ws),
                ColorLayer::new(ws),
                ColorLayer::new(ws),
            ],
            comfort: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
            density: [LayerGrid::new(ws, 0.0), LayerGrid::new(ws, 0.0)],
            version: 0,
        }
    }
}

/// True if a static was added, moved or re-coloured, or a static was removed this tick.
pub fn statics_changed(
    added: Query<(), Added<MapStatic>>,
    moved: Query<(), (With<MapStatic>, Or<(Changed<Transform2>, Changed<Render>, Changed<ComfortSource>, Changed<BlobShape>)>)>,
    mut removed: RemovedComponents<MapStatic>,
) -> bool {
    let removed_any = removed.read().count() > 0;
    removed_any || !added.is_empty() || !moved.is_empty()
}

/// True if some static's TexelCover changed (a new seed or share). Colour only: see static_colour_bake.
pub fn cover_changed(q: Query<(), (With<MapStatic>, Changed<TexelCover>)>) -> bool {
    !q.is_empty()
}

/// Repaints the colour baseline from the statics, with their covers. Returns the number of statics.
fn repaint_colour(
    ws: WorldSize,
    base: &mut StaticBase,
    bins: &mut TileBins<ColourItem>,
    statics: impl Iterator<Item = (Entity, Layer, Vec2, f32, ColourItem)>,
) -> u32 {
    for l in base.color.iter_mut() {
        l.mask.clear();
    }
    let mut n = 0u32;
    bins.rebuild(
        ws,
        0,
        statics.map(|x| {
            n += 1;
            x
        }),
    );
    run_fill(ws, bins, FillMode::Plain, |it, w| paint(&mut base.color, it, w));
    n
}

/// Rare: rebuild the baseline from scratch with a serial plain loop, then bump the version.
pub fn static_bake_system(
    ws: Res<WorldSize>,
    mut base: ResMut<StaticBase>,
    mut colour_bins: Local<TileBins<ColourItem>>,
    mut comfort_bins: Local<TileBins<f32>>,
    mut m: ResMut<MapsMetrics>,
    colours: Query<(Entity, &Transform2, &Render, Option<&TexelCover>, Option<&BlobShape>), With<MapStatic>>,
    comfort: Query<(Entity, &Transform2, &ComfortSource), With<MapStatic>>,
) {
    for c in base.comfort.iter_mut() {
        c.clear();
    }

    let statics = repaint_colour(
        *ws,
        &mut base,
        &mut colour_bins,
        colours.iter().map(|(e, t, r, c, sh)| (e, t.layer, t.pos, t.size, colour_item(r, c, sh))),
    );

    comfort_bins.rebuild(*ws, 1, comfort.iter().map(|(e, t, s)| (e, t.layer, t.pos, t.size, s.0)));
    run_fill(*ws, &comfort_bins, FillMode::Plain, |it, w| add_comfort(&mut base.comfort, it, w, *ws));

    base.version += 1;
    m.statics = statics;
    m.bakes += 1;
}

/// Colour only: repaints StaticBase.color with the current covers. Does not touch comfort and does not bump the
/// version, so the comfort fill does not rerun. Runs on cover_changed, after static_bake_system.
pub fn static_colour_bake(
    ws: Res<WorldSize>,
    mut base: ResMut<StaticBase>,
    mut colour_bins: Local<TileBins<ColourItem>>,
    colours: Query<(Entity, &Transform2, &Render, Option<&TexelCover>, Option<&BlobShape>), With<MapStatic>>,
) {
    repaint_colour(
        *ws,
        &mut base,
        &mut colour_bins,
        colours.iter().map(|(e, t, r, c, sh)| (e, t.layer, t.pos, t.size, colour_item(r, c, sh))),
    );
}

/// Run condition for the comfort fill: true once for each new StaticBase version.
pub fn base_version_changed(base: Res<StaticBase>, mut last: Local<u64>) -> bool {
    let changed = base.version != *last;
    *last = base.version;
    changed
}
