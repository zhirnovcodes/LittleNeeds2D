# dna

Heritable chains of 16 floats per creature. A child's chains are mixed from its mother and father, with
matching, anomalies and species recognition. The design is in `Documents/crates/dna.html`.

## Contents

- `chain.rs`: chain kinds, the `Dna` component (keyed by kind and tag), the `Gene` trait and the element mixing rules.
- `genes.rs`: one gene per chain kind, with its layout and repair.
- `species.rs`: RON species files (`assets/*.ron`), the species signature and `SpeciesRegistry`.
- `mix.rs`: match score, anomalies, and the mix of mother and father into a child.
- `aging.rs`: `Age`, `Aging` and `aged()`, a base value scaled by a curve over the creature's life.
- `world.rs`: `DnaMap`, the per-texel samples a male sprays and a female takes from, with expiry.
- `repro.rs`: `Fertile`, `Fetus`, `Pregnant` and the take, conceive and birth systems.
- `build.rs`: builds a creature (and its Dna child) from a `Dna` and its sex, position and age.
- `plugin.rs`: `DnaPlugin`, `DnaSet` (Spray, Take, Age), `DnaConfig` and `DnaMetrics`.

## Contract

- Systems run in `TickSet::Behaviour`, chained as `DnaSet::Spray`, `Take`, `Age`; Spray runs after `ActionSet::Apply`.
- Spray: the actions crate emits `SpawnRequest { kind: SpawnKind::Dna }` from males during intercourse; this crate
  stamps the male's DNA onto the map.
- Messages: `Born` and `SpeciesBorn` (a new species was registered during a mix).
- The sim is non-deterministic by design, so the tests check behaviour, not hashes.

## Tests

- `cargo test -p dna --release`: unit tests in `mix.rs` and `aging.rs`, and the integration tests D1 to D16 in `tests/d1_d16.rs`.

## Example

- `cargo run -p dna --release --example run`: a headless scenario that prints one JSON line of cumulative metrics per sim second.
