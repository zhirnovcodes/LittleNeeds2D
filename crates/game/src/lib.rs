//! game: the pond in a window. Bevy 0.20 on top of sim; see Documents/crates/game.html.
//!
//! The pure functions (world/screen, clamp, zoom, tint, paint, lerp, render parsing) need no window and are used by
//! the tests. The app builders are in `app`: `build_game_app` (windowed) and `build_headless` (no window, no render).

pub mod app;
pub mod atlas;
pub mod control;
pub mod input;
pub mod perf;
pub mod render_cfg;
pub mod shapes;
pub mod sprites;
pub mod statics;
pub mod ui;
pub mod view;
pub mod visibility;
