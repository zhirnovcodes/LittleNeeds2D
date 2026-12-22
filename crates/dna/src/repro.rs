//! Reproduction. A ready, mature female looks at the samples under her footprint (blind to species and to who else is
//! there). An immature one (age below her maturity) takes nothing.
//! Her own DNA is checked first. Then, in a shuffled order, she tries her candidates newest first, each with a chance
//! equal to its share; the first success is claimed and removed. A claimed sample whose DNA is gone fails the take. A
//! matched sample makes a fetus (ChildOf the mother, Age -gestation); a mismatch drops it and the female waits a quarter
//! cooldown. The birth step builds each due child as an adult at age 0; the fetus entity becomes the child's DNA.

use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::message::{Message, MessageWriter};
use bevy_ecs::prelude::{Commands, Local, Query, Res, ResMut, With, Without};
use bevy_math::Vec2;
use bevy_platform::time::Instant;
use bevy_utils::Parallel;
use ln_core::{in_slice, texel_centre, to_texel, SimRng, SimTick, Transform2, TEXELS_PER_METRE};
use lod::LodState;
use maps::grid::footprint;
use maps::collision_of;
use stats::{Dead, DnaRef, Sex};

use crate::aging::{is_mature, Age, Aging};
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

/// The step that needed a DNA that does not exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnaStep {
    Spray,
    Take,
    Birth,
}

/// Sent for every failed spray, take or birth: the creature it failed for, and the ID that names no DNA (None: the
/// creature has no DnaRef). For logs; nothing in the simulation reads it.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnaMissing {
    pub step: DnaStep,
    pub creature: Entity,
    pub dna: Option<Entity>,
}

/// The DNA of a creature, by its DnaRef. None: the creature has no DnaRef, or no DNA with that ID exists.
pub fn dna_of<'a>(creature: Entity, refs: &Query<&DnaRef>, dnas: &'a Query<&Dna>) -> Option<&'a Dna> {
    let id = refs.get(creature).ok()?.0;
    dnas.get(id).ok()
}

/// The chance roll of a take: true with probability share (1 always, 0 never).
pub fn roll(rng: &mut SimRng, share: f32) -> bool {
    rng.next_f32() < share
}

/// The female's reproduction system. Candidates are found in parallel (her footprint, newest first); one thread
/// shuffles the females, checks each one's DNA, then claims a sample for one female and matches and conceives.
pub fn take_system(
    mut commands: Commands,
    tick: Res<SimTick>,
    st: Res<LodState>,
    cfg: Res<DnaConfig>,
    mut map: ResMut<DnaMap>,
    mut reg: ResMut<SpeciesRegistry>,
    mut metrics: ResMut<DnaMetrics>,
    mut born: MessageWriter<SpeciesBorn>,
    mut missing: MessageWriter<DnaMissing>,
    mut rng_state: Local<Option<SimRng>>,
    mut cands: Local<Parallel<Vec<(Entity, Vec<(u32, f32)>)>>>,
    refs: Query<&DnaRef>,
    dnas: Query<&Dna>,
    females: Query<(Entity, &Transform2, &Fertile, &Age, &Aging), (Without<Pregnant>, Without<Dead>)>,
) {
    let t0 = Instant::now();
    let (k, now) = (cfg.take_every_ticks.max(1), tick.0);
    {
        let map_ref: &DnaMap = &map;
        let st_ref: &LodState = &st;
        let cands_ref = &*cands;
        females.par_iter().for_each(|(e, t, f, age, aging)| {
            if f.ready_in > 0.0 || !is_mature(aging, age.0) || !in_slice(e.index_u32(), k, now) {
                return;
            }
            let fp = footprint(t.pos, t.size, st_ref.world);
            let mut out = Vec::new();
            map_ref.candidates(st_ref, collision_of(t.layer.group()), fp, &mut out);
            if out.is_empty() {
                return;
            }
            out.sort_by_key(|&(i, _)| std::cmp::Reverse(map_ref.sample(i).map_or(0, |s| s.stamp)));
            cands_ref.scope(|v| v.push((e, out)));
        });
    }
    let mut list: Vec<(Entity, Vec<(u32, f32)>)> = Vec::new();
    for buf in cands.iter_mut() {
        list.extend(buf.drain(..));
    }
    if list.is_empty() {
        metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
        return;
    }

    // Single thread: shuffle, then each female in turn. Her DNA first; then her candidates, each a roll with its share.
    let rng = rng_state.get_or_insert_with(|| SimRng::from_seed(0xD9A_5EED ^ now));
    for i in (1..list.len()).rev() {
        let j = rng.range_u32(0, i as u32 + 1) as usize;
        list.swap(i, j);
    }
    for (female, cand) in list {
        let Some(mother) = dna_of(female, &refs, &dnas) else {
            metrics.failed_takes += 1;
            missing.write(DnaMissing { step: DnaStep::Take, creature: female, dna: refs.get(female).ok().map(|r| r.0) });
            continue;
        };
        let (mut got, mut rolled) = (None, false);
        for &(idx, share) in &cand {
            if map.sample(idx).is_none() {
                continue; // claimed earlier this tick
            }
            rolled = true;
            if roll(rng, share) {
                got = map.remove(&st, idx);
                break;
            }
        }
        let Some(sample) = got else {
            metrics.missed_takes += rolled as u64; // not a miss when others claimed every sample first
            continue;
        };
        let Ok(father) = dnas.get(sample.dna) else {
            metrics.failed_takes += 1;
            missing.write(DnaMissing { step: DnaStep::Take, creature: female, dna: Some(sample.dna) });
            continue;
        };
        metrics.takes += 1;
        let score = match_score(mother, father);
        metrics.match_sum += score;
        let genetics = crate::mix::genetics_of(mother);
        let cooldown = FemaleGene::from_mat(&mother.mat(ChainKind::Female, 0)).cooldown;
        if score < genetics.match_min {
            metrics.rejected += 1;
            commands.entity(female).insert(Fertile { ready_in: cooldown / 4.0 });
            continue;
        }
        let (child, sex, created) = mix(mother, father, rng, &mut reg);
        let gestation = AgingGene::from_mat(&mother.mat(ChainKind::Aging, 0)).gestation;
        let fetus = commands.spawn((Fetus, Age(-gestation), ChildOf(female), child.clone(), sex)).id();
        commands.entity(female).insert(Pregnant { fetus });
        metrics.conceptions += 1;
        if created {
            metrics.new_species += 1;
            born.write(SpeciesBorn {
                species: child.species,
                parents: (mother.species, father.species),
                signature: signature(&child),
                mother: female,
            });
        }
    }
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}

/// Where a child is born: the centre of the cell just behind its mother's tail (half her body plus one cell back from
/// her centre, against her facing), kept inside the world. Not on her centre, so the newborn is not pushed out of her.
pub fn birth_pos(mother: &Transform2, ws: maps::WorldSize) -> Vec2 {
    let back = -Vec2::from_angle(mother.rot) * (mother.size * 0.5 + 1.0) / TEXELS_PER_METRE;
    let cell = to_texel(mother.pos + back).clamp(ln_core::IVec2::ZERO, ln_core::IVec2::new(ws.w as i32 - 1, ws.h as i32 - 1));
    texel_centre(cell)
}

/// Single thread: each pregnant mother whose fetus is at age 0 or more becomes a mother of a child in the cell behind
/// her (birth_pos).
/// A fetus with no Dna (or no entity) ends the pregnancy at once. A mother without DNA when the birth is due fails it:
/// the fetus is despawned. Both failures count in failed_births. The child gets the DNA's components, and the fetus
/// entity becomes the child's Dna (its DnaRef). The mother loses Pregnant and gets her cooldown.
pub fn birth_system(
    mut commands: Commands,
    mut metrics: ResMut<DnaMetrics>,
    mut born: MessageWriter<Born>,
    mut missing: MessageWriter<DnaMissing>,
    mothers: Query<(Entity, &Pregnant, &Transform2)>,
    fetuses: Query<(&Age, &Dna, &Sex, &ChildOf), With<Fetus>>,
    refs: Query<&DnaRef>,
    dnas: Query<&Dna>,
    st: Res<LodState>,
) {
    let t0 = Instant::now();
    for (mother, pregnant, t) in &mothers {
        let fetus = pregnant.fetus;
        let Ok((age, dna, sex, _)) = fetuses.get(fetus) else {
            missing.write(DnaMissing { step: DnaStep::Birth, creature: mother, dna: Some(fetus) });
            commands.entity(fetus).try_despawn();
            commands.entity(mother).remove::<Pregnant>();
            metrics.failed_births += 1;
            continue;
        };
        if age.0 < 0.0 {
            continue;
        }
        let Some(mother_dna) = dna_of(mother, &refs, &dnas) else {
            missing.write(DnaMissing { step: DnaStep::Birth, creature: mother, dna: refs.get(mother).ok().map(|r| r.0) });
            commands.entity(fetus).try_despawn();
            commands.entity(mother).remove::<Pregnant>();
            metrics.failed_births += 1;
            continue;
        };
        let child = commands.spawn_empty().id();
        let pos = birth_pos(t, st.world);
        build_parts(&mut commands, child, dna, *sex, pos, 0.0);
        commands.entity(child).insert(DnaRef(fetus));
        commands.entity(fetus).remove::<(Fetus, Age, Sex)>().insert(ChildOf(child));
        let cooldown = FemaleGene::from_mat(&mother_dna.mat(ChainKind::Female, 0)).cooldown;
        commands.entity(mother).remove::<Pregnant>().insert(Fertile { ready_in: cooldown });
        born.write(Born { mother, child, pos });
        metrics.births += 1;
    }
    metrics.ms += t0.elapsed().as_secs_f64() * 1000.0;
}
