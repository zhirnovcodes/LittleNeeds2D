//! creatures crate: the five creature types of the pond (names, titles, descriptions), their species files, and their
//! sprites with the texture LOD levels. A small data crate: no systems and no plugin. See README.md.

use actions::ids::IDLE;
use dna::build::decode;
use dna::chain::{signature, Dna};
use dna::species::{load_species, DnaError, SpeciesId};
use ln_core::{ActionId, Lod, Rgba8};
use serde::{Deserialize, Serialize};

const TYPES_RON: &str = include_str!("../assets/creatures.ron");

/// One creature type, as listed in assets/creatures.ron.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CreatureType {
    /// Also the sprite prefix (pike_0.png) and the species file prefix.
    pub name: String,
    pub title: String,
    pub description: String,
    /// Number of sprite variants; the sprite gene picks one (see variant).
    pub sprites: u16,
}

/// The five types, in display order.
pub fn load_types() -> Result<Vec<CreatureType>, DnaError> {
    ron::from_str(TYPES_RON).map_err(|e| DnaError { field: "creatures.ron".into(), msg: e.to_string() })
}

/// The species files of each type, in the order of load_types (the index is the SpeciesId of its Dna).
const SPECIES: [(&str, &str, &str); 5] = [
    (
        "minnow",
        include_str!("../../sim/assets/species/minnow_mother.ron"),
        include_str!("../../sim/assets/species/minnow_father.ron"),
    ),
    (
        "carp",
        include_str!("../../sim/assets/species/carp_mother.ron"),
        include_str!("../../sim/assets/species/carp_father.ron"),
    ),
    (
        "pike",
        include_str!("../../sim/assets/species/pike_mother.ron"),
        include_str!("../../sim/assets/species/pike_father.ron"),
    ),
    (
        "snail",
        include_str!("../../sim/assets/species/snail_mother.ron"),
        include_str!("../../sim/assets/species/snail_father.ron"),
    ),
    (
        "crayfish",
        include_str!("../../sim/assets/species/crayfish_mother.ron"),
        include_str!("../../sim/assets/species/crayfish_father.ron"),
    ),
];

/// Mother and father DNA of a type, from sim's species files (include_str!). Both must have the same chain
/// signature, as the sim checks them. Err names the file that fails.
pub fn species_of(name: &str) -> Option<Result<(Dna, Dna), DnaError>> {
    let (id, (_, mother, father)) = SPECIES.iter().enumerate().find(|(_, (n, _, _))| *n == name)?;
    Some(parents(SpeciesId(id as u16), mother, father))
}

fn parents(id: SpeciesId, mother: &str, father: &str) -> Result<(Dna, Dna), DnaError> {
    let m = load_species(mother).map_err(|e| DnaError { field: format!("mother: {}", e.field), msg: e.msg })?.with_species(id);
    let f = load_species(father).map_err(|e| DnaError { field: format!("father: {}", e.field), msg: e.msg })?.with_species(id);
    if signature(&m) != signature(&f) {
        return Err(DnaError { field: "father".into(), msg: "its chain signature differs from the mother's".into() });
    }
    Ok((m, f))
}

/// The actions a species uses: the actions of its advertisers, plus Wander and Idle. Read from the DNA, sorted by id,
/// each once. (Attack's Eat on the corpse is not an advertiser, so the pike's list has no Eat.)
pub fn own_actions(dna: &Dna) -> Vec<ActionId> {
    let mut v: Vec<ActionId> = decode(dna).advertisers.iter().map(|(tag, _)| ActionId(*tag)).collect();
    v.push(ActionId::WANDER);
    v.push(IDLE);
    v.sort_by_key(|a| a.0);
    v.dedup();
    v
}

/// Square RGBA image, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Sprite {
    pub side: u32,
    pub px: Vec<[u8; 4]>,
}

/// The sprite file of one variant, built in with include_bytes!. None when there is no such file.
fn file(name: &str, variant: u16) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match (name, variant) {
        ("minnow", 0) => &include_bytes!("../assets/sprites/minnow_0.png")[..],
        ("carp", 0) => &include_bytes!("../assets/sprites/carp_0.png")[..],
        ("pike", 0) => &include_bytes!("../assets/sprites/pike_0.png")[..],
        ("snail", 0) => &include_bytes!("../assets/sprites/snail_0.png")[..],
        ("crayfish", 0) => &include_bytes!("../assets/sprites/crayfish_0.png")[..],
        _ => return None,
    };
    Some(bytes)
}

/// The 16 x 16 file of one variant (LOD 1), built in with include_bytes!. None when there is no such file.
fn file_16(name: &str, variant: u16) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match (name, variant) {
        ("minnow", 0) => &include_bytes!("../assets/sprites/minnow_0_16.png")[..],
        ("carp", 0) => &include_bytes!("../assets/sprites/carp_0_16.png")[..],
        ("pike", 0) => &include_bytes!("../assets/sprites/pike_0_16.png")[..],
        ("snail", 0) => &include_bytes!("../assets/sprites/snail_0_16.png")[..],
        ("crayfish", 0) => &include_bytes!("../assets/sprites/crayfish_0_16.png")[..],
        _ => return None,
    };
    Some(bytes)
}

/// The 4 x 4 file of one variant (LOD 0), built in with include_bytes!. None when there is no such file.
fn file_4(name: &str, variant: u16) -> Option<&'static [u8]> {
    let bytes: &'static [u8] = match (name, variant) {
        ("minnow", 0) => &include_bytes!("../assets/sprites/minnow_0_4.png")[..],
        ("carp", 0) => &include_bytes!("../assets/sprites/carp_0_4.png")[..],
        ("pike", 0) => &include_bytes!("../assets/sprites/pike_0_4.png")[..],
        ("snail", 0) => &include_bytes!("../assets/sprites/snail_0_4.png")[..],
        ("crayfish", 0) => &include_bytes!("../assets/sprites/crayfish_0_4.png")[..],
        _ => return None,
    };
    Some(bytes)
}

/// How many variants a type has: the files 0, 1, ... that exist. 0 for an unknown name.
pub fn variants(name: &str) -> u16 {
    (0u16..).take_while(|&v| file(name, v).is_some()).count() as u16
}

/// The variant a gene picks: gene % variants (0 when there are none).
pub fn variant(gene: u16, variants: u16) -> u16 {
    if variants == 0 { 0 } else { gene % variants }
}

/// Decodes a PNG to a square RGBA8 image. Greys and RGB get alpha 255. None when it does not decode or is not square.
fn decode_png(bytes: &[u8]) -> Option<Sprite> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.width != info.height {
        return None;
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return None,
    };
    let count = (info.width * info.height) as usize;
    let px = buf.get(..count * channels)?
        .chunks_exact(channels)
        .map(|c| match channels {
            1 => [c[0], c[0], c[0], 255],
            2 => [c[0], c[0], c[0], c[1]],
            3 => [c[0], c[1], c[2], 255],
            _ => [c[0], c[1], c[2], c[3]],
        })
        .collect();
    Some(Sprite { side: info.width, px })
}

/// The sprite of a type for a gene: the 32 x 32 file the gene picks. None for an unknown name.
pub fn sprite(name: &str, gene: u16) -> Option<Sprite> {
    let n = variants(name);
    if n == 0 {
        return None;
    }
    decode_png(file(name, variant(gene, n))?)
}

/// The sprite in the middle of a transparent frame of twice its side: drawn over the same body it looks half as large.
fn framed(s: &Sprite) -> Sprite {
    let side = s.side * 2;
    let edge = s.side / 2;
    let mut px = vec![[0; 4]; (side * side) as usize];
    for y in 0..s.side {
        for x in 0..s.side {
            px[((y + edge) * side + x + edge) as usize] = s.px[(y * s.side + x) as usize];
        }
    }
    Sprite { side, px }
}

/// Multiply tint: each colour channel becomes pixel × colour / 255, rounded. White takes the colour, black stays black.
/// Alpha is kept.
pub fn multiply(s: &Sprite, c: Rgba8) -> Sprite {
    let m = |x: u8, k: u8| ((x as u32 * k as u32 + 127) / 255) as u8;
    let px = s.px.iter().map(|p| [m(p[0], c.r), m(p[1], c.g), m(p[2], c.b), p[3]]).collect();
    Sprite { side: s.side, px }
}

/// The texture of a creature at a LOD level: 3 and 2 the 32 x 32 sprite, 1 the 16 x 16 sprite, 0 the 4 x 4 one in the middle
/// of an 8 x 8 frame, so it covers half the body's width (files of their own, the same variant the gene picks). None for an unknown name.
pub fn at_lod(name: &str, gene: u16, lod: Lod) -> Option<Sprite> {
    let n = variants(name);
    if n == 0 {
        return None;
    }
    let v = variant(gene, n);
    match lod.0 {
        0 => decode_png(file_4(name, v)?).map(|s| framed(&s)),
        1 => decode_png(file_16(name, v)?),
        _ => decode_png(file(name, v)?),
    }
}
