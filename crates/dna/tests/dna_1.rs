//! DNA-1: after a one-chunk camera move, the DNA map updated in place (DnaMap::update with the new column exposed) holds
//! the same samples in the same texels as a map built fresh at the new camera. Pure calls, LOD on, a 512 x 512 world at
//! zoom 8, the camera moving 64 cells right (chunk 4 to chunk 5). No App, so 0 frames.

use bevy_ecs::prelude::World;
use bevy_math::Vec2;
use ln_core::{IVec2, Lod};
use lod::{ChunksExposed, LodSettings, LodState, Viewport};
use maps::grid::{TexRect, WorldSize};
use maps::CollisionLayer;
use dna::world::DnaMap;

/// The state at a camera x (metres); y stays at 25.6 m (cell 256). One metre is 10 cells.
fn state_at(x: f32) -> LodState {
    let s = LodSettings { enabled: true, ..LodSettings::default() };
    let vp = Viewport { centre: Vec2::new(x, 25.6), size_m: Vec2::ZERO, zoom: 8.0 };
    LodState::build(&s, WorldSize { w: 512, h: 512 }, &vp)
}

/// DNA-1: the in-place update equals a fresh map at the new camera, at every texel of every level's window.
#[test]
fn dna_1_one_chunk_move_matches_a_full_rebuild() {
    let before = state_at(25.6);
    let after = state_at(32.0);
    // The move is one chunk right, so the level-3 window gains one column of chunks on its right edge.
    let (old, new) = (before.window_rect(Lod::L3), after.window_rect(Lod::L3));
    assert!(new.x1 > old.x1 && new.x0 > old.x0, "the window moved right by one chunk");
    let exposed = [ChunksExposed { lod: Lod::L3, rect: TexRect { x0: old.x1, y0: new.y0, x1: new.x1, y1: new.y1 } }];

    // Samples on a spread of squares, including some in the newly exposed column.
    let donor = World::new().spawn_empty().id();
    let squares: Vec<TexRect> = (0..30)
        .map(|i| {
            let (x0, y0) = ((i * 53) % 500, (i * 97) % 500);
            TexRect { x0, y0, x1: x0 + 3, y1: y0 + 3 }
        })
        .collect();

    let mut inplace = DnaMap::new(&before);
    inplace.rebuild(&before);
    for r in &squares {
        inplace.stamp(&before, donor, *r, CollisionLayer::Ground, 1_000).expect("stamped");
    }
    inplace.update(&after, &exposed);

    let mut fresh = DnaMap::new(&after);
    for r in &squares {
        fresh.stamp(&after, donor, *r, CollisionLayer::Ground, 1_000).expect("stamped");
    }

    let mut compared = 0;
    for lod in Lod::ALL {
        let w = after.window_rect(lod);
        if w.is_empty() {
            continue;
        }
        let k = lod.shift();
        for ty in (w.y0 >> k)..(w.y1 >> k) {
            for tx in (w.x0 >> k)..(w.x1 >> k) {
                let t = IVec2::new(tx, ty);
                let a: Vec<TexRect> = inplace.samples_in(CollisionLayer::Ground, lod, t).map(|s| s.rect).collect();
                let b: Vec<TexRect> = fresh.samples_in(CollisionLayer::Ground, lod, t).map(|s| s.rect).collect();
                assert_eq!(a, b, "DNA-1: level {} texel {t}", lod.0);
                compared += a.len();
            }
        }
    }
    assert!(compared > 0, "DNA-1: some samples are in the windows");
}
