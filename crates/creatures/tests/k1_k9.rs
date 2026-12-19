//! K1-K5 and K9 of the approved creatures tech document (section 6). Pure: no App, no systems. K9 builds creatures in a bare
//! World, as dna's tests do. K6-K8 need the testbed's Actions host and sit in crates/testbed/src/creatures_host.rs.

use bevy_ecs::entity::Entity;
use bevy_ecs::system::Commands;
use bevy_ecs::world::{CommandQueue, World};
use creatures::{at_lod, load_types, multiply, own_actions, sprite, species_of, variant, Sprite};
use dna::build::{build_creature, decode};
use dna::chain::Dna;
use ln_core::{bucket_of, ActionId, ColorRange, Layer, LayerGroup, Lod, Render, Rgba8, Transform2, Vec2};
use stats::Sex;

// ---- helpers ------------------------------------------------------------------------------------

/// Builds a creature in a bare World (no App, no systems) and returns its entity.
fn build(world: &mut World, dna: Dna, sex: Sex) -> Entity {
    let mut queue = CommandQueue::default();
    let e = {
        let mut cmd = Commands::new(&mut queue, world);
        build_creature(&mut cmd, dna, sex, Vec2::ZERO, 0.0)
    };
    queue.apply(world);
    e
}

/// The mother and father DNA of a type, by name. Panics when the type has no species files.
fn parents(name: &str) -> (Dna, Dna) {
    species_of(name).expect("the type has species files").expect("the species files load")
}

// ---- K1 -----------------------------------------------------------------------------------------

/// K1: load_types gives the five names in order, and both species files of each load.
#[test]
fn k1_the_list_is_complete() {
    let types = load_types().expect("creatures.ron loads");
    let names: Vec<&str> = types.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["minnow", "carp", "pike", "snail", "crayfish"]);
    for t in &types {
        assert!(matches!(species_of(&t.name), Some(Ok(_))), "{}: both species files load", t.name);
    }
    assert!(species_of("dragon").is_none(), "an unknown name has no species");
}

// ---- K2 -----------------------------------------------------------------------------------------

/// K2: own_actions comes from the DNA: the minnow's advertisers plus Wander and Idle; the pike's likewise.
#[test]
fn k2_own_actions_come_from_the_dna() {
    let (minnow, _) = parents("minnow");
    let (pike, _) = parents("pike");
    let ids = |v: Vec<ActionId>| v.iter().map(|a| a.0).collect::<Vec<u16>>();
    // Minnow: eat 2, flee 4, socialize 6, toilet 7, sleep 8; with wander 0 and idle 1.
    assert_eq!(ids(own_actions(&minnow)), vec![0, 1, 2, 4, 6, 7, 8]);
    // Pike: attack 3, socialize 6, toilet 7, sleep 8; no Eat advertiser.
    assert_eq!(ids(own_actions(&pike)), vec![0, 1, 3, 6, 7, 8]);
}

// ---- K3 -----------------------------------------------------------------------------------------

fn one_px(r: u8, g: u8, b: u8, a: u8) -> Sprite {
    Sprite { side: 1, px: vec![[r, g, b, a]] }
}

/// K3: multiply follows its formula. White gives the colour, black stays black, a grey pixel gives the exact
/// product (rounded), and alpha is unchanged.
#[test]
fn k3_multiply_follows_its_formula() {
    let c = Rgba8::new(200, 90, 30, 255);
    assert_eq!(multiply(&one_px(255, 255, 255, 255), c).px[0], [200, 90, 30, 255], "white takes the colour");
    assert_eq!(multiply(&one_px(0, 0, 0, 255), c).px[0], [0, 0, 0, 255], "black stays black");
    // 128 x 200 / 255 = 100.39 -> 100; 128 x 90 / 255 = 45.18 -> 45; 128 x 30 / 255 = 15.06 -> 15.
    assert_eq!(multiply(&one_px(128, 128, 128, 255), c).px[0], [100, 45, 15, 255], "a grey gives the product");
    // Alpha unchanged, also when the pixel is half transparent.
    assert_eq!(multiply(&one_px(128, 128, 128, 77), c).px[0][3], 77, "alpha is kept");
}

// ---- K4 -----------------------------------------------------------------------------------------

/// K4: each LOD has the right texture, for all five creatures. Levels 3 and 2 are the 32 x 32 sprite, level 1 is the
/// 16 x 16 sprite, level 0 is the 4 x 4 sprite in
/// the middle of a transparent 8 x 8 frame.
#[test]
fn k4_each_lod_has_the_right_texture() {
    for t in load_types().expect("creatures.ron loads") {
        let full = sprite(&t.name, 0).expect("32 x 32 sprite");
        assert_eq!(full.side, 32, "{}: the sprite is 32 x 32", t.name);
        assert_eq!(at_lod(&t.name, 0, Lod(3)).expect("level 3"), full, "{}: level 3 is the sprite", t.name);
        assert_eq!(at_lod(&t.name, 0, Lod(2)).expect("level 2"), full, "{}: level 2 is the sprite", t.name);
        let small = at_lod(&t.name, 0, Lod(1)).expect("level 1");
        assert_eq!(small.side, 16, "{}: level 1 is 16 x 16", t.name);
        assert_eq!(small.px.len(), 256, "{}: level 1 has 256 texels", t.name);
        let tiny = at_lod(&t.name, 0, Lod(0)).expect("level 0");
        assert_eq!((tiny.side, tiny.px.len()), (8, 64), "{}: level 0 is an 8 x 8 frame", t.name);
        let solid: Vec<(usize, usize)> = (0..64).filter(|i| tiny.px[*i][3] > 0).map(|i| (i % 8, i / 8)).collect();
        assert!(!solid.is_empty(), "{}: level 0 has pixels", t.name);
        assert!(solid.iter().all(|(x, y)| (2..6).contains(x) && (2..6).contains(y)), "{}: only the middle 4 x 4 is drawn", t.name);
    }
    assert!(at_lod("dragon", 0, Lod(3)).is_none(), "an unknown name has no texture");
}

// ---- K5 -----------------------------------------------------------------------------------------

/// K5: every listed sprite loads: each 32 x 32 file decodes, is square, and its side is a multiple of 4; each 16 x 16
/// and 4 x 4 file decodes and is square with its side. The file count matches the type's `sprites`. Gene 7 of 3 variants picks
/// number 1.
#[test]
fn k5_every_listed_sprite_loads() {
    for t in load_types().expect("creatures.ron loads") {
        assert_eq!(creatures::variants(&t.name), t.sprites, "{}: file count matches creatures.ron", t.name);
        for v in 0..t.sprites {
            let s = sprite(&t.name, v).unwrap_or_else(|| panic!("{}_{v}.png decodes", t.name));
            assert_eq!(s.px.len(), (s.side * s.side) as usize, "{}_{v}.png is square", t.name);
            assert_eq!(s.side % 4, 0, "{}_{v}.png side is a multiple of 4", t.name);
            let small = at_lod(&t.name, v, Lod(1)).unwrap_or_else(|| panic!("{}_{v}_16.png decodes", t.name));
            assert_eq!(small.px.len(), 256, "{}_{v}_16.png is square", t.name);
            assert_eq!(small.side, 16, "{}_{v}_16.png is 16 x 16", t.name);
            let tiny = at_lod(&t.name, v, Lod(0)).unwrap_or_else(|| panic!("{}_{v}_4.png decodes", t.name));
            assert_eq!(tiny.side, 8, "{}_{v}_4.png is 4 x 4, framed to 8", t.name);
        }
    }
    assert_eq!(variant(7, 3), 1, "gene 7 of 3 variants picks number 1");
    assert_eq!(variant(7, 0), 0, "no variants: 0");
}

// ---- K9 -----------------------------------------------------------------------------------------

/// One row of table 2.4: the observer's advertiser (by action id) or its danger, and the animals the row names.
enum Look {
    Action(u16),
    Danger,
}

struct Row {
    observer: &'static str,
    look: Look,
    names: &'static [&'static str],
}

const EAT: u16 = 2;
const ATTACK: u16 = 3;
const FLEE: u16 = 4;
const SOCIALIZE: u16 = 6;

/// Table 2.4: what each animal looks for. Only rows with an animal name; food rows (algae, corpse, poop) name no animal.
const ROWS: [Row; 14] = [
    // Minnow: blue socialize, crimson flee on Higher; dark green eat on Lower.
    Row { observer: "minnow", look: Look::Action(SOCIALIZE), names: &["minnow"] },
    Row { observer: "minnow", look: Look::Action(FLEE), names: &["pike"] },
    Row { observer: "minnow", look: Look::Action(EAT), names: &[] },
    // Carp: orange socialize and crimson danger on Higher; dark green eat on Lower.
    Row { observer: "carp", look: Look::Action(SOCIALIZE), names: &["carp"] },
    Row { observer: "carp", look: Look::Danger, names: &["pike"] },
    Row { observer: "carp", look: Look::Action(EAT), names: &[] },
    // Pike: blue attack and crimson socialize on Higher.
    Row { observer: "pike", look: Look::Action(ATTACK), names: &["minnow"] },
    Row { observer: "pike", look: Look::Action(SOCIALIZE), names: &["pike"] },
    // Snail: anything dark eat, yellow-lime socialize, red-orange danger on Lower.
    Row { observer: "snail", look: Look::Action(EAT), names: &[] },
    Row { observer: "snail", look: Look::Action(SOCIALIZE), names: &["snail"] },
    Row { observer: "snail", look: Look::Danger, names: &["crayfish"] },
    // Crayfish: yellow-lime attack, anything dark eat, red-orange socialize on Lower.
    Row { observer: "crayfish", look: Look::Action(ATTACK), names: &["snail"] },
    Row { observer: "crayfish", look: Look::Action(EAT), names: &[] },
    Row { observer: "crayfish", look: Look::Action(SOCIALIZE), names: &["crayfish"] },
];

/// The layer group and colour range of a row, from one parent's DNA.
fn range_of(dna: &Dna, look: &Look) -> (LayerGroup, ColorRange) {
    let d = decode(dna);
    let (group, g_hue, g_min, g_max, g_grey) = match look {
        Look::Action(tag) => {
            let (_, g) = d.advertisers.iter().find(|(t, _)| t == tag).expect("the advertiser exists");
            (g.group.expect("the advertiser looks for a colour"), g.hue, g.val_min, g.val_max, g.grey)
        }
        Look::Danger => {
            let (_, g) = d.dangers.first().expect("the danger exists");
            (g.group, g.hue, g.val_min, g.val_max, g.grey)
        }
    };
    (group, ColorRange { hue: g_hue, val_min: g_min, val_max: g_max, include_grey: g_grey })
}

/// The colour a corpse gets: half per channel (sim's darkened).
fn corpse_of(c: Rgba8) -> Rgba8 {
    Rgba8::new(c.r / 2, c.g / 2, c.b / 2, c.a)
}

/// K9: the species files follow the palette. For both sexes and both parent files, each animal's bucket and layer are in
/// the range of every row of table 2.4 that names it, and in no other row. Its corpse is in the snail's Eat range.
#[test]
fn k9_species_files_follow_the_palette() {
    let types = load_types().expect("creatures.ron loads");
    let mut world = World::new();

    // Every creature of every type, for both sexes, each built from either parent file.
    struct Animal {
        name: String,
        bucket: u8,
        group: LayerGroup,
        colour: Rgba8,
    }
    let mut animals: Vec<Animal> = Vec::new();
    for t in &types {
        let (mother, father) = parents(&t.name);
        for dna in [&mother, &father] {
            for sex in [Sex::Female, Sex::Male] {
                let e = build(&mut world, dna.clone(), sex);
                let r = *world.get::<Render>(e).expect("render");
                let layer: Layer = world.get::<Transform2>(e).expect("transform").layer;
                animals.push(Animal { name: t.name.clone(), bucket: r.bucket(), group: layer.group(), colour: r.color() });
            }
        }
    }
    assert_eq!(animals.len(), 20, "five types, two sexes, two parent files");

    let mut rows_checked = 0;
    for row in &ROWS {
        let (m, f) = parents(row.observer);
        for observer_dna in [&m, &f] {
            let (group, range) = range_of(observer_dna, &row.look);
            let mask = range.to_mask();
            for a in &animals {
                let inside = group == a.group && mask.contains(a.bucket);
                let named = row.names.contains(&a.name.as_str());
                assert_eq!(
                    inside, named,
                    "{} row {} (group {:?}): animal {} bucket {} group {:?} inside={inside}, named={named}",
                    row.observer,
                    match row.look {
                        Look::Action(t) => format!("action {t}"),
                        Look::Danger => "danger".to_string(),
                    },
                    group,
                    a.name,
                    a.bucket,
                    a.group,
                );
            }
            rows_checked += 1;
        }
    }
    assert_eq!(rows_checked, 28, "every row checked for both parent files");

    // The snail's corpse is in its Eat range: half as bright, on Lower.
    let (snail_m, snail_f) = parents("snail");
    for snail_dna in [&snail_m, &snail_f] {
        let (eat_group, eat) = range_of(snail_dna, &Look::Action(EAT));
        assert_eq!(eat_group, LayerGroup::Lower, "the snail eats on Lower");
        for a in animals.iter().filter(|a| a.name == "snail") {
            let corpse_bucket = bucket_of(corpse_of(a.colour));
            assert!(eat.to_mask().contains(corpse_bucket), "the corpse bucket {corpse_bucket} is in the snail's Eat range");
        }
    }
}
