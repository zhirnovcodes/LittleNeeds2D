# creatures (crates/creatures)

The five creature types of the pond: minnow, carp, pike, snail and crayfish. A small data crate: the list with its descriptions, the species files, the sprites and their LOD textures. No systems and no plugin. Design: `Documents/crates/creatures.html`.

## Data

- `assets/creatures.ron`: the five types in display order. `CreatureType { name, title, description, sprites }`. `name` is also the sprite prefix (`pike_0.png`) and the species file prefix.
- `load_types()`: the list. `species_of(name)`: mother and father DNA from sim's species files (`include_str!`), with the species id set to the type's index. Err when the two files have different chain signatures.
- `own_actions(dna)`: the actions of the species, read from its advertisers, plus Wander and Idle, sorted and without repeats. Attack's Eat on the corpse is not an advertiser, so the pike's list has no Eat.

## Sprites

- `sprite(name, gene)`: the 32 × 32 file the gene picks (`variant(gene, variants)` = gene % variants). Files are built in with `include_bytes!` and decoded with the `png` crate to square RGBA8. Only variant 0 exists so far. Each variant has a 16 × 16 file too (`<name>_0_16.png`), used at LOD 1.
- `multiply(s, colour)`: each channel becomes pixel × colour / 255, rounded; alpha kept. White takes the colour, black stays black.
- `at_lod(name, gene, lod)`: levels 3 and 2 the 32 × 32 sprite, level 1 the 16 × 16 sprite of the same variant, level 0 the 4 × 4 sprite (`<name>_<variant>_4.png`) in the middle of a transparent 8 × 8 frame, so it covers half the body. None for an unknown name.

The sprites are drawn only by the testbed: the host returns tinted pixels and the page draws them. The game will use the same functions later.

## Contract

- Reads: `ln_core` types (`ActionId`, `Lod`, `Rgba8`), `dna::build::decode`, sim's species files.
- Writes nothing. Every function is pure.
- Depends on ln_core, dna, actions (for the id of Idle), serde, ron and png. Tests and the example also use bevy_ecs (to build creatures in a bare World), stats (for `Sex`) and serde_json.

## Tests and example

- `tests/k1_k9.rs`: K1 (list and species files), K2 (own actions), K3 (multiply), K4 (LOD textures), K5 (sprites load, 32 and 16 px), K9 (species files follow the palette: each animal's colour bucket and layer are inside every table 2.4 row that names it, and no other; the snail's corpse is in its Eat range). K6 to K8 need the testbed's Actions host and are in `crates/testbed/src/creatures_host.rs`.
- `examples/run.rs`: one JSON line per type with its name, its own actions, and each sex's colour bucket and layer.

```
cargo test --workspace --release
cargo run --release --manifest-path crates/creatures/Cargo.toml --example run
```
