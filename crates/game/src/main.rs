//! The game, browser only: built and served with trunk (`cd crates/game; trunk serve --release`).
//! The input comes from sessionStorage (after Load… or Restart), else the embedded default.

#[cfg(target_arch = "wasm32")]
fn main() {
    use game::{app, input, render_cfg};
    let (input, source) = input::startup_browser().unwrap_or_else(|e| panic!("{e}"));
    let render = match input::session_get("ln.render") {
        Some(t) => render_cfg::parse_render(&t).unwrap_or_else(|e| panic!("{e}")),
        None => render_cfg::parse_render(render_cfg::EMBEDDED).unwrap_or_else(|e| panic!("{e}")),
    };
    let mut game = app::build_game_app(&input, source, render).unwrap_or_else(|e| panic!("{e}"));
    game.run();
}

/// There is no desktop build. This stub only lets `cargo test -p game` compile the crate natively.
#[cfg(not(target_arch = "wasm32"))]
fn main() {}
