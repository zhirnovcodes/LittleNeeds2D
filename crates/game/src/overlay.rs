//! Debug overlays: one map overlay texture at z = 4 (repainted at most `hz` times a second while visible), gizmo
//! paths, and gizmos for the selected creature (ring and vision square).

use bevy::image::Image;
use bevy::prelude::*;
use ln_core::{footprint_side, Transform2, Vec2};
use maps::{CollisionLayer, ComfortMap, DensityMap, NutritionMap, WorldSize};
use pathfinding::Path;
use vision::NearSightedVision;

use crate::app::GameSettings;
use crate::render_cfg::{OverlayCfg, RenderSettings};
use crate::statics::new_image;
use crate::ui::panel::Selected;
use crate::view::world_to_screen;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Density(CollisionLayer),
    Comfort(CollisionLayer),
    Nutrition(CollisionLayer),
    Paths,
}

impl Overlay {
    /// The order the picker cycles through.
    pub const CYCLE: [Overlay; 8] = [
        Overlay::None,
        Overlay::Density(CollisionLayer::Ground),
        Overlay::Density(CollisionLayer::Crowd),
        Overlay::Comfort(CollisionLayer::Ground),
        Overlay::Comfort(CollisionLayer::Crowd),
        Overlay::Nutrition(CollisionLayer::Ground),
        Overlay::Nutrition(CollisionLayer::Crowd),
        Overlay::Paths,
    ];

    pub fn next(self) -> Overlay {
        let i = Overlay::CYCLE.iter().position(|o| *o == self).unwrap_or(0);
        Overlay::CYCLE[(i + 1) % Overlay::CYCLE.len()]
    }

    pub fn label(self) -> String {
        let cl = |c: CollisionLayer| match c {
            CollisionLayer::Ground => "Ground",
            CollisionLayer::Crowd => "Crowd",
        };
        match self {
            Overlay::None => "Overlay: none".into(),
            Overlay::Density(c) => format!("Overlay: density {}", cl(c)),
            Overlay::Comfort(c) => format!("Overlay: comfort {}", cl(c)),
            Overlay::Nutrition(c) => format!("Overlay: nutrition {}", cl(c)),
            Overlay::Paths => "Overlay: paths".into(),
        }
    }

    /// Does this overlay paint a texture (Paths draws gizmos instead)?
    pub fn is_map(self) -> bool {
        !matches!(self, Overlay::None | Overlay::Paths)
    }
}

fn ramp(from: (u8, u8, u8), to: (u8, u8, u8), t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    [l(from.0, to.0), l(from.1, to.1), l(from.2, to.2)]
}

/// RGBA bytes of a map overlay. Density and nutrition ramp from 0 to their maximum on the grid (fully transparent
/// at 0). Comfort ramps red at -1 to green at +1 over the whole grid.
pub fn paint_overlay(
    kind: Overlay,
    ws: WorldSize,
    density: &DensityMap,
    comfort: &ComfortMap,
    nutrition: &NutritionMap,
    cfg: &OverlayCfg,
) -> Vec<u8> {
    let mut out = vec![0u8; ws.cells() * 4];
    let alpha = (cfg.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let value = |x: u32, y: u32| -> f32 {
        match kind {
            Overlay::Density(c) => *density.layers[c as usize].texel_ref(ln_core::Lod::L3, ln_core::IVec2::new(x as i32, y as i32)),
            Overlay::Comfort(c) => comfort.level3(c, ln_core::IVec2::new(x as i32, y as i32)).clamp(-1.0, 1.0),
            Overlay::Nutrition(c) => nutrition.level3(c, ln_core::IVec2::new(x as i32, y as i32)),
            _ => 0.0,
        }
    };
    let max = match kind {
        Overlay::Density(c) => density.layers[c as usize].level(ln_core::Lod::L3).iter().copied().fold(0.0f32, f32::max),
        Overlay::Nutrition(c) => nutrition.layers[c as usize].level(ln_core::Lod::L3).iter().copied().fold(0.0f32, f32::max),
        _ => 1.0,
    };
    if !kind.is_map() {
        return out;
    }
    for y in 0..ws.h {
        for x in 0..ws.w {
            let v = value(x, y);
            let i = (y * ws.w + x) as usize * 4;
            let px = match kind {
                Overlay::Comfort(_) => {
                    let c = ramp(cfg.comfort.0, cfg.comfort.1, (v + 1.0) / 2.0);
                    [c[0], c[1], c[2], alpha]
                }
                Overlay::Density(_) => {
                    if v <= 0.0 || max <= 0.0 {
                        [0, 0, 0, 0]
                    } else {
                        let c = ramp(cfg.density.0, cfg.density.1, v / max);
                        [c[0], c[1], c[2], alpha]
                    }
                }
                _ => {
                    if v <= 0.0 || max <= 0.0 {
                        [0, 0, 0, 0]
                    } else {
                        let c = ramp(cfg.nutrition.0, cfg.nutrition.1, v / max);
                        [c[0], c[1], c[2], alpha]
                    }
                }
            };
            out[i..i + 4].copy_from_slice(&px);
        }
    }
    out
}

/// The overlay sprite and its state.
#[derive(Resource)]
pub struct OverlayTex {
    pub handle: Handle<Image>,
    pub entity: Entity,
    pub timer: Timer,
    pub last: Option<Overlay>,
}

pub fn setup_overlay(mut cmd: Commands, ws: Res<WorldSize>, settings: Res<RenderSettings>, mut images: ResMut<Assets<Image>>) {
    let handle = images.add(new_image(*ws, vec![0u8; ws.cells() * 4]));
    let entity = cmd
        .spawn((
            Sprite { image: handle.clone(), custom_size: Some(Vec2::new(ws.w as f32, ws.h as f32)), ..default() },
            Transform::from_xyz(ws.w as f32 / 2.0, ws.h as f32 / 2.0, 4.0),
            Visibility::Hidden,
        ))
        .id();
    let hz = settings.overlay.hz.max(0.1);
    cmd.insert_resource(OverlayTex { handle, entity, timer: Timer::from_seconds(1.0 / hz, TimerMode::Repeating), last: None });
}

/// Repaints the overlay texture at most `hz` times a second while it is visible, and at once when it changes.
#[allow(clippy::too_many_arguments)]
pub fn overlay_repaint(
    real: Res<Time<bevy_time::Real>>,
    ws: Res<WorldSize>,
    settings: Res<RenderSettings>,
    game: Res<GameSettings>,
    density: Res<DensityMap>,
    comfort: Res<ComfortMap>,
    nutrition: Res<NutritionMap>,
    mut tex: ResMut<OverlayTex>,
    mut images: ResMut<Assets<Image>>,
    mut vis: Query<&mut Visibility>,
) {
    let kind = game.overlay;
    if let Ok(mut v) = vis.get_mut(tex.entity) {
        *v = if kind.is_map() { Visibility::Inherited } else { Visibility::Hidden };
    }
    if !kind.is_map() {
        tex.last = Some(kind);
        return;
    }
    tex.timer.tick(real.delta());
    let changed = tex.last != Some(kind);
    if !(changed || tex.timer.just_finished()) {
        return;
    }
    let bytes = paint_overlay(kind, *ws, &density, &comfort, &nutrition, &settings.overlay);
    if let Some(mut img) = images.get_mut(&tex.handle) {
        img.data = Some(bytes);
    }
    tex.last = Some(kind);
}

/// Gizmo lines for every creature's path (Overlay::Paths), and the ring and vision square of the selected creature.
pub fn draw_gizmos(
    mut gizmos: Gizmos,
    ws: Res<WorldSize>,
    game: Res<GameSettings>,
    settings: Res<RenderSettings>,
    selected: Res<Selected>,
    paths: Query<&Path>,
    bodies: Query<(&Transform2, Option<&NearSightedVision>)>,
) {
    if game.overlay == Overlay::Paths {
        for path in &paths {
            let mut prev: Option<Vec2> = None;
            for n in path.nodes.iter() {
                let p = world_to_screen(*n, *ws);
                if let Some(q) = prev {
                    gizmos.line_2d(q, p, Color::srgb_u8(120, 200, 255));
                }
                prev = Some(p);
            }
        }
    }
    if let Some(e) = selected.0 {
        if let Ok((t, vision)) = bodies.get(e) {
            let c = world_to_screen(t.pos, *ws);
            let (r, g, b) = settings.colours.select_ring;
            let ring = Color::srgb_u8(r, g, b);
            gizmos.circle_2d(Isometry2d::from_translation(c), footprint_side(t.size) as f32 / 2.0 + 1.0, ring);
            if let Some(v) = vision {
                gizmos.rect_2d(Isometry2d::from_translation(c), Vec2::splat(v.range as f32 * 2.0), Color::srgba(1.0, 1.0, 1.0, 0.5));
            }
        }
    }
}
