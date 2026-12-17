//! The log panel: the last lines from the Died, Born and SpeciesBorn messages, plus load errors.

use std::collections::VecDeque;

use bevy::prelude::*;
use dna::{Born, SpeciesBorn, SpeciesRegistry};
use stats::Died;

use crate::render_cfg::RenderSettings;
use crate::ui::panel::Selected;

#[derive(Resource, Default)]
pub struct GameLog {
    pub lines: VecDeque<String>,
}

impl GameLog {
    /// Keeps the last `cap` lines.
    pub fn push(&mut self, cap: usize, line: String) {
        self.lines.push_back(line);
        while self.lines.len() > cap.max(1) {
            self.lines.pop_front();
        }
    }
}

#[derive(Component)]
pub struct LogText;

pub fn spawn(mut cmd: Commands) {
    let root = cmd
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(8.0),
            bottom: Val::Px(8.0),
            width: Val::Px(420.0),
            padding: UiRect::all(Val::Px(6.0)),
            ..default()
        })
        .insert(BackgroundColor(Color::srgba(0.03, 0.08, 0.08, 0.7)))
        .id();
    let text = cmd
        .spawn((Text::new(""), TextFont { font_size: bevy::text::FontSize::Px(13.0), ..default() }, TextColor(Color::srgb(0.8, 0.88, 0.86)), LogText))
        .id();
    cmd.entity(root).add_child(text);
}

/// Pushes the sim's events into the log. A death of the selected creature clears the selection.
pub fn log_system(
    mut died: MessageReader<Died>,
    mut born: MessageReader<Born>,
    mut species_born: MessageReader<SpeciesBorn>,
    registry: Res<SpeciesRegistry>,
    settings: Res<RenderSettings>,
    mut selected: ResMut<Selected>,
    mut log: ResMut<GameLog>,
) {
    let cap = settings.ui.log_lines;
    for d in died.read() {
        if selected.0 == Some(d.entity) {
            selected.0 = None;
            log.push(cap, "the selected creature died".into());
        }
        log.push(cap, format!("death at ({:.1}, {:.1}) m: {:?}", d.pos.x, d.pos.y, d.cause));
    }
    for b in born.read() {
        log.push(cap, format!("birth at ({:.1}, {:.1}) m", b.pos.x, b.pos.y));
    }
    for s in species_born.read() {
        let name = registry.get(s.species).map(|i| i.name.clone()).unwrap_or_else(|| "?".into());
        log.push(cap, format!("new species: {name}"));
    }
}

/// Rewrites the log text when a line was added.
pub fn update_log_text(log: Res<GameLog>, mut q: Query<&mut Text, With<LogText>>) {
    if !log.is_changed() {
        return;
    }
    let s = log.lines.iter().cloned().collect::<Vec<_>>().join("\n");
    for mut t in &mut q {
        t.0 = s.clone();
    }
}
