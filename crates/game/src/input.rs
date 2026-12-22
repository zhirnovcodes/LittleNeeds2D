//! Where the pond comes from (spec 5): sessionStorage (after Restart or New Run), else the embedded default.
//! A reload writes the input to sessionStorage and reloads the page. Browser only. The stored input is tagged with the
//! embedded one it came from (embedded_tag): after a build with another default, the stored copy is dropped.

use sim::input::{parse_input, species_for, Input, FORMAT, VERSION};

pub const EMBEDDED_INPUT: &str = include_str!("../assets/pond.input.json");

/// A tag of the embedded input: FNV-1a of its text, as hex. Stored next to a saved input, so a build whose default
/// input changed starts from the new default instead of an old saved copy.
pub fn embedded_tag() -> String {
    let h = EMBEDDED_INPUT.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    format!("{h:016x}")
}

/// The current input, as loaded. Restart reloads it; a new seed clears god_seed first.
#[derive(bevy::prelude::Resource, Clone)]
pub struct CurrentInput {
    pub input: Input,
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

/// Checks the text of a chosen settings file the way a start does: parse, prepare, validate, and its species. The
/// error is text for the user; nothing panics.
pub fn check_text(text: &str) -> Result<Input, String> {
    let input = load_text(text)?;
    let s = input.scenario.prepare();
    s.validate().map_err(|e| e.0)?;
    species_for(&input).map_err(|e| e.0)?;
    Ok(input)
}

/// Menu > Open file: a chosen settings file replaces the game's input and the world restarts with it. An error comes
/// back as text and leaves the game as it is.
pub fn open_text(text: &str) -> Result<(), String> {
    let input = check_text(text)?;
    reload_browser(&input_text(&input)?)
}

/// Restart (None: the same seed) or New Run (a new seed): the input goes to sessionStorage, then the page reloads.
pub fn restart(current: &CurrentInput, new_seed: Option<u64>) -> Result<(), String> {
    let mut input = current.input.clone();
    if new_seed.is_some() {
        input.scenario.god_seed = new_seed;
    }
    reload_browser(&input_text(&input)?)
}

#[cfg(target_arch = "wasm32")]
fn reload_browser(text: &str) -> Result<(), String> {
    let w = web_sys::window().ok_or("no window")?;
    let storage = w.session_storage().map_err(js_err)?.ok_or("no sessionStorage")?;
    storage.set_item("ln.input", text).map_err(js_err)?;
    storage.set_item("ln.input.base", &embedded_tag()).map_err(js_err)?;
    w.location().reload().map_err(js_err)
}

#[cfg(not(target_arch = "wasm32"))]
fn reload_browser(_text: &str) -> Result<(), String> {
    Err("restart works only in the browser".into())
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

/// Browser start: sessionStorage["ln.input"] if set, readable and saved from this build's embedded input (its tag),
/// else the embedded default.
#[cfg(target_arch = "wasm32")]
pub fn startup_browser() -> Result<Input, String> {
    let same_base = session_get("ln.input.base").is_some_and(|t| t == embedded_tag());
    if let Some(text) = session_get("ln.input").filter(|_| same_base) {
        match load_text(&text) {
            Ok(i) => return Ok(i),
            Err(e) => crate::perf::emit(&serde_json::json!({ "stored_input": e }).to_string()),
        }
    }
    load_text(EMBEDDED_INPUT)
}
