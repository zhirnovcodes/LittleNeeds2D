//! input.json (spec 12.3): the whole input of a run in one JSON file, with the species files inlined, so it loads
//! with nothing else on disk. Hand-written files stay RON (scenarios, chains, searches, species). The format has a
//! version: an unknown or newer version is an error, never a silent misread.

use std::collections::BTreeMap;
use std::path::Path;

use dna::species::{file_to_dna, parse_species, SpeciesFile};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::scenario::{load_scenario, Scenario, SimError};

pub const FORMAT: &str = "littleneeds.input";
pub const VERSION: u32 = 1;

/// The mother and father species of one creature, as files (inlined in input.json).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpeciesPair {
    pub mother: SpeciesFile,
    pub father: SpeciesFile,
}

/// Species keyed by creature name.
pub type Inline = BTreeMap<String, SpeciesPair>;

/// A run's input: the scenario, and its species. `species: None` means the creatures' files are read from their
/// paths (a RON scenario); `Some` means the species are inlined (an input.json).
#[derive(Clone, Debug)]
pub struct Input {
    pub scenario: Scenario,
    pub species: Option<Inline>,
}

/// Reads every creature's species files from their paths, checking each one loads.
pub fn species_of(s: &Scenario) -> Result<Inline, SimError> {
    let read = |c: &str, which: &str, path: &str| -> Result<SpeciesFile, SimError> {
        let text = crate::scenario::read_text(path)
            .map_err(|e| SimError(format!("creatures.{c}.{which}: {path}: {e}")))?;
        let f = parse_species(&text).map_err(|e| SimError(format!("creatures.{c}.{which}: {path}: {e}")))?;
        file_to_dna(&f).map_err(|e| SimError(format!("creatures.{c}.{which}: {path}: {e}")))?;
        Ok(f)
    };
    let mut out = Inline::new();
    for c in &s.creatures {
        let mother = read(&c.name, "mother", &c.mother)?;
        let father = read(&c.name, "father", &c.father)?;
        out.insert(c.name.clone(), SpeciesPair { mother, father });
    }
    Ok(out)
}

/// The species an input carries: its inlined ones, or those read from the creatures' files.
pub fn species_for(input: &Input) -> Result<Inline, SimError> {
    match &input.species {
        Some(m) => Ok(m.clone()),
        None => species_of(&input.scenario),
    }
}

/// Writes input.json: format, version, the scenario (as given; callers pass a prepared one) and the species.
/// The species are inlined, so creature paths are stored as bare file names: no machine paths leak into the file.
pub fn save_input(path: &Path, s: &Scenario, species: &Inline) -> Result<(), SimError> {
    let mut s = s.clone();
    let bare = |p: &str| Path::new(p).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string());
    for c in &mut s.creatures {
        c.mother = bare(&c.mother);
        c.father = bare(&c.father);
    }
    let doc = json!({ "format": FORMAT, "version": VERSION, "scenario": s, "species": species });
    let text = serde_json::to_string_pretty(&doc).map_err(|e| SimError(e.to_string()))?;
    std::fs::write(path, text + "\n").map_err(|e| SimError(format!("{}: {e}", path.display())))
}

/// Reads input.json. Checks the format name and the version first, then the content.
pub fn load_input(path: &Path) -> Result<Input, SimError> {
    let text = crate::scenario::read_text(path).map_err(|e| SimError(format!("{}: {e}", path.display())))?;
    parse_input(&text).map_err(|e| SimError(format!("{}: {}", path.display(), e.0)))
}

/// The same as load_input, from text.
pub fn parse_input(text: &str) -> Result<Input, SimError> {
    let doc: Value = serde_json::from_str(text).map_err(|e| SimError(format!("not JSON: {e}")))?;
    let format = doc.get("format").and_then(Value::as_str).unwrap_or("");
    if format != FORMAT {
        return Err(SimError(format!("format is \"{format}\", expected \"{FORMAT}\"")));
    }
    let version = doc.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != VERSION as u64 {
        let hint = if version > VERSION as u64 { " (a newer file: it needs a newer sim)" } else { "" };
        return Err(SimError(format!("version {version} is not supported, this sim reads version {VERSION}{hint}")));
    }
    let scenario_v = doc.get("scenario").cloned().ok_or_else(|| SimError("no scenario".into()))?;
    let scenario: Scenario = serde_path_to_error::deserialize(scenario_v).map_err(|e: serde_path_to_error::Error<serde_json::Error>| {
        let path = e.path().to_string();
        if path == "." { SimError(format!("scenario: {}", e.inner())) } else { SimError(format!("scenario.{path}: {}", e.inner())) }
    })?;
    scenario.validate()?;
    let species_v = doc.get("species").cloned().ok_or_else(|| SimError("no species".into()))?;
    let species: Inline = serde_path_to_error::deserialize(species_v).map_err(|e: serde_path_to_error::Error<serde_json::Error>| {
        let path = e.path().to_string();
        SimError(format!("species.{path}: {}", e.inner()))
    })?;
    for c in &scenario.creatures {
        let pair = species
            .get(&c.name)
            .ok_or_else(|| SimError(format!("creature \"{}\" has no inlined species", c.name)))?;
        for (which, f) in [("mother", &pair.mother), ("father", &pair.father)] {
            file_to_dna(f).map_err(|e| SimError(format!("species.{}.{which}: {e}", c.name)))?;
        }
    }
    Ok(Input { scenario, species: Some(species) })
}

/// Any input file: input.json (species inlined) or a RON scenario (species read from its paths, see load_scenario).
pub fn load_any(path: &Path) -> Result<Input, SimError> {
    let is_json = path.extension().map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false);
    if is_json {
        load_input(path)
    } else {
        Ok(Input { scenario: load_scenario(path)?, species: None })
    }
}
