//! The creature panel: click to select (a left press and release with no drag, nearest Stats entity within 1 m),
//! the text, and the 7 stat bars. A selected creature that dies is cleared by the log system.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use dna::{Age, Species, SpeciesRegistry};
use ln_core::{Transform2, Vec2};
use maps::WorldSize;
use stats::{Bio, Sex, StatKind, Stats};
use actions::ActionChain;
use pathfinding::Path;
use sim::lifecycle::{Generation, Lifespan};
use sim::metrics::ACTION_NAMES;

use bevy_time::Real;

use crate::render_cfg::RenderSettings;
use crate::view::{cursor_to_units, screen_to_world, Drag, View};

/// The selected creature (a sim entity with Stats), if any.
#[derive(Resource, Default, Debug, Clone, Copy)]
pub struct Selected(pub Option<Entity>);

/// The panel's text.
#[derive(Component)]
pub struct PanelText;

/// One stat bar's fill; its width is the stat's value in percent.
#[derive(Component, Clone, Copy)]
pub struct StatBar(pub usize);

const STAT_NAMES: [&str; 7] = ["satiety", "energy", "safety", "health", "comfort", "social", "toilet"];

pub fn spawn(mut cmd: Commands) {
    let root = cmd
        .spawn(Node {
            position_type: PositionType::Absolute,
            right: Val::Px(8.0),
            top: Val::Px(90.0),
            width: Val::Px(300.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            padding: UiRect::all(Val::Px(8.0)),
            ..default()
        })
        .insert(BackgroundColor(Color::srgba(0.03, 0.08, 0.08, 0.85)))
        .id();
    let text = cmd
        .spawn((Text::new("Click a creature"), TextFont { font_size: bevy::text::FontSize::Px(14.0), ..default() }, TextColor(Color::srgb(0.9, 0.95, 0.94)), PanelText))
        .id();
    let mut kids = vec![text];
    for (i, name) in STAT_NAMES.iter().enumerate() {
        let row = cmd.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(6.0), align_items: AlignItems::Center, ..default() }).id();
        let label = cmd.spawn((Text::new(*name), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }, TextColor(Color::srgb(0.7, 0.8, 0.78)))).id();
        let track = cmd
            .spawn((Node { width: Val::Px(160.0), height: Val::Px(8.0), ..default() }, BackgroundColor(Color::srgb(0.1, 0.18, 0.18))))
            .id();
        let fill = cmd
            .spawn((Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(Color::srgb(0.35, 0.8, 0.55)), StatBar(i)))
            .id();
        cmd.entity(track).add_child(fill);
        cmd.entity(row).add_children(&[label, track]);
        kids.push(row);
    }
    cmd.entity(root).add_children(&kids);
}

/// Left press and release without a drag: the nearest creature within 1 m of the click is selected.
pub fn click_select(
    mut drag: ResMut<Drag>,
    windows: Query<&Window, With<PrimaryWindow>>,
    view: Res<View>,
    ws: Res<WorldSize>,
    bodies: Query<(Entity, &Transform2), With<Stats>>,
    mut selected: ResMut<Selected>,
) {
    let Some(c) = drag.click.take() else { return };
    let Ok(win) = windows.single() else { return };
    let win_px = Vec2::new(win.width(), win.height());
    let m = screen_to_world(cursor_to_units(&view, win_px, c), *ws);
    let mut best: Option<(Entity, f32)> = None;
    for (e, t) in &bodies {
        let d = t.pos.distance(m);
        if d <= 1.0 && best.map(|b| d < b.1).unwrap_or(true) {
            best = Some((e, d));
        }
    }
    selected.0 = best.map(|b| b.0);
}

fn sex_name(s: Sex) -> &'static str {
    match s {
        Sex::Male => "male",
        Sex::Female => "female",
    }
}

/// The panel text at about 4 Hz (and the bars with it).
#[allow(clippy::too_many_arguments)]
pub fn update_panel(
    time: Res<Time<Real>>,
    mut acc: Local<f32>,
    selected: Res<Selected>,
    tick: Res<ln_core::SimTick>,
    settings: Res<RenderSettings>,
    registry: Res<SpeciesRegistry>,
    creatures: Query<(&Species, &Sex, &Age, &Stats, &Bio, &ActionChain, Option<&Path>, Option<&Lifespan>, Option<&Generation>)>,
    mut text: Query<&mut Text, With<PanelText>>,
    mut bars: Query<(&StatBar, &mut Node)>,
) {
    *acc += time.delta_secs();
    if *acc < 1.0 / settings.ui.text_hz.max(0.1) && !selected.is_changed() {
        return;
    }
    *acc = 0.0;
    let Some(e) = selected.0 else {
        for mut t in &mut text {
            t.0 = "Click a creature".into();
        }
        return;
    };
    let Ok((species, sex, age, stats, bio, chain, path, life, generation)) = creatures.get(e) else {
        for mut t in &mut text {
            t.0 = "The creature is gone.".into();
        }
        return;
    };
    let species_name = registry.get(species.0).map(|i| i.name.clone()).unwrap_or_default();
    let action = match chain.current.as_ref() {
        Some(r) => {
            let name = ACTION_NAMES.get(r.order.action.0 as usize).copied().unwrap_or("?");
            let step = r.steps.get(r.cursor as usize).map(|s| format!("{s:?}")).unwrap_or_default();
            format!("{name}, step {}/{} {step}", r.cursor as usize + 1, r.steps.len())
        }
        None => "idle".into(),
    };
    let last = chain.last.map(|(a, o)| format!("{} {:?}", ACTION_NAMES.get(a.0 as usize).copied().unwrap_or("?"), o)).unwrap_or_else(|| "none".into());
    let path_s = path.map(|p| format!("{:?}, {} nodes", p.status, p.nodes.len())).unwrap_or_else(|| "none".into());
    let life_s = life
        .map(|l| format!("in pond since tick {}{}", l.start_tick, if l.founder { ", founder" } else { "" }))
        .unwrap_or_default();
    let gen_s = generation.map(|g| g.0.to_string()).unwrap_or_else(|| "?".into());
    let mut s = format!(
        "{species_name}, {}\nage {:.0} s   generation {gen_s}\n{life_s}\n",
        sex_name(*sex),
        age.0
    );
    for (i, k) in [
        StatKind::Satiety,
        StatKind::Energy,
        StatKind::Safety,
        StatKind::Health,
        StatKind::Comfort,
        StatKind::Social,
        StatKind::Toilet,
    ]
    .iter()
    .enumerate()
    {
        s.push_str(&format!("{:<8} {:>5.1}\n", STAT_NAMES[i], stats.get(*k)));
    }
    s.push_str(&format!(
        "\nbio: speed {:.2} m/s, metabolism {:.2}, recovery {:.2}\naction: {action}\nqueue: {}\nlast: {last}\npath: {path_s}\n(tick {})",
        bio.max_speed,
        bio.metabolism,
        bio.recovery,
        chain.queue.len(),
        tick.0
    ));
    for mut t in &mut text {
        t.0 = s.clone();
    }
    for (bar, mut node) in &mut bars {
        let v = stats.0.get(bar.0).copied().unwrap_or(0.0).clamp(0.0, 100.0);
        node.width = Val::Percent(v);
    }
}
