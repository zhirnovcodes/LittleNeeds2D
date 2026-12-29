//! What the page shows: the numbers, and the chosen creature (stats, health step, action icons, needs).
//! The icon names are the keys of the icon table in ui/ui.js.

use actions::{ids, ActionChain, Gait, Sub};
use ln_core::{ActionId, LayerGroup, Rgba8};
use maps::WorldSize;
use needs::{stat_weight, Advertiser, Advertisers, NeedCurves};
use serde::Serialize;
use sim::metrics::ACTION_NAMES;
use stats::{Sex, StatKind, Stats};

/// The six stats shown as bars; Health is an icon.
pub const BARS: [StatKind; 6] =
    [StatKind::Satiety, StatKind::Energy, StatKind::Safety, StatKind::Comfort, StatKind::Social, StatKind::Toilet];

/// The most action icons shown.
pub const CHAIN_ICONS: usize = 4;

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct NeedRow {
    pub name: &'static str,
    /// Urgency in percent.
    pub urgency: u32,
    /// The colour it looks for; none for Sleep and Toilet.
    pub color: Option<String>,
    /// "low" or "high" (the layer pair) with a colour, else the action's own icon.
    pub icon: &'static str,
}

#[derive(Serialize, Debug, Clone)]
pub struct CreatureState {
    pub id: String,
    /// The creature type its picture comes from, if any.
    pub kind: Option<String>,
    pub title: String,
    pub color: String,
    pub male: bool,
    pub age: u32,
    pub health: usize,
    pub pregnant: bool,
    pub stats: [u32; 6],
    pub chain: Vec<&'static str>,
    pub needs: Vec<NeedRow>,
}

#[derive(Serialize, Debug, Clone)]
pub struct UiState {
    pub fps: u32,
    pub systems: Vec<(&'static str, f32)>,
    /// Visible sprites, live sprite materials, and materials created this frame.
    pub sprites: u32,
    pub materials: u32,
    pub new_materials: u32,
    pub paused: bool,
    pub speed: f64,
    pub time: u64,
    pub population: usize,
    pub births: u64,
    pub deaths: u64,
    /// A bacteria infection lives now: "slow" (started by a high map time) or "crowd" (by the population). None: none.
    pub infection: Option<&'static str>,
    pub layer: f32,
    pub world: (u32, u32),
    pub zoom: (f32, f32),
    pub creature: Option<CreatureState>,
    /// A message for the user (an Open file error), sent once.
    pub notice: Option<String>,
}

pub fn world(ws: WorldSize) -> (u32, u32) {
    (ws.w, ws.h)
}

/// Health step: 0 great (75 to 100), 1 middle (50), 2 not good (25), 3 almost dead.
pub fn health_step(v: f32) -> usize {
    if v >= 75.0 {
        0
    } else if v >= 50.0 {
        1
    } else if v >= 25.0 {
        2
    } else {
        3
    }
}

pub fn is_male(s: Sex) -> bool {
    matches!(s, Sex::Male)
}

pub fn hex(c: Rgba8) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn sub_icon(s: &Sub) -> &'static str {
    match s {
        Sub::MoveTo { gait: Gait::Walk, .. } => "walk",
        Sub::MoveTo { gait: Gait::Run, .. } => "run",
        Sub::PathTo { .. } => "path",
        Sub::Bite { attack: true, .. } => "attack",
        Sub::Bite { attack: false, .. } => "eat",
        Sub::Sleep { .. } => "sleep",
        Sub::Intercourse { .. } => "mate",
        Sub::DropPoop { .. } => "toilet",
        Sub::Idle { .. } => "idle",
    }
}

fn action_icon(a: ActionId) -> &'static str {
    match a {
        ActionId::WANDER => "walk",
        ids::EAT => "eat",
        ids::ATTACK => "attack",
        ids::FLEE => "run",
        ids::REST | ids::SLEEP => "sleep",
        ids::SOCIALIZE => "mate",
        ids::TOILET => "toilet",
        _ => "idle",
    }
}

/// The steps left of the running action (the first one is what it does now), then the queued actions.
pub fn chain_icons(c: &ActionChain) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    if let Some(r) = &c.current {
        v.extend(r.steps.iter().skip(r.cursor as usize).map(sub_icon));
    }
    v.extend(c.queue.iter().map(|o| action_icon(o.action)));
    if v.is_empty() {
        v.push("idle");
    }
    v.truncate(CHAIN_ICONS);
    v
}

/// A colour inside the range an advertiser looks for. A range over most hues (snail, crayfish: anything dark) is brown.
fn look_color(a: &Advertiser) -> Option<(String, LayerGroup)> {
    let l = a.look_for.as_ref()?;
    let v = (l.color.val_min as f32 + l.color.val_max as f32) / 2.0;
    let rgb = match l.color.hue {
        Some(h) if (h.max as i32 - h.min as i32).unsigned_abs() < 1000 => {
            // A span that passes red (min > max) has its middle on the other side.
            let (lo, hi) = (h.min as f32, if h.max < h.min { h.max as f32 + 1536.0 } else { h.max as f32 });
            let x = ((lo + hi) / 2.0 / 256.0) % 6.0;
            let part = |n: f32| {
                let k = (n + x) % 6.0;
                v * (1.0 - 0.75 * k.min(4.0 - k).clamp(0.0, 1.0))
            };
            [part(5.0), part(3.0), part(1.0)]
        }
        Some(_) => [74.0, 64.0, 56.0],
        None => [v, v, v],
    };
    let [r, g, b] = rgb.map(|c| c.round().clamp(0.0, 255.0) as u8);
    Some((hex(Rgba8::rgb(r, g, b)), l.group))
}

/// One row per advertiser, the most urgent first. Urgency is needs' own stat weight, without colour and distance.
pub fn need_rows(ads: &Advertisers, s: &Stats, c: &NeedCurves) -> Vec<NeedRow> {
    let mut v: Vec<NeedRow> = ads
        .0
        .iter()
        .map(|a| {
            let look = look_color(a);
            NeedRow {
                name: ACTION_NAMES.get(a.action.0 as usize).copied().unwrap_or("?"),
                urgency: (stat_weight(a, s, c) * 100.0).round().clamp(0.0, 100.0) as u32,
                icon: match &look {
                    Some((_, LayerGroup::Lower)) => "low",
                    Some((_, LayerGroup::Higher)) => "high",
                    None => action_icon(a.action),
                },
                color: look.map(|l| l.0),
            }
        })
        .collect();
    v.sort_by(|a, b| b.urgency.cmp(&a.urgency));
    v
}
