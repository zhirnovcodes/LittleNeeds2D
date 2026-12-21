//! The DNA buffer: chains of 16 floats, one kind and tag per chain. Gene is the component ⇄ matrix contract.

use bevy_ecs::component::Component;
use bevy_math::Mat4;

use crate::species::SpeciesId;

/// The chain kinds. Discriminants are the order in the species file and in sorting.
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChainKind {
    Bio,
    Body,
    Vision,
    Render,
    StatRates,
    StartStats,
    StarveCurve,
    NeedCurve,
    ActionRates,
    Advertiser,
    Danger,
    Poop,
    Genetics,
    Male,
    Female,
    Aging,
    AgeCurve,
    NeedAi,
}

impl ChainKind {
    /// Advertiser and Danger are optional and tagged: only they count in match_score and can be dropped.
    pub const fn is_optional(self) -> bool {
        matches!(self, ChainKind::Advertiser | ChainKind::Danger)
    }

    /// The name used in species files and error messages.
    pub const fn name(self) -> &'static str {
        match self {
            ChainKind::Bio => "bio",
            ChainKind::Body => "body",
            ChainKind::Vision => "vision",
            ChainKind::Render => "render",
            ChainKind::StatRates => "stat_rates",
            ChainKind::StartStats => "start_stats",
            ChainKind::StarveCurve => "starve_curve",
            ChainKind::NeedCurve => "need_curves",
            ChainKind::ActionRates => "action_rates",
            ChainKind::Advertiser => "advertisers",
            ChainKind::Danger => "dangers",
            ChainKind::Poop => "poop",
            ChainKind::Genetics => "genetics",
            ChainKind::Male => "male",
            ChainKind::Female => "female",
            ChainKind::Aging => "aging",
            ChainKind::AgeCurve => "age_curves",
            ChainKind::NeedAi => "need_ai",
        }
    }
}

/// Kinds every species has. Mixing never drops them.
pub const REQUIRED: [ChainKind; 16] = [
    ChainKind::Bio,
    ChainKind::Body,
    ChainKind::Vision,
    ChainKind::Render,
    ChainKind::StatRates,
    ChainKind::StartStats,
    ChainKind::StarveCurve,
    ChainKind::NeedCurve,
    ChainKind::ActionRates,
    ChainKind::Poop,
    ChainKind::Genetics,
    ChainKind::Male,
    ChainKind::Female,
    ChainKind::Aging,
    ChainKind::AgeCurve,
    ChainKind::NeedAi,
];

/// (kind, tag): one chain per key in a Dna.
pub type Key = (ChainKind, u16);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DnaChain {
    pub kind: ChainKind,
    pub tag: u16,
    /// 80 B: Mat4 is 16-byte aligned.
    pub value: Mat4,
}

impl DnaChain {
    pub fn key(&self) -> Key {
        (self.kind, self.tag)
    }
}

/// A creature's (or a fetus's, or a poop's) DNA: sorted by key, one chain per key. Lives as a child entity
/// of its creature, so despawning the creature removes it.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Dna {
    pub species: SpeciesId,
    pub chains: Vec<DnaChain>,
}

impl Dna {
    /// Sorts the chains by key. Duplicate keys are a bug in the caller (the loader rejects them).
    pub fn new(species: SpeciesId, mut chains: Vec<DnaChain>) -> Self {
        chains.sort_by_key(|c| c.key());
        Self { species, chains }
    }

    pub fn with_species(mut self, species: SpeciesId) -> Self {
        self.species = species;
        self
    }

    pub fn get(&self, kind: ChainKind, tag: u16) -> Option<&DnaChain> {
        self.chains
            .binary_search_by_key(&(kind, tag), |c| c.key())
            .ok()
            .map(|i| &self.chains[i])
    }

    /// The matrix of a chain; zeros when the chain is absent (the loader makes sure required ones exist).
    pub fn mat(&self, kind: ChainKind, tag: u16) -> Mat4 {
        self.get(kind, tag).map(|c| c.value).unwrap_or(Mat4::ZERO)
    }

    /// Keys of the optional, tagged chains, sorted.
    pub fn optional_keys(&self) -> Vec<Key> {
        self.chains.iter().filter(|c| c.kind.is_optional()).map(|c| c.key()).collect()
    }
}

/// Every key of a Dna, sorted: the species signature.
pub fn signature(d: &Dna) -> Vec<Key> {
    d.chains.iter().map(|c| c.key()).collect()
}

/// How one of the 16 floats mixes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Elem {
    /// A number in min..=max; mixed by lerp, then anomaly, then clamped.
    Real { min: f32, max: f32 },
    /// An integer 0..n stored as a float: an enum, a bool, an id or a bitmask index.
    Pick { n: u16 },
    /// Like Pick, but a trait of the species: taken from a parent, never changed by an anomaly (a body's layer).
    Fixed { n: u16 },
    /// A fresh random u16 for every child, never mixed (a look variant). Stored as a float.
    Choice,
    /// Not used; stays 0.
    Unused,
}

/// Component ⇄ matrix. One impl per kind; the layout drives mixing.
pub trait Gene: Sized {
    const KIND: ChainKind;
    const LAYOUT: [Elem; 16];
    fn to_mat(&self) -> Mat4;
    fn from_mat(m: &Mat4) -> Self;
    /// After mixing: sort curve x, swap min > max, make colour ranges valid, …
    fn repair(_m: &mut Mat4) {}
}

/// Pads a short layout with Unused to 16 entries (const, so each gene's LAYOUT is a plain array).
pub const fn pad<const N: usize>(src: [Elem; N]) -> [Elem; 16] {
    assert!(N <= 16);
    let mut out = [Elem::Unused; 16];
    let mut i = 0;
    while i < N {
        out[i] = src[i];
        i += 1;
    }
    out
}
