//! Reproduction. A fertile female takes the newest sample under her footprint (blind to species and to who else is
//! there), a single claim step gives each sample to one female, then the match decides: pass = mix into a fetus
//! (ChildOf the mother, Age -gestation); fail = the sample is dropped and the female waits a quarter cooldown.
//! The birth step builds the child as an adult at age 0 and the fetus's Dna moves to the child.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::{ChildOf, Children};
use bevy_ecs::message::{Message, MessageWriter};
use bevy_ecs::prelude::{Commands, Local, Query, Res, ResMut, With, Without};
use bevy_math::Vec2;
use bevy_platform::time::Instant;
use bevy_utils::Parallel;
use ln_core::{in_slice, SimRng, SimTick, Transform2};
use maps::grid::{footprint, WorldSize};
use maps::collision_of;
use stats::{Dead, Sex};

use crate::aging::Age;
use crate::build::build_parts;
use crate::chain::{signature, ChainKind, Dna};
use crate::genes::{AgingGene, FemaleGene, Gene};
use crate::mix::{match_score, mix};
use crate::plugin::{DnaConfig, DnaMetrics};
use crate::species::{SpeciesBorn, SpeciesRegistry};
use crate::world::DnaMap;

/// Females: ready to take again when ready_in <= 0.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Fertile {
    pub ready_in: f32,
}

/// A fetus: a child-in-waiting, a child of its mother until birth. Sparse so adding and removing it doesn't move
/// the creature between tables.
#[derive(Component)]
#[component(storage = "SparseSet")]
pub struct Fetus;

/// On the mother while she carries a fetus.
#[derive(Component)]
#[component(storage = "SparseSet")]
pub struct Pregnant {
    pub fetus: Entity,
}

/// Sent by the birth step: the child exists at pos.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct Born {
    pub mother: Entity,
    pub child: Entity,
    pub pos: Vec2,
}

/// The Dna child of a creature (a fetus's Dna is not its mother's: it is skipped).
pub fn dna_of(parent: Entity, children: &Query<&Children>, dnas: &Query<&Dna, Without<Fetus>>) -> Option<Dna> {
    let kids = children.get(parent).ok()?;
    kids.iter().find_map(|c| dnas.get(*c).ok()).cloned()
}

/// The female's reproduction system. Candidates are found in parallel (her footprint, the newest sample under it);
/// one thread shuffles them, claims each sample for one female, matches and conceives.
pub fn take_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    ws: Res<WorldSize>,
    cfg: Res<DnaConfig>,
    mut map: ResMut<DnaMap>,
    mut reg: ResMut<SpeciesRegistry>,
    mut metrics: ResMut<DnaMetrics>,
    mut born: MessageWriter<SpeciesBorn>,
    mut rng_state: Local<Option<SimRng>>,
    mut cands: Local<Parallel<Vec<(Entity, u32)>>>,
    children: Query<&Children>,
    dnas: Query<&Dna, Without<Fetus>>,
    females: Query<(Entity, &Transform2, &Fertile), (Without<Pregnant>, Without<Dead>)>,
) {
    let t0 = Instant::now();
    let (ws, k, now) = (*ws, cfg.take_every_ticks.max(1), tick.0);
    {
        let map_ref: &DnaMap = &map;
        let cands_ref = &*cands;
        females.par_iter().for_each(|(e, t, f)| {
            if f.ready_in > 0.0 || !in_slice(e.index_u32(), k, now) {
                return;
            }
            let fp = footprint(t.pos, t.size, ws);
            if let Some(idx) = map_ref.newest_under(collision_of(t.layer.group()), fp) {
                cands_ref.scope(|v| v.push((e, idx)));
            }
        });
    }
    let mut list: Vec<(Entity, u32)> = Vec::new();
    for buf in cands.iter_mut() {
        list.extend(buf.drain(..));
    }
    if list.is_empty() {
        metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
        return;
    }

    // Single thread: shuffle, then claim. A sample goes to one female; a female takes one sample.
    let rng = rng_state.get_or_insert_with(|| SimRng::from_seed(0xD9A_5EED ^ now));
    for i in (1..list.len()).rev() {
        let j = rng.range_u32(0, i as u32 + 1) as usize;
        list.swap(i, j);
    }
    let mut claimed: Vec<Entity> = Vec::new();
    for (female, idx) in list {
        if claimed.contains(&female) {
            continue;
        }
        let Some(sample) = map.remove(idx) else { continue };
        claimed.push(female);
        metrics.takes += 1;
        let Some(mother) = dna_of(female, &children, &dnas) else { continue };
        let score = match_score(&mother, &sample.dna);
        metrics.match_sum += score;
        let genetics = crate::mix::genetics_of(&mother);
        let cooldown = FemaleGene::from_mat(&mother.mat(ChainKind::Female, 0)).cooldown;
        if score < genetics.match_min {
            metrics.rejected += 1;
            commands.entity(female).insert(Fertile { ready_in: cooldown / 4.0 });
            continue;
        }
        let (child, sex, created) = mix(&mother, &sample.dna, rng, &mut reg);
        let gestation = AgingGene::from_mat(&mother.mat(ChainKind::Aging, 0)).gestation;
        let fetus = commands.spawn((Fetus, Age(-gestation), ChildOf(female), child.clone(), sex)).id();
        commands.entity(female).insert(Pregnant { fetus });
        metrics.conceptions += 1;
        if created {
            metrics.new_species += 1;
            born.write(SpeciesBorn {
                species: child.species,
                parents: (mother.species, sample.dna.species),
                signature: signature(&child),
                mother: female,
            });
        }
    }
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Single thread: a fetus at age 0 or more becomes a child at the mother's position. The child gets the DNA's
/// components; the fetus entity becomes the child's Dna (ChildOf the child, Fetus, Age and Sex removed). The
/// mother loses Pregnant and gets her cooldown.
pub fn birth_system(
    mut commands: Commands,
    mut metrics: ResMut<DnaMetrics>,
    mut born: MessageWriter<Born>,
    fetuses: Query<(Entity, &Age, &Dna, &Sex, &ChildOf), With<Fetus>>,
    bodies: Query<&Transform2>,
    children: Query<&Children>,
    dnas: Query<&Dna, Without<Fetus>>,
) {
    let t0 = Instant::now();
    for (fetus, age, dna, sex, child_of) in &fetuses {
        if age.0 < 0.0 {
            continue;
        }
        let mother = child_of.0;
        let Ok(t) = bodies.get(mother) else { continue };
        let Some(mother_dna) = dna_of(mother, &children, &dnas) else { continue };
        let child = commands.spawn_empty().id();
        build_parts(&mut commands, child, dna, *sex, t.pos, 0.0);
        commands.entity(fetus).remove::<(Fetus, Age, Sex)>().insert(ChildOf(child));
        let cooldown = FemaleGene::from_mat(&mother_dna.mat(ChainKind::Female, 0)).cooldown;
        commands.entity(mother).remove::<Pregnant>().insert(Fertile { ready_in: cooldown });
        born.write(Born { mother, child, pos: t.pos });
        metrics.births += 1;
    }
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}
