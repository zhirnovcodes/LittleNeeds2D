//! Prints one JSON line per creature type: its name, its own actions, and for each sex the colour bucket and layer of the
//! creature built from its mother (female) or father (male) DNA. Nothing runs; it only reads the species files.
//! cargo run --release --manifest-path crates/creatures/Cargo.toml --example run

use bevy_ecs::system::Commands;
use bevy_ecs::world::{CommandQueue, World};
use creatures::{load_types, own_actions, species_of};
use dna::build::build_creature;
use dna::chain::Dna;
use ln_core::{Render, Transform2, Vec2};
use serde_json::{json, Value};
use stats::Sex;

/// The bucket and layer of one creature built from `dna`.
fn bucket_and_layer(world: &mut World, dna: Dna, sex: Sex) -> Value {
    let mut queue = CommandQueue::default();
    let e = {
        let mut cmd = Commands::new(&mut queue, world);
        build_creature(&mut cmd, dna, sex, Vec2::ZERO, 0.0)
    };
    queue.apply(world);
    let bucket = world.get::<Render>(e).expect("render").bucket();
    let layer = world.get::<Transform2>(e).expect("transform").layer;
    json!({ "bucket": bucket, "layer": format!("{layer:?}") })
}

fn main() {
    let mut world = World::new();
    for t in load_types().expect("creatures.ron loads") {
        let (mother, father) = species_of(&t.name).expect("known type").expect("species files load");
        let actions: Vec<u16> = own_actions(&mother).iter().map(|a| a.0).collect();
        let line = json!({
            "name": t.name,
            "actions": actions,
            "female": bucket_and_layer(&mut world, mother.clone(), Sex::Female),
            "male": bucket_and_layer(&mut world, father.clone(), Sex::Male),
        });
        println!("{line}");
    }
}
