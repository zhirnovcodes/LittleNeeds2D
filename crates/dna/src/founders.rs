//! Founders: the first creatures of a species at the start of a world (the test scene, and later the game).
//! A species file gives one DNA. From it come two "god parents" (a god mother and a god father), each a variant
//! of the file's DNA. Every founder is a child of those two, mixed the same way as a fetus (one random lerp factor
//! per chain, the usual anomaly) but with no new-species roll, and built already grown, at a random age.

use bevy_ecs::entity::Entity;
use bevy_ecs::system::Commands;
use ln_core::{SimRng, Vec2};
use stats::Sex;

use crate::build::{build_creature, decode};
use crate::chain::Dna;
use crate::mix::{blend, genetics_of, vary, Mutation};

/// How far each god parent's real genes may sit from the species file: ±15% of the value.
pub const GOD_SPREAD: f32 = 0.15;
/// Founders are built at a random age in 0..FOUNDER_MAX_AGE × lifespan.
pub const FOUNDER_MAX_AGE: f32 = 0.5;

/// The two DNAs every founder of one species descends from. Same chains as the species file, so same species.
#[derive(Clone, Debug)]
pub struct GodParents {
    pub mother: Dna,
    pub father: Dna,
}

impl GodParents {
    /// Two independent variants of the species DNA (spread: GOD_SPREAD in normal use).
    pub fn from_species(species: &Dna, spread: f32, rng: &mut SimRng) -> Self {
        Self { mother: vary(species, spread, rng), father: vary(species, spread, rng) }
    }

    /// A founder's DNA and sex: a mix of the god parents with the god mother's anomaly settings. Never a new
    /// species: the chain sets are equal, there is no structural anomaly, and the species id is the god mother's.
    pub fn child(&self, rng: &mut SimRng) -> (Dna, Sex) {
        let g = genetics_of(&self.mother);
        let mu = Mutation { chance: g.anomaly_chance, scale: g.anomaly_scale };
        let dna = Dna::new(self.mother.species, blend(&self.mother, &self.father, mu, rng));
        let sex = if rng.next_f32() < g.male_ratio { Sex::Male } else { Sex::Female };
        (dna, sex)
    }
}

/// A grown founder at pos: a child of the god parents at a random age in 0..FOUNDER_MAX_AGE × its own lifespan.
pub fn spawn_grown(cmd: &mut Commands, gods: &GodParents, pos: Vec2, rng: &mut SimRng) -> Entity {
    let (dna, sex) = gods.child(rng);
    let age = rng.range_f32(0.0, decode(&dna).aging.lifespan * FOUNDER_MAX_AGE);
    build_creature(cmd, dna, sex, pos, age)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::decode;
    use crate::chain::signature;
    use crate::species::load_species;
    use std::collections::HashSet;

    fn minnow() -> Dna {
        load_species(include_str!("../assets/minnow.ron")).unwrap()
    }

    #[test]
    fn god_parents_differ_but_keep_the_species() {
        let d = minnow();
        let mut rng = SimRng::from_seed(5);
        let g = GodParents::from_species(&d, GOD_SPREAD, &mut rng);
        assert_eq!(signature(&g.mother), signature(&d));
        assert_eq!(signature(&g.father), signature(&d));
        assert_ne!(decode(&g.mother).render.color, decode(&g.father).render.color);
    }

    #[test]
    fn founders_vary_and_never_found_a_species() {
        let d = minnow();
        let mut rng = SimRng::from_seed(9);
        let g = GodParents::from_species(&d, GOD_SPREAD, &mut rng);
        let mut colours = HashSet::new();
        for _ in 0..200 {
            let (c, _) = g.child(&mut rng);
            assert_eq!(c.species, d.species);
            assert_eq!(signature(&c), signature(&d));
            let col = decode(&c).render.color;
            colours.insert((col.r, col.g, col.b));
        }
        // One t per chain: colours lie on the line between the two god colours (a few dozen integer steps).
        assert!(colours.len() > 20, "only {} distinct colours", colours.len());
    }
}
