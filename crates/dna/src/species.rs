//! Species files (RON, readable fields), the loader and its errors, and the species registry. A species is a
//! SpeciesId plus its signature (the key set of its DNA). Mixing can create new ones; see mix.rs.

use bevy_ecs::entity::Entity;
use bevy_ecs::message::Message;
use bevy_ecs::resource::Resource;
use ln_core::Curve;
use serde::{Deserialize, Serialize};

use crate::chain::{ChainKind, Dna, DnaChain, Key};
use crate::genes::{
    ActionGene, AdvertiserGene, AgeCurveGene, AgingGene, BioGene, BodyGene, DangerGene, FemaleGene, GeneticsGene, Gene, NeedAiGene,
    MaleGene, NeedCurveGene, PoopGene, RenderGene, StarveCurveGene, StartStatsGene, StatRatesGene, VisionGene,
};

/// Index into the SpeciesRegistry. Loaded species get ids in the order they are added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct SpeciesId(pub u16);

/// A species file that does not load: the field (dotted path, e.g. "bio.max_speed"; for a missing chain, its
/// name, e.g. "male") and what is wrong with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnaError {
    pub field: String,
    pub msg: String,
}

impl std::fmt::Display for DnaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.msg)
    }
}

impl std::error::Error for DnaError {}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AdvertiserSpec {
    /// The action id: the chain tag.
    pub action: u16,
    pub gene: AdvertiserGene,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DangerSpec {
    pub tag: u16,
    pub gene: DangerGene,
}

/// A species file. Every field but advertisers and dangers is a required chain.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeciesFile {
    pub name: String,
    pub bio: BioGene,
    pub body: BodyGene,
    pub vision: VisionGene,
    pub render: RenderGene,
    pub stat_rates: StatRatesGene,
    pub start_stats: StartStatsGene,
    /// (x, y) points, x in 0..=100.
    pub starve_curve: Vec<(f32, f32)>,
    /// Seven curves, one per StatKind in index order.
    pub need_curves: Vec<Vec<(f32, f32)>>,
    pub action_rates: ActionGene,
    #[serde(default)]
    pub advertisers: Vec<AdvertiserSpec>,
    #[serde(default)]
    pub dangers: Vec<DangerSpec>,
    pub poop: PoopGene,
    pub genetics: GeneticsGene,
    pub male: MaleGene,
    pub female: FemaleGene,
    pub aging: AgingGene,
    /// The cancel margin of need_based_ai.
    pub need_ai: NeedAiGene,
    /// Five curves: size, max_speed, metabolism, recovery, health_regen.
    pub age_curves: Vec<Vec<(f32, f32)>>,
}

fn curve(points: &[(f32, f32)], field: &str) -> Result<Curve, DnaError> {
    Curve::new(points).map_err(|e| DnaError { field: field.to_string(), msg: e.to_string() })
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() { name.to_string() } else { format!("{path}.{name}") }
}

/// Parses RON text into a SpeciesFile. Errors name the field that failed.
pub fn parse_species(text: &str) -> Result<SpeciesFile, DnaError> {
    let mut de = ron::Deserializer::from_str(text)
        .map_err(|e| DnaError { field: String::new(), msg: e.to_string() })?;
    serde_path_to_error::deserialize(&mut de).map_err(|e: serde_path_to_error::Error<ron::Error>| {
        let path = e.path().to_string();
        let path = if path == "." { String::new() } else { path };
        let inner = e.inner().to_string();
        let field = match inner.find("missing field `") {
            Some(i) => {
                let rest = &inner[i + "missing field `".len()..];
                let name = rest.split('`').next().unwrap_or("");
                join(&path, name)
            }
            None => path,
        };
        DnaError { field, msg: inner }
    })
}

/// Builds the chains of a parsed file. Species id 0 until the registry adopts it (see load_species).
pub fn file_to_dna(f: &SpeciesFile) -> Result<Dna, DnaError> {
    let mut chains: Vec<DnaChain> = Vec::new();
    let mut push = |kind: ChainKind, tag: u16, value: bevy_math::Mat4| chains.push(DnaChain { kind, tag, value });
    push(ChainKind::Bio, 0, f.bio.to_mat());
    push(ChainKind::Body, 0, f.body.to_mat());
    push(ChainKind::Vision, 0, f.vision.to_mat());
    push(ChainKind::Render, 0, f.render.to_mat());
    push(ChainKind::StatRates, 0, f.stat_rates.to_mat());
    push(ChainKind::StartStats, 0, f.start_stats.to_mat());
    push(ChainKind::StarveCurve, 0, StarveCurveGene(curve(&f.starve_curve, "starve_curve")?).to_mat());
    if f.need_curves.len() != 7 {
        return Err(DnaError { field: "need_curves".into(), msg: format!("needs 7 curves, one per stat, got {}", f.need_curves.len()) });
    }
    for (i, pts) in f.need_curves.iter().enumerate() {
        push(ChainKind::NeedCurve, i as u16, NeedCurveGene(curve(pts, "need_curves")?).to_mat());
    }
    push(ChainKind::ActionRates, 0, f.action_rates.to_mat());
    for (i, a) in f.advertisers.iter().enumerate() {
        if f.advertisers[..i].iter().any(|b| b.action == a.action) {
            return Err(DnaError { field: "advertisers".into(), msg: format!("two advertisers use action {}", a.action) });
        }
        if a.gene.deltas.len() > 3 {
            return Err(DnaError { field: "advertisers".into(), msg: "at most 3 deltas".into() });
        }
        push(ChainKind::Advertiser, a.action, a.gene.to_mat());
    }
    for (i, d) in f.dangers.iter().enumerate() {
        if f.dangers[..i].iter().any(|e| e.tag == d.tag) {
            return Err(DnaError { field: "dangers".into(), msg: format!("two dangers use tag {}", d.tag) });
        }
        push(ChainKind::Danger, d.tag, d.gene.to_mat());
    }
    push(ChainKind::Poop, 0, f.poop.to_mat());
    push(ChainKind::Genetics, 0, f.genetics.to_mat());
    push(ChainKind::Male, 0, f.male.to_mat());
    push(ChainKind::Female, 0, f.female.to_mat());
    push(ChainKind::Aging, 0, f.aging.to_mat());
    push(ChainKind::NeedAi, 0, f.need_ai.to_mat());
    if f.age_curves.len() != 5 {
        return Err(DnaError {
            field: "age_curves".into(),
            msg: format!("needs 5 curves (size, max_speed, metabolism, recovery, health_regen), got {}", f.age_curves.len()),
        });
    }
    for (i, pts) in f.age_curves.iter().enumerate() {
        push(ChainKind::AgeCurve, i as u16, AgeCurveGene(curve(pts, "age_curves")?).to_mat());
    }
    Ok(Dna::new(SpeciesId(0), chains))
}

/// Reads a species file into a Dna. Its species id is 0; the caller gives it one (SpeciesRegistry::add_loaded).
pub fn load_species(text: &str) -> Result<Dna, DnaError> {
    file_to_dna(&parse_species(text)?)
}

/// What the registry knows about one species.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeciesInfo {
    pub id: SpeciesId,
    pub name: String,
    /// None for a species read from a file; the two parents for a species born from mixing.
    pub parents: Option<(SpeciesId, SpeciesId)>,
    pub signature: Vec<Key>,
}

/// Every species of the run. Ids are indices into the list.
#[derive(Resource, Default, Debug)]
pub struct SpeciesRegistry {
    list: Vec<SpeciesInfo>,
}

impl SpeciesRegistry {
    pub fn add_loaded(&mut self, name: &str, signature: Vec<Key>) -> SpeciesId {
        let id = SpeciesId(self.list.len() as u16);
        self.list.push(SpeciesInfo { id, name: name.to_string(), parents: None, signature });
        id
    }

    /// A new species from two parents. The caller has checked that the signature is new to its parents.
    pub fn create(&mut self, parents: (SpeciesId, SpeciesId), signature: Vec<Key>) -> SpeciesId {
        let id = SpeciesId(self.list.len() as u16);
        self.list.push(SpeciesInfo { id, name: format!("born-{}", id.0), parents: Some(parents), signature });
        id
    }

    pub fn get(&self, id: SpeciesId) -> Option<&SpeciesInfo> {
        self.list.get(id.0 as usize)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &SpeciesInfo> {
        self.list.iter()
    }
}

/// Sent when mixing creates a species (not for a child of a known one).
#[derive(Message, Clone, Debug, PartialEq)]
pub struct SpeciesBorn {
    pub species: SpeciesId,
    pub parents: (SpeciesId, SpeciesId),
    pub signature: Vec<Key>,
    pub mother: Entity,
}
