use serde::{Deserialize, Serialize};

/// Four pseudo-heights in two groups. Ground and Crowd are the collision layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum Layer {
    Ground = 0,
    LowerGrass = 1,
    Crowd = 2,
    HigherGrass = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayerGroup {
    Lower,
    Higher,
}

impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Ground, Layer::LowerGrass, Layer::Crowd, Layer::HigherGrass];
    pub const COLLISION: [Layer; 2] = [Layer::Ground, Layer::Crowd];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn from_index(i: u8) -> Option<Layer> {
        match i {
            0 => Some(Layer::Ground),
            1 => Some(Layer::LowerGrass),
            2 => Some(Layer::Crowd),
            3 => Some(Layer::HigherGrass),
            _ => None,
        }
    }

    pub const fn group(self) -> LayerGroup {
        match self {
            Layer::Ground | Layer::LowerGrass => LayerGroup::Lower,
            _ => LayerGroup::Higher,
        }
    }

    pub const fn is_grass(self) -> bool {
        matches!(self, Layer::LowerGrass | Layer::HigherGrass)
    }

    pub const fn is_collision(self) -> bool {
        matches!(self, Layer::Ground | Layer::Crowd)
    }
}

impl LayerGroup {
    pub const fn base(self) -> Layer {
        match self {
            LayerGroup::Lower => Layer::Ground,
            LayerGroup::Higher => Layer::Crowd,
        }
    }

    pub const fn grass(self) -> Layer {
        match self {
            LayerGroup::Lower => Layer::LowerGrass,
            LayerGroup::Higher => Layer::HigherGrass,
        }
    }
}
