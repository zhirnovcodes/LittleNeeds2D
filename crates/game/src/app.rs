//! GamePlugin: SimPlugin plus every game plugin, and the builders. Two builders: the windowed game, and the headless
//! app the G2 test uses (SimPlugin, the world and the founders, no window and no render).

use bevy::app::{App, FixedFirst, Plugin, PostUpdate, PreUpdate, Startup, Update, Last};
use bevy::image::Image;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy_time::TimeUpdateStrategy;
use ln_core::{count_tick, measure_speed, apply_controls, Layer, SimSpeed, Vec2};
use maps::WorldSize;
use sim::founders::spawn_founders;
use sim::input::{species_for, Input};
use sim::lifecycle::SimSettings;
use sim::world_gen::spawn_world;
use sim::SimPlugin;

use crate::control::press_speed;
use crate::input::{CurrentInput, InputSource};
use crate::overlay::{draw_gizmos, overlay_repaint, setup_overlay, Overlay};
use crate::render_cfg::RenderSettings;
use crate::sprites::{attach_sprites, interpolate_sprites, store_prev};
use crate::statics::{create_layer_textures, repaint_statics, water_colour};
use crate::ui::{log, panel, top_bar};
use crate::perf::{perf_line, PerfState};
use crate::view::{camera_apply, camera_input, setup_camera, Drag, View};

/// Live values the UI changes. Starts from RenderSettings; nothing is written back to the file.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct GameSettings {
    pub texel_px: f32,
    pub lower_dim: f32,
    pub weed_alpha: f32,
    /// Layer slider, -1 to 1. Below 0 the upper layers fade; above 0 a solid cover hides the lower layers.
    pub layer_view: f32,
    pub overlay: Overlay,
}

impl GameSettings {
    pub fn from_render(r: &RenderSettings) -> Self {
        Self { texel_px: r.view.texel_px, lower_dim: r.colours.lower_dim, weed_alpha: r.colours.weed_alpha, layer_view: 0.0, overlay: Overlay::None }
    }
}

/// Marks a layer's texture sprite (the HigherGrass one gets the weed alpha).
#[derive(Component, Clone, Copy)]
pub struct LayerSprite(pub Layer);

/// The solid cover between LowerGrass and Crowd that the Layer slider fades in above 0.
#[derive(Component)]
pub struct LayerCover;

/// The panel's "new seed" toggle.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewSeed(pub bool);

/// The game for one input. `input` holds the prepared scenario (so a Restart keeps the seed) and the species.
pub struct GamePlugin {
    pub input: Input,
    pub source: InputSource,
    pub render: RenderSettings,
}

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        let ws = WorldSize { w: self.input.scenario.world.w, h: self.input.scenario.world.h };
        app.add_plugins(SimPlugin { scenario: self.input.scenario.clone() })
            .insert_resource(CurrentInput { input: self.input.clone(), source: self.source.clone() })
            .insert_resource(GameSettings::from_render(&self.render))
            .insert_resource(self.render.clone())
            .insert_resource(View {
                centre: Vec2::new(ws.w as f32, ws.h as f32) / 2.0,
                texel_px: self.render.view.texel_px,
            })
            .insert_resource(self.source.clone())
            .insert_resource(NewSeed::default())
            .init_resource::<Drag>()
            .init_resource::<panel::Selected>()
            .init_resource::<log::GameLog>()
            .init_resource::<PerfState>()
            .init_resource::<top_bar::UiClock>()
            .init_resource::<top_bar::PendingLoad>()
            .add_systems(
                Startup,
                (setup_scene, setup_camera, setup_overlay, top_bar::spawn, panel::spawn, log::spawn, start_speed).chain(),
            )
            .add_systems(PreUpdate, top_bar::buttons.before(apply_controls))
            .add_systems(FixedFirst, store_prev.before(count_tick))
            .add_systems(PostUpdate, interpolate_sprites.before(TransformSystems::Propagate))
            .add_systems(
                Update,
                (
                    camera_input,
                    camera_apply,
                    panel::click_select,
                    attach_sprites,
                    repaint_statics,
                    overlay_repaint,
                    apply_visual_settings,
                    draw_gizmos,
                    log::log_system,
                    top_bar::poll_load,
                    top_bar::readouts,
                    panel::update_panel,
                    log::update_log_text,
                )
                    .chain(),
            )
            .add_systems(Last, perf_line.after(measure_speed));
    }
}

/// Startup: the four layer textures with their sprites, and the water background.
fn setup_scene(mut cmd: Commands, ws: Res<WorldSize>, settings: Res<RenderSettings>, mut images: ResMut<Assets<Image>>) {
    let tex = create_layer_textures(*ws, &mut images);
    let w = ws.w as f32;
    let h = ws.h as f32;
    cmd.spawn((
        Sprite { color: water_colour(&settings), custom_size: Some(Vec2::new(w, h)), ..default() },
        Transform::from_xyz(w / 2.0, h / 2.0, -1.0),
    ));
    for (i, layer) in Layer::ALL.iter().enumerate() {
        let weed = if *layer == Layer::HigherGrass { settings.colours.weed_alpha } else { 1.0 };
        cmd.spawn((
            Sprite {
                image: tex.images[i].clone(),
                custom_size: Some(Vec2::new(w, h)),
                color: Color::srgba(1.0, 1.0, 1.0, weed),
                ..default()
            },
            Transform::from_xyz(w / 2.0, h / 2.0, i as f32),
            LayerSprite(*layer),
        ));
    }
    let (r, g, b) = settings.colours.layer_cover;
    cmd.spawn((
        Sprite { color: Color::srgba_u8(r, g, b, 0), custom_size: Some(Vec2::new(w, h)), ..default() },
        Transform::from_xyz(w / 2.0, h / 2.0, 1.75), // above LowerGrass sprites (1.5), below the Crowd texture (2)
        LayerCover,
    ));
    cmd.insert_resource(tex);
}

/// Startup: the game starts at x1 whatever the input file's run.speed says.
fn start_speed(mut sim_speed: ResMut<SimSpeed>, mut settings: ResMut<SimSettings>) {
    press_speed(SimSpeed::X1, &mut sim_speed, &mut settings);
}

/// Update: the weed alpha on its sprite, and the render settings' water colour.
fn apply_visual_settings(
    game: Res<GameSettings>,
    settings: Res<RenderSettings>,
    mut layers: Query<(&LayerSprite, &mut Sprite), Without<LayerCover>>,
    mut cover: Query<&mut Sprite, With<LayerCover>>,
) {
    if !game.is_changed() && !settings.is_changed() {
        return;
    }
    let (upper, cover_a) = crate::control::layer_alphas(game.layer_view, settings.colours.layer_min_alpha);
    for (l, mut s) in &mut layers {
        let a = match l.0 {
            Layer::HigherGrass => game.weed_alpha * upper,
            Layer::Crowd => upper,
            _ => 1.0,
        };
        let c = s.color.to_srgba();
        s.color = Color::srgba(c.red, c.green, c.blue, a);
    }
    let (r, g, b) = settings.colours.layer_cover;
    for mut s in &mut cover {
        s.color = Color::srgba_u8(r, g, b, (cover_a * 255.0).round() as u8);
    }
}

/// The headless app for the G2 test and for tools: SimPlugin, the world and the founders from the input, and a fixed
/// frame time. No window, no render, no game systems.
pub fn build_headless(input: &Input, frame: std::time::Duration) -> Result<App, String> {
    let s = input.scenario.prepare();
    s.validate().map_err(|e| e.0)?;
    let inline = species_for(input).map_err(|e| e.0)?;
    let mut app = App::new();
    app.add_plugins(SimPlugin { scenario: s.clone() });
    spawn_world(app.world_mut(), &s).map_err(|e| e.0)?;
    spawn_founders(app.world_mut(), &s, Some(&inline)).map_err(|e| e.0)?;
    app.insert_resource(TimeUpdateStrategy::ManualDuration(frame));
    Ok(app)
}

/// The windowed game: DefaultPlugins with Bevy's TimePlugin disabled (SimPlugin adds it), then GamePlugin, then the
/// world and the founders.
pub fn build_game_app(input: &Input, source: InputSource, render: RenderSettings) -> Result<App, String> {
    let s = input.scenario.prepare();
    s.validate().map_err(|e| e.0)?;
    let inline = species_for(input).map_err(|e| e.0)?;
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.build().disable::<bevy::time::TimePlugin>().set(WindowPlugin {
        primary_window: Some(Window {
            title: "Little Needs 2D".into(),
            fit_canvas_to_parent: true,       // fill the page in the browser
            prevent_default_event_handling: true, // keep the wheel and right-drag for the camera
            ..default()
        }),
        ..default()
    }));
    let prepared = Input { scenario: s.clone(), species: input.species.clone() };
    app.add_plugins(GamePlugin { input: prepared, source, render });
    spawn_world(app.world_mut(), &s).map_err(|e| e.0)?;
    spawn_founders(app.world_mut(), &s, Some(&inline)).map_err(|e| e.0)?;
    Ok(app)
}
