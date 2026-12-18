//! Level of detail: four texel sizes of the world grid. Level 0 is the coarsest (8 x 8 cells per
//! texel), level 3 the finest (1 cell per texel). The windows and storage live in the lod crate.

use bevy_math::IVec2;
use serde::{Deserialize, Serialize};

use crate::grid::TexRect;

/// A texture level, 0 = coarsest (8 x 8 cells) ... 3 = finest (1 cell).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Lod(pub u8);

impl Lod {
    pub const L0: Lod = Lod(0);
    pub const L1: Lod = Lod(1);
    pub const L2: Lod = Lod(2);
    pub const L3: Lod = Lod(3);
    pub const ALL: [Lod; 4] = [Lod::L0, Lod::L1, Lod::L2, Lod::L3];

    /// 3 - lod: how many bits a cell coordinate shifts to become a texel coordinate.
    pub const fn shift(self) -> u32 {
        3 - self.0 as u32
    }

    /// Cells along one side of a texel: 1 << shift.
    pub const fn cells_per_texel(self) -> u32 {
        1 << self.shift()
    }

    /// The next coarser level, if any.
    pub const fn coarser(self) -> Option<Lod> {
        if self.0 == 0 { None } else { Some(Lod(self.0 - 1)) }
    }

    /// The next finer level, if any.
    pub const fn finer(self) -> Option<Lod> {
        if self.0 >= 3 { None } else { Some(Lod(self.0 + 1)) }
    }

    /// Texel containing a cell: cell >> shift (floors negatives).
    pub fn texel_of(self, cell: IVec2) -> IVec2 {
        cell >> self.shift()
    }

    /// The cells a texel covers.
    pub fn texel_rect(self, texel: IVec2) -> TexRect {
        let n = self.cells_per_texel() as i32;
        let x0 = texel.x * n;
        let y0 = texel.y * n;
        TexRect {
            x0,
            y0,
            x1: x0 + n,
            y1: y0 + n,
        }
    }
}
