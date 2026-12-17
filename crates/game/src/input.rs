//! Where the pond comes from (spec 5): sessionStorage (after Load… or Restart), else the embedded default.
//! A reload writes the input to sessionStorage and reloads the page. Browser only.

use sim::input::{parse_input, species_for, Input, FORMAT, VERSION};

pub const EMBEDDED_INPUT: &str = include_str!("../assets/pond.input.json");

/// Shown in the top bar.
#[derive(Clone, Debug, PartialEq, Eq, bevy::prelude::Resource)]
pub enum InputSource {
    Embedded,
    Browser(String),
}

impl InputSource {
    pub fn label(&self) -> String {
        match self {
            InputSource::Embedded => "embedded pond".into(),
            InputSource::Browser(n) => n.clone(),
        }
    }
}

/// The current input, as loaded. Restart reloads it; a new seed clears god_seed first.
#[derive(bevy::prelude::Resource, Clone)]
pub struct CurrentInput {
    pub input: Input,
    pub source: InputSource,
}

/// Parses input text (input.json) with sim's parser. Errors are sim's text.
pub fn load_text(text: &str) -> Result<Input, String> {
    parse_input(text).map_err(|e| e.0)
}

/// Writes the input as input.json (format, version, scenario and inlined species), the same shape sim writes.
pub fn input_text(input: &Input) -> Result<String, String> {
    let species = species_for(input).map_err(|e| e.0)?;
    let doc = serde_json::json!({ "format": FORMAT, "version": VERSION, "scenario": input.scenario, "species": species });
    serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
}

/// Browser reload: sessionStorage gets the input, the render settings and the name, then the page reloads.
#[cfg(target_arch = "wasm32")]
pub fn reload_browser(input_text: &str, render_text: &str, name: &str) -> Result<(), String> {
    let storage = web_sys::window()
        .ok_or("no window")?
        .session_storage()
        .map_err(js_err)?
        .ok_or("no sessionStorage")?;
    storage.set_item("ln.input", input_text).map_err(js_err)?;
    storage.set_item("ln.render", render_text).map_err(js_err)?;
    storage.set_item("ln.input_name", name).map_err(js_err)?;
    web_sys::window().ok_or("no window")?.location().reload().map_err(js_err)?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn js_err(e: wasm_bindgen::JsValue) -> String {
    format!("{e:?}")
}

/// Reads a session value (browser only).
#[cfg(target_arch = "wasm32")]
pub fn session_get(key: &str) -> Option<String> {
    let w = web_sys::window()?;
    let s = w.session_storage().ok()??;
    s.get_item(key).ok().flatten()
}

/// Browser start: sessionStorage["ln.input"] if set, else the embedded default.
#[cfg(target_arch = "wasm32")]
pub fn startup_browser() -> Result<(Input, InputSource), String> {
    match session_get("ln.input") {
        Some(text) => {
            let name = session_get("ln.input_name").unwrap_or_else(|| "picked file".into());
            Ok((load_text(&text)?, InputSource::Browser(name)))
        }
        None => Ok((load_text(EMBEDDED_INPUT)?, InputSource::Embedded)),
    }
}

/// Writes a session value (browser only).
#[cfg(target_arch = "wasm32")]
pub fn session_set(key: &str, value: &str) {
    if let Some(s) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
        let _ = s.set_item(key, value);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn session_set(_key: &str, _value: &str) {}
