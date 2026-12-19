# dna

Heritable chains of 16 floats per creature. A child's chains are mixed from its mother and father, with
matching, anomalies and species recognition. The design is in `Documents/crates/dna.html`.

## Contents

- `chain.rs`: chain kinds, the `Dna` component (keyed by kind and tag), the `Gene` trait and the element mixing rules.
- `genes.rs`: one gene per chain kind, with its layout and repair.
- `species.rs`: RON species files (`assets/*.ron`), the species signature and `SpeciesRegistry`.
- `mix.rs`: match score, anomalies, and the mix of mother and father into a child.
- `aging.rs`: `Age`, `Aging` and `aged()`, a base value scaled by a curve over the creature's life.
- `world.rs`: `DnaMap`, the samples a male sprays and a female takes from. A sample holds the male's DNA entity, a
  texel rect, a layer, an expiry tick and a stamp. The map sits on `LodSlots` per level (16, 8, 4, 3 slots per texel
  at LOD 0 to 3) with an overflow list, and is rebuilt when the LOD camera exposes new chunks.
- `repro.rs`: `Fertile`, `Fetus`, `Pregnant` and the take, conceive and birth systems. `dna_of` reads a creature's DNA
  through its `DnaRef`.
- `build.rs`: builds a creature (and its Dna child, with `DnaRef` on the creature) from a `Dna`, its sex, position and age.
- `plugin.rs`: `DnaPlugin`, `DnaSet` (Spray, Take, Age), `DnaConfig` and `DnaMetrics` (counters for failed sprays,
  failed and missed takes, failed births, map overflow, dropped samples and map bytes per level).

## Contract

- Systems run in `TickSet::Behaviour`, chained as `DnaSet::Spray`, `Take`, `Age`; Spray runs after `ActionSet::Apply`.
- Spray: the actions crate emits `SpawnRequest { kind: SpawnKind::Dna }` from males during intercourse; this crate
  stamps the male's DNA entity onto the map. No DNA on the parent: the spray fails and is counted.
- Take: a ready female claims the newest sample that passes the share roll. Female DNA missing: failed take. Father DNA
  missing: the sample is removed and the take fails. No sample found: missed take.
- Birth: the fetus or mother lacking DNA fails the birth (fetus despawned, `Pregnant` removed, `failed_births` counted).
- Rule: a `Dna` is never removed from a living entity. DNA is found by entity ID (`DnaRef`), never through `Children`.
- Chain elements: `Elem::Choice` is a fresh random value per child, never mixed. `RenderGene.sprite` and
  `VisionGene.long_range` are new genes (default 0 in old saves); `long_range` above `range` adds `LongRangeVision`.
- Messages: `Born`, `SpeciesBorn` (a new species was registered during a mix) and `DnaMissing` (a spray, take or birth failed because a DNA does not exist; for logs).
- The sim is non-deterministic by design, so the tests check behaviour, not hashes.

## Tests

- `cargo test -p dna --release`: unit tests in `mix.rs` and `aging.rs`, the integration tests D1 to D16 in `tests/d1_d16.rs`, and D17 to D26 in `tests/d17_d26.rs`.

## Example

- `cargo run -p dna --release --example run`: a headless scenario that prints one JSON line of cumulative metrics per sim second.
