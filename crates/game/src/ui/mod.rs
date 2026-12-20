//! The page UI. The elements are HTML in ui/ui.css and ui/ui.js (the game is browser only); these modules are the
//! Rust side: `bridge` reads the page's commands and sends it the state, `panel` builds the state, `select` draws the
//! frame around the chosen creature, `minimap` paints the corner map.

pub mod bridge;
pub mod minimap;
pub mod panel;
pub mod select;
