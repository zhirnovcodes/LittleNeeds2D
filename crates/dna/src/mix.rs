//! Matching and mixing. Pure except that it draws from a SimRng and (for a new species) the registry.
//! match_score counts only the optional tagged chains (Advertiser, Danger): decided in the doc, section 8.

use std::collections::BTreeSet;

use bevy_math::Mat4;
use ln_core::SimRng;
use stats::Sex;

use crate::chain::{signature, ChainKind, Dna, DnaChain, Elem, Key};
use crate::genes::{self, Gene, GeneticsGene};
use crate::species::SpeciesRegistry;

/// Floor for |v| in the anomaly, so a value of 0 can still move.
pub const ANOMALY_EPS: f32 = 0.01;

/// The mother's anomaly settings for one mix (a new species may scale the size up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mutation {
    pub chance: f32,
    pub scale: f32,
}

/// Share of optional keys the two DNAs have: |keys(a) ∩ keys(b)| / |keys(a) ∪ keys(b)|. 1.0 when neither has any.
pub fn match_score(a: &Dna, b: &Dna) -> f32 {
    let ka = a.optional_keys();
    let kb = b.optional_keys();
    let (mut i, mut j, mut inter) = (0, 0, 0usize);
    while i < ka.len() && j < kb.len() {
        match ka[i].cmp(&kb[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                inter += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = ka.len() + kb.len() - inter;
    if union == 0 { 1.0 } else { inter as f32 / union as f32 }
}

/// A Real value after an anomaly: v += |v| (at least ANOMALY_EPS) × scale × rng(-1..1), then clamped to min..max.
pub fn anomaly_real(v: f32, min: f32, max: f32, scale: f32, rng: &mut SimRng) -> f32 {
    (v + v.abs().max(ANOMALY_EPS) * scale * rng.range_f32(-1.0, 1.0)).clamp(min, max)
}

/// t is the chain's lerp factor: Real = lerp(a, b, t); Pick takes b when t >= 0.5, so a chain's discrete values
/// come from the parent its reals lean to.
fn mix_elem(a: f32, b: f32, t: f32, e: Elem, mu: Mutation, rng: &mut SimRng) -> f32 {
    match e {
        Elem::Real { min, max } => {
            let mut v = a + (b - a) * t;
            if rng.next_f32() < mu.chance {
                v = anomaly_real(v, min, max, mu.scale, rng);
            }
            v.clamp(min, max)
        }
        Elem::Pick { n } => {
            let mut v = if t < 0.5 { a } else { b };
            if rng.next_f32() < mu.chance {
                v = rng.range_u32(0, n as u32) as f32;
            }
            v
        }
        Elem::Fixed { .. } => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
        Elem::Choice => fresh_u16(rng),
        Elem::Unused => 0.0,
    }
}

/// A fresh random u16 from the generator (the Choice element: never tied to the parents).
fn fresh_u16(rng: &mut SimRng) -> f32 {
    (rng.next_u32() & 0xFFFF) as f32
}

fn copy_elem(a: f32, e: Elem, mu: Mutation, rng: &mut SimRng) -> f32 {
    match e {
        Elem::Real { min, max } => {
            let mut v = a;
            if rng.next_f32() < mu.chance {
                v = anomaly_real(v, min, max, mu.scale, rng);
            }
            v.clamp(min, max)
        }
        Elem::Pick { n } => {
            if rng.next_f32() < mu.chance {
                rng.range_u32(0, n as u32) as f32
            } else {
                a
            }
        }
        Elem::Fixed { .. } => a,
        Elem::Choice => fresh_u16(rng),
        Elem::Unused => 0.0,
    }
}

/// A chain both parents have: one random lerp factor for the whole chain (new for every chain of every fetus),
/// applied to each element, then the kind's repair.
fn mix_pair(kind: ChainKind, a: &Mat4, b: &Mat4, mu: Mutation, rng: &mut SimRng) -> Mat4 {
    let (fa, fb) = (a.to_cols_array(), b.to_cols_array());
    let t = rng.next_f32();
    let lay = genes::layout(kind);
    let mut out = [0.0f32; 16];
    for i in 0..16 {
        out[i] = mix_elem(fa[i], fb[i], t, lay[i], mu, rng);
    }
    let mut m = Mat4::from_cols_array(&out);
    genes::repair(kind, &mut m);
    m
}

/// A chain only one parent has (or a copy with anomalies): per element, then the kind's repair.
fn copy_chain(kind: ChainKind, a: &Mat4, mu: Mutation, rng: &mut SimRng) -> Mat4 {
    let fa = a.to_cols_array();
    let lay = genes::layout(kind);
    let mut out = [0.0f32; 16];
    for i in 0..16 {
        out[i] = copy_elem(fa[i], lay[i], mu, rng);
    }
    let mut m = Mat4::from_cols_array(&out);
    genes::repair(kind, &mut m);
    m
}

/// The mother's Genetics, decoded.
pub fn genetics_of(d: &Dna) -> GeneticsGene {
    GeneticsGene::from_mat(&d.mat(ChainKind::Genetics, 0))
}

/// One structural anomaly: a copy of an optional chain under a new tag, or one optional chain dropped.
/// Returns false when there is no optional chain to work on.
pub fn structural_anomaly(chains: &mut Vec<DnaChain>, rng: &mut SimRng) -> bool {
    let optional: Vec<usize> = chains.iter().enumerate().filter(|(_, c)| c.kind.is_optional()).map(|(i, _)| i).collect();
    if optional.is_empty() {
        return false;
    }
    let at = optional[rng.range_u32(0, optional.len() as u32) as usize];
    if rng.next_f32() < 0.5 {
        let src = chains[at];
        let tag = chains.iter().filter(|c| c.kind == src.kind).map(|c| c.tag).max().unwrap_or(0).saturating_add(1);
        chains.push(DnaChain { kind: src.kind, tag, value: src.value });
        chains.sort_by_key(|c| c.key());
    } else {
        chains.remove(at);
    }
    true
}

/// Mixes two DNAs into a child: its chains, its sex and whether it founded a new species. The mother's Genetics
/// sets the anomaly and the new-species roll. Species: the child's signature equal to the mother's or the
/// father's keeps their species; any other signature creates one (recorded in reg).
pub fn mix(mother: &Dna, father: &Dna, rng: &mut SimRng, reg: &mut SpeciesRegistry) -> (Dna, Sex, bool) {
    let gene = genetics_of(mother);
    let new_species = rng.next_f32() < gene.new_species_chance;
    let scale = if new_species { gene.anomaly_scale * gene.species_jump } else { gene.anomaly_scale };
    let mu = Mutation { chance: gene.anomaly_chance, scale };
    let mut out = blend(mother, father, mu, rng);

    if new_species {
        // Render always mutates; then one structural anomaly.
        let forced = Mutation { chance: 1.0, scale };
        if let Some(c) = out.iter_mut().find(|c| c.kind == ChainKind::Render) {
            c.value = copy_chain(ChainKind::Render, &c.value, forced, rng);
        }
        structural_anomaly(&mut out, rng);
    }

    let mut child = Dna::new(mother.species, out);
    let sig = signature(&child);
    let (species, created) = if sig == signature(mother) {
        (mother.species, false)
    } else if sig == signature(father) {
        (father.species, false)
    } else {
        (reg.create((mother.species, father.species), sig), true)
    };
    child.species = species;
    let sex = if rng.next_f32() < gene.male_ratio { Sex::Male } else { Sex::Female };
    (child, sex, created)
}

/// A founder's DNA and sex: the rules of `mix` (lerp per chain, the mother's anomaly settings, the sex roll), but
/// with no new-species roll and no registry. The child keeps the mother's species id; sim sets it from the file.
pub fn mix_founder(mother: &Dna, father: &Dna, rng: &mut SimRng) -> (Dna, Sex) {
    let gene = genetics_of(mother);
    let mu = Mutation { chance: gene.anomaly_chance, scale: gene.anomaly_scale };
    let child = Dna::new(mother.species, blend(mother, father, mu, rng));
    let sex = if rng.next_f32() < gene.male_ratio { Sex::Male } else { Sex::Female };
    (child, sex)
}

/// The chains of a child of two DNAs: shared chains lerped (one random t per chain), a chain only one parent has
/// inherited or (optional only) left out 50/50, anomalies applied. No species logic.
pub fn blend(mother: &Dna, father: &Dna, mu: Mutation, rng: &mut SimRng) -> Vec<DnaChain> {
    let keys: BTreeSet<Key> = mother.chains.iter().chain(father.chains.iter()).map(|c| c.key()).collect();
    let mut out: Vec<DnaChain> = Vec::with_capacity(keys.len());
    for (kind, tag) in keys {
        let value = match (mother.get(kind, tag), father.get(kind, tag)) {
            (Some(a), Some(b)) => mix_pair(kind, &a.value, &b.value, mu, rng),
            (Some(x), None) | (None, Some(x)) => {
                // Required chains are never dropped; an optional one is inherited or left out, 50/50.
                if kind.is_optional() && rng.next_f32() >= 0.5 {
                    continue;
                }
                copy_chain(kind, &x.value, mu, rng)
            }
            (None, None) => continue,
        };
        out.push(DnaChain { kind, tag, value });
    }
    out
}

/// A variant of one DNA: every Real element moved by up to ±spread of its value (at least ANOMALY_EPS), clamped;
/// a Choice element redrawn; Pick elements and the chain set unchanged, so the species stays the same. Used for the god parents.
pub fn vary(d: &Dna, spread: f32, rng: &mut SimRng) -> Dna {
    let chains = d
        .chains
        .iter()
        .map(|c| {
            let mut f = c.value.to_cols_array();
            let lay = genes::layout(c.kind);
            for i in 0..16 {
                match lay[i] {
                    Elem::Real { min, max } => f[i] = anomaly_real(f[i], min, max, spread, rng),
                    Elem::Choice => f[i] = fresh_u16(rng),
                    _ => {}
                }
            }
            let mut m = Mat4::from_cols_array(&f);
            genes::repair(c.kind, &mut m);
            DnaChain { kind: c.kind, tag: c.tag, value: m }
        })
        .collect();
    Dna::new(d.species, chains)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chain::DnaChain;
    use crate::species::SpeciesId;

    /// A body's layer is a species trait: a Fixed element is taken from a parent and never changed by an anomaly, even at
    /// chance 1; and it decodes only to Ground or Crowd. Pure, fixed seed.
    #[test]
    fn fixed_layer_never_mutates_and_is_a_collision_layer() {
        let mu = Mutation { chance: 1.0, scale: 1.0 };
        let mut rng = SimRng::from_seed(7);
        for _ in 0..200 {
            assert_eq!(mix_elem(2.0, 2.0, rng.next_f32(), Elem::Fixed { n: 4 }, mu, &mut rng), 2.0);
            assert_eq!(copy_elem(2.0, Elem::Fixed { n: 4 }, mu, &mut rng), 2.0);
        }
        use ln_core::Layer;
        let got: Vec<Layer> = [0.0, 1.0, 2.0, 3.0].map(crate::genes::body_layer).to_vec();
        assert_eq!(got, vec![Layer::Ground, Layer::Ground, Layer::Crowd, Layer::Crowd]);
    }

    fn chain(kind: ChainKind, tag: u16) -> DnaChain {
        DnaChain { kind, tag, value: Mat4::ZERO }
    }

    fn dna(optional: &[(ChainKind, u16)]) -> Dna {
        let mut v = vec![chain(ChainKind::Bio, 0)];
        for (k, t) in optional {
            v.push(chain(*k, *t));
        }
        Dna::new(SpeciesId(0), v)
    }

    #[test]
    fn match_score_counts_only_optional_keys() {
        let a = dna(&[(ChainKind::Advertiser, 2), (ChainKind::Advertiser, 3), (ChainKind::Danger, 1)]);
        let b = dna(&[(ChainKind::Advertiser, 2), (ChainKind::Advertiser, 3), (ChainKind::Danger, 1), (ChainKind::Advertiser, 4)]);
        assert!((match_score(&a, &b) - 0.75).abs() < 1e-6);
        assert_eq!(match_score(&a, &a), 1.0);
        assert_eq!(match_score(&dna(&[]), &dna(&[])), 1.0);
    }

    #[test]
    fn anomaly_stays_in_bounds() {
        let mut rng = SimRng::from_seed(7);
        for _ in 0..1000 {
            let v = anomaly_real(0.5, 0.0, 1.0, 5.0, &mut rng);
            assert!((0.0..=1.0).contains(&v));
        }
    }

    #[test]
    fn structural_anomaly_changes_the_key_set() {
        let mut rng = SimRng::from_seed(3);
        let mut chains = vec![chain(ChainKind::Advertiser, 2)];
        let before = signature(&Dna::new(SpeciesId(0), chains.clone()));
        assert!(structural_anomaly(&mut chains, &mut rng));
        let after = signature(&Dna::new(SpeciesId(0), chains));
        assert_ne!(before, after);
    }
}
