//! Render settings (spec 5a): one game-only RON file, never sim's input.json. Missing keys take their defaults,
//! an unknown key fails with its path (serde_path_to_error).

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};

pub const EMBEDDED: &str = include_str!("../assets/render.ron");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewCfg {
    pub texel_px: f32,
    pub zoom_steps: Vec<f32>,
    pub drag_px: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColourCfg {
    pub water: (u8, u8, u8),
    pub lower_dim: f32,
    pub weed_alpha: f32,
    pub select_ring: (u8, u8, u8),
    /// Layer slider at +1: this solid colour covers Ground and LowerGrass.
    pub layer_cover: (u8, u8, u8),
    /// Layer slider at -1: Crowd and HigherGrass are drawn at this share of their alpha.
    pub layer_min_alpha: f32,
    /// One press of the Layer - / + buttons.
    pub layer_step: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OverlayCfg {
    pub alpha: f32,
    pub hz: f32,
    pub density: ((u8, u8, u8), (u8, u8, u8)),
    pub comfort: ((u8, u8, u8), (u8, u8, u8)),
    pub nutrition: ((u8, u8, u8), (u8, u8, u8)),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiCfg {
    pub text_hz: f32,
    pub log_lines: usize,
    pub perf_every_s: f32,
}

#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RenderSettings {
    pub view: ViewCfg,
    pub colours: ColourCfg,
    pub overlay: OverlayCfg,
    pub ui: UiCfg,
}

impl Default for ViewCfg {
    fn default() -> Self {
        Self { texel_px: 4.0, zoom_steps: vec![1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0], drag_px: 4.0 }
    }
}

impl Default for ColourCfg {
    fn default() -> Self {
        Self { water: (18, 52, 60), lower_dim: 0.6, weed_alpha: 0.75, select_ring: (255, 230, 80), layer_cover: (10, 22, 70), layer_min_alpha: 0.2, layer_step: 0.25 }
    }
}

impl Default for OverlayCfg {
    fn default() -> Self {
        Self {
            alpha: 0.55,
            hz: 5.0,
            density: ((10, 20, 60), (80, 160, 255)),
            comfort: ((220, 60, 50), (60, 200, 90)),
            nutrition: ((40, 30, 0), (255, 220, 40)),
        }
    }
}

impl Default for UiCfg {
    fn default() -> Self {
        Self { text_hz: 4.0, log_lines: 8, perf_every_s: 5.0 }
    }
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self { view: ViewCfg::default(), colours: ColourCfg::default(), overlay: OverlayCfg::default(), ui: UiCfg::default() }
    }
}

/// Parses and checks a render file. Checks: texel_px is one of zoom_steps, the steps are positive and ascending,
/// and the 0 to 1 values are in range.
pub fn parse_render(text: &str) -> Result<RenderSettings, String> {
    let mut de = ron::Deserializer::from_str(text).map_err(|e| format!("render: {e}"))?;
    let s: RenderSettings = serde_path_to_error::deserialize(&mut de).map_err(|e| {
        let path = e.path().to_string();
        if path == "." { format!("render: {}", e.inner()) } else { format!("render.{path}: {}", e.inner()) }
    })?;
    check(&s)?;
    Ok(s)
}

fn check(s: &RenderSettings) -> Result<(), String> {
    let steps = &s.view.zoom_steps;
    if steps.is_empty() {
        return Err("render.view.zoom_steps: empty".into());
    }
    if steps.iter().any(|v| !(v.is_finite() && *v > 0.0)) {
        return Err("render.view.zoom_steps: every step must be a positive number".into());
    }
    if steps.windows(2).any(|w| w[0] >= w[1]) {
        return Err("render.view.zoom_steps: steps must be strictly ascending".into());
    }
    if !steps.contains(&s.view.texel_px) {
        return Err(format!("render.view.texel_px: {} is not in zoom_steps", s.view.texel_px));
    }
    let unit = |name: &str, v: f32| -> Result<(), String> {
        if (0.0..=1.0).contains(&v) { Ok(()) } else { Err(format!("render.{name}: {v} is outside 0 to 1")) }
    };
    unit("colours.lower_dim", s.colours.lower_dim)?;
    unit("colours.weed_alpha", s.colours.weed_alpha)?;
    unit("colours.layer_min_alpha", s.colours.layer_min_alpha)?;
    unit("colours.layer_step", s.colours.layer_step)?;
    unit("overlay.alpha", s.overlay.alpha)?;
    if s.overlay.hz <= 0.0 || s.ui.text_hz <= 0.0 || s.ui.perf_every_s <= 0.0 {
        return Err("render: hz and rates must be positive".into());
    }
    Ok(())
}
