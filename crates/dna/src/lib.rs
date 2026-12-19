//! dna crate: the DNA buffer (chains of 16-float matrices), building creatures from it, the world DNA map,
//! reproduction (take, match, mix, anomaly, new species, pregnancy, birth) and ageing. See README.md.

pub mod aging;
pub mod build;
pub mod chain;
pub mod founders;
pub mod genes;
pub mod mix;
pub mod plugin;
pub mod repro;
pub mod species;
pub mod world;


pub use aging::{aged, Age, AgedBase, AgedValues, Aging};
pub use build::{build_creature, build_poop, read_back, Species};
pub use chain::{signature, ChainKind, Dna, DnaChain, Elem, Gene, Key, REQUIRED};
pub use founders::{spawn_grown, GodParents, FOUNDER_MAX_AGE, GOD_SPREAD};
pub use mix::{anomaly_real, blend, match_score, mix, mix_founder, structural_anomaly, vary};
pub use plugin::{DnaConfig, DnaMetrics, DnaPlugin, DnaSet};
pub use repro::{Born, DnaMissing, DnaStep, Fertile, Fetus, Pregnant};
pub use species::{load_species, parse_species, DnaError, SpeciesBorn, SpeciesId, SpeciesRegistry};
pub use world::{share, DnaMap, Sample};
