//! A hidden browser tab draws nothing, so the maps drop to their cheapest LOD there and return to the user's setting
//! when the tab shows again.
//!
//! LOD is always on; "low LOD" is the coarsest valid setting. The only knob that coarsens the maps without changing the
//! textures' size is `LodSettings::min_shift` (0..=3: every zone at least that many levels coarser). At 3 the viewport
//! zone is level 0, the map itself, which is the cheapest set (a quarter of the texels of each finer level). So the low
//! preset is `min_shift = 3` and everything else as the user has it.

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use lod::LodSettings;

/// The coarsest shift: every zone on level 0.
pub const LOW_MIN_SHIFT: u8 = 3;

/// Set by the page's visibilitychange event (browser), read every frame.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// The settings used while the tab is hidden: the same, with min_shift at its coarsest.
pub fn low_lod(base: &LodSettings) -> LodSettings {
    LodSettings { min_shift: LOW_MIN_SHIFT, ..base.clone() }
}

/// One step of the switch. `current` is the min_shift now in use, `saved` the user's value held while hidden.
/// Returns the min_shift to use and the new `saved`. Hidden: remembers the user's value once and uses the low one.
/// Visible: gives the remembered value back.
pub fn step_min_shift(hidden: bool, current: u8, saved: Option<u8>) -> (u8, Option<u8>) {
    match (hidden, saved) {
        (true, None) => (LOW_MIN_SHIFT, Some(current)),
        (true, Some(s)) => (LOW_MIN_SHIFT, Some(s)),
        (false, Some(s)) => (s, None),
        (false, None) => (current, None),
    }
}

/// Update: applies the tab's visibility to the LOD settings (only writes them when the value changes, because a change
/// rebuilds the LOD state).
pub fn apply_hidden_lod(mut settings: ResMut<LodSettings>, mut saved: Local<Option<u8>>) {
    let (now, keep) = step_min_shift(HIDDEN.load(Ordering::Relaxed), settings.min_shift, *saved);
    *saved = keep;
    if settings.min_shift != now {
        settings.min_shift = now;
    }
}

/// Startup: follows the page's visibilitychange event. Browser only.
#[cfg(target_arch = "wasm32")]
pub fn watch_page() {
    use wasm_bindgen::prelude::*;
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    HIDDEN.store(doc.hidden(), Ordering::Relaxed);
    let d = doc.clone();
    let cb = Closure::<dyn FnMut()>::new(move || HIDDEN.store(d.hidden(), Ordering::Relaxed));
    let _ = doc.add_event_listener_with_callback("visibilitychange", cb.as_ref().unchecked_ref());
    cb.forget();
}

#[cfg(not(target_arch = "wasm32"))]
pub fn watch_page() {}
