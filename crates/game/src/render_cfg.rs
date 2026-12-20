//! Render settings (spec 5a): one game-only RON file, never sim's input.json. Missing keys take their defaults,
//! an unknown key fails with its path (serde_path_to_error).

use bevy::prelude::Resource;
use serde::{Deserialize, Serialize};

pub const EMBEDDED: &str = include_str!("../assets/render.ron");

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewCfg {
    /// The zoom at the start, in screen px per cell.
    pub texel_px: f32,
    pub zoom_min: f32,
    pub zoom_max: f32,
    /// Find zooms in to at least this.
    pub find_px: f32,
    /// How fast the camera slides to its target: the rate of an exponential, per second.
    pub smooth: f32,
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiCfg {
    pub text_hz: f32,
    /// Seconds between two paintings of the corner map.
    pub map_every_s: f32,
    pub perf_every_s: f32,
}

#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RenderSettings {
    pub view: ViewCfg,
    pub colours: ColourCfg,
    pub ui: UiCfg,
}

impl Default for ViewCfg {
    fn default() -> Self {
        Self { texel_px: 4.0, zoom_min: 0.1, zoom_max: 16.0, find_px: 6.0, smooth: 10.0 }
    }
}

impl Default for ColourCfg {
    fn default() -> Self {
        Self { water: (19, 10, 77), lower_dim: 0.6, weed_alpha: 0.75, select_ring: (255, 255, 255), layer_cover: (19, 10, 77), layer_min_alpha: 0.0 }
    }
}

impl Default for UiCfg {
    fn default() -> Self {
        Self { text_hz: 4.0, map_every_s: 1.0, perf_every_s: 5.0 }
    }
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self { view: ViewCfg::default(), colours: ColourCfg::default(), ui: UiCfg::default() }
    }
}

/// Parses and checks a render file. Checks: the zoom range is positive and holds texel_px, and the 0 to 1 values are in
/// range.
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
    let v = &s.view;
    if !(v.zoom_min > 0.0 && v.zoom_min < v.zoom_max && v.zoom_max.is_finite()) {
        return Err("render.view: zoom_min must be above 0 and below zoom_max".into());
    }
    if !(v.zoom_min..=v.zoom_max).contains(&v.texel_px) {
        return Err(format!("render.view.texel_px: {} is outside zoom_min to zoom_max", v.texel_px));
    }
    let unit = |name: &str, v: f32| -> Result<(), String> {
        if (0.0..=1.0).contains(&v) { Ok(()) } else { Err(format!("render.{name}: {v} is outside 0 to 1")) }
    };
    unit("colours.lower_dim", s.colours.lower_dim)?;
    unit("colours.weed_alpha", s.colours.weed_alpha)?;
    unit("colours.layer_min_alpha", s.colours.layer_min_alpha)?;
    if v.smooth <= 0.0 || s.ui.map_every_s <= 0.0 || s.ui.text_hz <= 0.0 || s.ui.perf_every_s <= 0.0 {
        return Err("render: rates and times must be positive".into());
    }
    Ok(())
}
