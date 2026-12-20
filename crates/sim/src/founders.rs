//! Founders: the first creatures of each species. Each species pair is read once (mother and father, which must have
//! the same chain signature), registered once, and every founder is a dna::mix_founder child of the pair, built
//! grown at a random age in [0, half its lifespan]. The pair comes from the species files named by the creature
//! (load_pair), or from species inlined in an input.json (load_pair_inline). Both end in the same signature check.

use bevy_ecs::world::{CommandQueue, World};
use bevy_ecs::system::Commands;
use dna::build::{build_creature, decode, Species};
use dna::chain::{signature, Dna};
use dna::mix::mix_founder;
use dna::species::{file_to_dna, load_species, SpeciesFile, SpeciesId, SpeciesRegistry};
use ln_core::{SimRng, Vec2};
use maps::WorldSize;
use stats::{Sex, StatKind, Stats};

use crate::input::Inline;
use crate::lifecycle::{Generation, Lifespan};
use crate::scenario::{Creature, Scenario, SimError, SpawnCfg};

const FOUNDER_SALT: u64 = 0xF0_0D;

/// A founder's starting stats: each is drawn in START_FILL ± START_SPREAD of full (100), so the first generation
/// does not start content. "Full" is 100 for every stat but Toilet, where full is 0 (an empty bowel).
pub const START_FILL: f32 = 0.75;
pub const START_SPREAD: f32 = 0.15;

/// The seven stats of a founder, drawn as START_FILL ± START_SPREAD of full (Toilet mirrored).
pub fn founder_stats(rng: &mut SimRng) -> [f32; 7] {
    std::array::from_fn(|k| {
        let fill = rng.range_f32(START_FILL - START_SPREAD, START_FILL + START_SPREAD).clamp(0.0, 1.0) * 100.0;
        if k == StatKind::Toilet.index() { 100.0 - fill } else { fill }
    })
}

/// Reads a species file into a Dna. The message names the creature and the file.
fn read_dna(c: &Creature, path: &str, which: &str) -> Result<Dna, SimError> {
    let text = crate::scenario::read_text(path)
        .map_err(|e| SimError(format!("creatures.{}.{which}: {path}: {e}", c.name)))?;
    load_species(&text).map_err(|e| SimError(format!("creatures.{}.{which}: {path}: {e}", c.name)))
}

/// Reads a species pair from the files named by the creature, checks the signatures match, and registers the
/// species. Returns its id and both DNAs (with the id set).
pub fn load_pair(c: &Creature, reg: &mut SpeciesRegistry) -> Result<(SpeciesId, Dna, Dna), SimError> {
    let mother = read_dna(c, &c.mother, "mother")?;
    let father = read_dna(c, &c.father, "father")?;
    register_pair(&c.name, (&c.mother, &c.father), mother, father, reg)
}

/// The same pair from inlined species files (an input.json): no file is read. Errors name the creature.
pub fn load_pair_inline(
    name: &str,
    mother: &SpeciesFile,
    father: &SpeciesFile,
    reg: &mut SpeciesRegistry,
) -> Result<(SpeciesId, Dna, Dna), SimError> {
    let dna = |f: &SpeciesFile, which: &str| {
        file_to_dna(f).map_err(|e| SimError(format!("creatures.{name}.{which}: inlined species: {e}")))
    };
    let (m, f) = (dna(mother, "mother")?, dna(father, "father")?);
    register_pair(name, ("inlined mother", "inlined father"), m, f, reg)
}

/// The shared end of both loaders: the signatures must match, then the species is registered.
fn register_pair(
    name: &str,
    labels: (&str, &str),
    mother: Dna,
    father: Dna,
    reg: &mut SpeciesRegistry,
) -> Result<(SpeciesId, Dna, Dna), SimError> {
    if signature(&mother) != signature(&father) {
        return Err(SimError(format!(
            "creatures.{name}.father: {} has a different chain signature from its mother {}; the two must match",
            labels.1, labels.0
        )));
    }
    let id = reg.add_loaded(name, signature(&mother));
    Ok((id, mother.with_species(id), father.with_species(id)))
}

/// The fewest founders of one species in a spawn chunk: a rare species uses fewer chunks, so its members can meet.
const GROUP_MIN: u32 = 4;

/// An area founders start in: its low and high corner, in metres.
pub type Spot = (Vec2, Vec2);

/// The spawn chunks, on a grid with one chunk in the middle of the world. The middle one comes first, the others are
/// picked at random and never overlap. Without `cfg`, the whole world is the one spot.
pub fn spawn_spots(ws: WorldSize, cfg: Option<&SpawnCfg>, rng: &mut SimRng) -> Vec<Spot> {
    let world = Vec2::new(ws.w as f32, ws.h as f32);
    let edge = Vec2::splat(5.0);
    let Some(cfg) = cfg else { return vec![(edge / 10.0, (world - edge) / 10.0)] };
    let side = cfg.chunk as f32;
    let reach = |len: u32| (len.saturating_sub(cfg.chunk) / 2 / cfg.chunk) as i32;
    let (rx, ry) = (reach(ws.w), reach(ws.h));
    let mut grid: Vec<(i32, i32)> =
        (-ry..=ry).flat_map(|y| (-rx..=rx).map(move |x| (x, y))).filter(|&c| c != (0, 0)).collect();
    let mut cells = vec![(0, 0)];
    while (cells.len() as u32) < cfg.chunks && !grid.is_empty() {
        cells.push(grid.swap_remove(rng.next_u32() as usize % grid.len()));
    }
    let spot = |(x, y): (i32, i32)| {
        let lo = world / 2.0 + Vec2::new(x as f32 - 0.5, y as f32 - 0.5) * side;
        (lo.max(edge) / 10.0, (lo + side).min(world - edge) / 10.0)
    };
    cells.into_iter().map(spot).collect()
}

/// Spawns every founder of the scenario, at random positions inside the spawn chunks, from the god seed. With `inline`,
/// the species come from it (keyed by creature name); otherwise from the creature's files.
pub fn spawn_founders(world: &mut World, s: &Scenario, inline: Option<&Inline>) -> Result<(), SimError> {
    let ws = *world.resource::<WorldSize>();
    let mut rng = SimRng::from_seed(s.seed() ^ FOUNDER_SALT);
    let spots = spawn_spots(ws, s.world.spawn.as_ref(), &mut rng);
    for c in &s.creatures {
        let (_, mother, father) = {
            let mut reg = world.resource_mut::<SpeciesRegistry>();
            match inline {
                None => load_pair(c, &mut reg)?,
                Some(map) => {
                    let pair = map.get(&c.name).ok_or_else(|| {
                        SimError(format!("creatures.{}: no species inlined for this creature in the input", c.name))
                    })?;
                    load_pair_inline(&c.name, &pair.mother, &pair.father, &mut reg)?
                }
            }
        };
        let groups = ((c.count / GROUP_MIN) as usize).clamp(1, spots.len());
        for i in 0..c.count as usize {
            let (dna, mut sex) = mix_founder(&mother, &father, &mut rng);
            if let Some(r) = c.sex_ratio {
                sex = if rng.next_f32() < r { Sex::Male } else { Sex::Female };
            }
            let lifespan = decode(&dna).aging.lifespan;
            let age = rng.range_f32(0.0, lifespan * 0.5);
            let (lo, hi) = spots[i % groups];
            let pos = Vec2::new(rng.range_f32(lo.x, hi.x), rng.range_f32(lo.y, hi.y));
            let mut queue = CommandQueue::default();
            let e = {
                let mut cmd = Commands::new(&mut queue, world);
                build_creature(&mut cmd, dna, sex, pos, age)
            };
            queue.apply(world);
            let start = founder_stats(&mut rng);
            world.entity_mut(e).insert((Lifespan { start_tick: 0, founder: true }, Generation(0), Stats(start)));
            debug_assert!(world.get::<Species>(e).is_some());
        }
    }
    Ok(())
}
