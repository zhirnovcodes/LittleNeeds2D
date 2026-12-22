//! Gene impls: component ⇄ Mat4 for every kind, with its 16-element layout. Each gene struct holds readable
//! fields (serde, so species RON files use them directly); to_mat packs them, from_mat unpacks them.
//! Encodings: Pick values are whole numbers stored as floats. Optional floats use -1 for "none".

use bevy_math::Mat4;
use ln_core::{Curve, HueSpan, Layer, LayerGroup, Rgba8};
use maps::CollisionMask;
use serde::{Deserialize, Serialize};
use stats::{StatKind, StatRates};
use vision::Groups;

use crate::chain::{pad, ChainKind, Elem};
pub use crate::chain::Gene;

const fn r(min: f32, max: f32) -> Elem {
    Elem::Real { min, max }
}
const fn p(n: u16) -> Elem {
    Elem::Pick { n }
}
const fn fixed(n: u16) -> Elem {
    Elem::Fixed { n }
}

/// A body's layer from its gene: Ground or Crowd only (creatures never live on a grass layer). A grass value, which
/// only an old file can hold, goes to the collision layer of its group.
pub fn body_layer(v: f32) -> Layer {
    match Layer::from_index(pick(v, 4) as u8).unwrap_or(Layer::Ground) {
        Layer::LowerGrass => Layer::Ground,
        Layer::HigherGrass => Layer::Crowd,
        l => l,
    }
}

const STATS: [StatKind; 7] = [
    StatKind::Satiety,
    StatKind::Energy,
    StatKind::Safety,
    StatKind::Health,
    StatKind::Comfort,
    StatKind::Social,
    StatKind::Toilet,
];

/// Packs up to 16 floats into a matrix, zero-filling the rest.
pub fn pack(v: &[f32]) -> Mat4 {
    assert!(v.len() <= 16);
    let mut a = [0.0f32; 16];
    a[..v.len()].copy_from_slice(v);
    Mat4::from_cols_array(&a)
}

/// Pick index: the nearest whole number in 0..n.
pub fn pick(v: f32, n: u16) -> u16 {
    (v.round().max(0.0) as u16).min(n.max(1) - 1)
}

fn enc_opt(v: Option<f32>) -> f32 {
    v.unwrap_or(-1.0)
}

fn dec_opt(v: f32) -> Option<f32> {
    if v < 0.0 { None } else { Some(v) }
}

fn rgba_f(c: Rgba8) -> [f32; 4] {
    [c.r as f32, c.g as f32, c.b as f32, c.a as f32]
}

fn rgba_from(f: &[f32]) -> Rgba8 {
    let b = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    Rgba8::new(b(f[0]), b(f[1]), b(f[2]), b(f[3]))
}

fn stat_at(i: f32) -> StatKind {
    STATS[pick(i, 7) as usize]
}

/// Colour range repair shared by advertisers and dangers: hue is none (-1) or a span; with no hue the grey
/// column must be on; values ordered. f: hue_min, hue_max, val_min, val_max, grey at the given indices.
fn repair_colour(f: &mut [f32; 16], at: usize) {
    if f[at] < 0.0 {
        f[at + 1] = -1.0;
    } else {
        f[at] = f[at].min(1535.0);
        if f[at + 1] < 0.0 {
            f[at + 1] = f[at];
        }
        f[at + 1] = f[at + 1].min(1535.0);
    }
    if f[at + 2] > f[at + 3] {
        f.swap(at + 2, at + 3);
    }
    if f[at] < 0.0 && pick(f[at + 4], 2) == 0 {
        f[at + 4] = 1.0;
    }
}

// ---- bio, body, vision, render, rates -----------------------------------------------------------

/// Bio and Transform2: speeds, metabolism, recovery, the body size in texels and the layer (Fixed: a species trait,
/// never mutated; Ground or Crowd, see body_layer).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BioGene {
    pub max_speed: f32,
    pub metabolism: f32,
    pub recovery: f32,
    pub size: f32,
    pub layer: Layer,
}

impl Gene for BioGene {
    const KIND: ChainKind = ChainKind::Bio;
    const LAYOUT: [Elem; 16] = pad([r(0.1, 5.0), r(0.2, 3.0), r(0.2, 3.0), r(1.0, 60.0), fixed(4)]);
    fn to_mat(&self) -> Mat4 {
        pack(&[self.max_speed, self.metabolism, self.recovery, self.size, self.layer.index() as f32])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            max_speed: f[0],
            metabolism: f[1],
            recovery: f[2],
            size: f[3],
            layer: body_layer(f[4]),
        }
    }
}

/// Which collision layers a body fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cover {
    Ground,
    Crowd,
    Both,
}

impl Cover {
    pub fn mask(self) -> CollisionMask {
        match self {
            Cover::Ground => CollisionMask::GROUND,
            Cover::Crowd => CollisionMask::CROWD,
            Cover::Both => CollisionMask::BOTH,
        }
    }
    fn index(self) -> f32 {
        match self {
            Cover::Ground => 0.0,
            Cover::Crowd => 1.0,
            Cover::Both => 2.0,
        }
    }
    fn from_index(i: f32) -> Self {
        match pick(i, 3) {
            0 => Cover::Ground,
            1 => Cover::Crowd,
            _ => Cover::Both,
        }
    }
}

/// RigidBody and Dynamic: density, the layers it fills, inertia and friction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyGene {
    pub density: f32,
    pub cover: Cover,
    pub inertia: f32,
    pub friction: f32,
}

impl Gene for BodyGene {
    const KIND: ChainKind = ChainKind::Body;
    const LAYOUT: [Elem; 16] = pad([r(0.1, 10.0), p(3), r(0.5, 5.0), r(0.5, 5.0)]);
    fn to_mat(&self) -> Mat4 {
        pack(&[self.density, self.cover.index(), self.inertia, self.friction])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { density: f[0], cover: Cover::from_index(f[1]), inertia: f[2], friction: f[3] }
    }
}

/// Which layer groups the eyes read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sees {
    Lower,
    Higher,
    Both,
}

impl Sees {
    pub fn groups(self) -> Groups {
        match self {
            Sees::Lower => Groups::Lower,
            Sees::Higher => Groups::Higher,
            Sees::Both => Groups::Both,
        }
    }
}

/// NearSightedVision: the circle radius in texels and the groups read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisionGene {
    pub range: u16,
    pub sees: Sees,
    /// Cells of the LongRangeVision, 0 to 400. Built only when it is larger than range.
    #[serde(default)]
    pub long_range: u16,
}

impl Gene for VisionGene {
    const KIND: ChainKind = ChainKind::Vision;
    const LAYOUT: [Elem; 16] = pad([r(5.0, 60.0), p(3), r(0.0, 400.0)]);
    fn to_mat(&self) -> Mat4 {
        let s = match self.sees {
            Sees::Lower => 0.0,
            Sees::Higher => 1.0,
            Sees::Both => 2.0,
        };
        pack(&[self.range as f32, s, self.long_range as f32])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        let sees = match pick(f[1], 3) {
            0 => Sees::Lower,
            1 => Sees::Higher,
            _ => Sees::Both,
        };
        let long_range = f[2].round().clamp(0.0, 400.0) as u16;
        Self { range: f[0].round().max(0.0) as u16, sees, long_range }
    }
}

/// Render: the display colour, and the look variant (sprite) the game draws later.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderGene {
    pub color: Rgba8,
    /// Chosen fresh for every child: never mixed.
    #[serde(default)]
    pub sprite: u16,
}

impl Gene for RenderGene {
    const KIND: ChainKind = ChainKind::Render;
    const LAYOUT: [Elem; 16] = pad([r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), Elem::Choice]);
    fn to_mat(&self) -> Mat4 {
        let c = rgba_f(self.color);
        pack(&[c[0], c[1], c[2], c[3], self.sprite as f32])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { color: rgba_from(&f), sprite: f[4].round().clamp(0.0, 65535.0) as u16 }
    }
}

/// StatRates: per-second rates and thresholds (the starve curve is its own chain).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatRatesGene {
    pub safety_recover: f32,
    pub social_decay: f32,
    pub toilet_fill: f32,
    pub toilet_per_bite: f32,
    pub health_regen: f32,
    pub starve_below: f32,
    pub lonely_below: f32,
    pub lonely_health_loss: f32,
}

impl StatRatesGene {
    /// The stats crate's rates, with the starve curve from its own chain.
    pub fn to_rates(&self, starve_curve: Curve) -> StatRates {
        StatRates {
            safety_recover: self.safety_recover,
            social_decay: self.social_decay,
            toilet_fill: self.toilet_fill,
            toilet_per_bite: self.toilet_per_bite,
            health_regen: self.health_regen,
            starve_below: self.starve_below,
            starve_curve,
            lonely_below: self.lonely_below,
            lonely_health_loss: self.lonely_health_loss,
        }
    }
}

impl Gene for StatRatesGene {
    const KIND: ChainKind = ChainKind::StatRates;
    const LAYOUT: [Elem; 16] = pad([
        r(0.0, 20.0),
        r(0.0, 20.0),
        r(0.0, 20.0),
        r(0.0, 20.0),
        r(0.0, 20.0),
        r(0.0, 100.0),
        r(0.0, 100.0),
        r(0.0, 20.0),
    ]);
    fn to_mat(&self) -> Mat4 {
        pack(&[
            self.safety_recover,
            self.social_decay,
            self.toilet_fill,
            self.toilet_per_bite,
            self.health_regen,
            self.starve_below,
            self.lonely_below,
            self.lonely_health_loss,
        ])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            safety_recover: f[0],
            social_decay: f[1],
            toilet_fill: f[2],
            toilet_per_bite: f[3],
            health_regen: f[4],
            starve_below: f[5],
            lonely_below: f[6],
            lonely_health_loss: f[7],
        }
    }
}

/// Start values of the seven stats.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartStatsGene {
    pub satiety: f32,
    pub energy: f32,
    pub safety: f32,
    pub health: f32,
    pub comfort: f32,
    pub social: f32,
    pub toilet: f32,
}

impl StartStatsGene {
    pub fn to_array(&self) -> [f32; 7] {
        [self.satiety, self.energy, self.safety, self.health, self.comfort, self.social, self.toilet]
    }
}

impl Gene for StartStatsGene {
    const KIND: ChainKind = ChainKind::StartStats;
    const LAYOUT: [Elem; 16] = pad([r(0.0, 100.0), r(0.0, 100.0), r(0.0, 100.0), r(0.0, 100.0), r(0.0, 100.0), r(0.0, 100.0), r(0.0, 100.0)]);
    fn to_mat(&self) -> Mat4 {
        pack(&self.to_array())
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { satiety: f[0], energy: f[1], safety: f[2], health: f[3], comfort: f[4], social: f[5], toilet: f[6] }
    }
}

// ---- curves -------------------------------------------------------------------------------------

/// Eight (x, y) points: x in 0..=100, y in 0..=1. Shorter curves repeat their last point.
const CURVE_LAYOUT: [Elem; 16] = [
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
    r(0.0, 100.0),
    r(0.0, 1.0),
];

fn curve_to_mat(c: &Curve) -> Mat4 {
    let pts = c.points();
    let last = *pts.last().expect("a curve has points");
    let mut f = [0.0f32; 16];
    for i in 0..8 {
        let (x, y) = pts.get(i).copied().unwrap_or(last);
        f[2 * i] = x;
        f[2 * i + 1] = y;
    }
    Mat4::from_cols_array(&f)
}

/// Drops the repeated padding. Falls back to a straight line if what is left is not a valid curve.
fn curve_from_mat(f: &[f32; 16]) -> Curve {
    let mut kept: Vec<(f32, f32)> = Vec::with_capacity(8);
    for i in 0..8 {
        let pt = (f[2 * i], f[2 * i + 1]);
        match kept.last() {
            None => kept.push(pt),
            Some(&l) if pt.0 > l.0 => kept.push(pt),
            _ => {}
        }
    }
    Curve::new(&kept).unwrap_or_else(|_| flat_curve())
}

/// The fallback for a matrix that is not a valid curve: value 1 everywhere.
fn flat_curve() -> Curve {
    Curve::new(&[(0.0, 1.0), (100.0, 1.0)]).expect("valid preset")
}

/// Sorts the points by x, drops points with a repeated x, makes sure there are two, and pads with the last.
fn repair_curve(m: &mut Mat4) {
    let mut f = m.to_cols_array();
    let mut pts: Vec<(f32, f32)> = (0..8).map(|i| (f[2 * i].clamp(0.0, 100.0), f[2 * i + 1].clamp(0.0, 1.0))).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<(f32, f32)> = Vec::with_capacity(8);
    for pt in pts {
        match kept.last() {
            None => kept.push(pt),
            Some(&l) if pt.0 > l.0 => kept.push(pt),
            _ => {}
        }
    }
    if kept.len() == 1 {
        let (x, y) = kept[0];
        if x < 100.0 {
            kept.push((100.0, y));
        } else {
            kept.insert(0, (0.0, y));
        }
    }
    let last = *kept.last().expect("at least one point");
    for i in 0..8 {
        let (x, y) = kept.get(i).copied().unwrap_or(last);
        f[2 * i] = x;
        f[2 * i + 1] = y;
    }
    *m = Mat4::from_cols_array(&f);
}

macro_rules! curve_gene {
    ($(#[$doc:meta])* $name:ident, $kind:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name(pub Curve);

        impl Gene for $name {
            const KIND: ChainKind = ChainKind::$kind;
            const LAYOUT: [Elem; 16] = CURVE_LAYOUT;
            fn to_mat(&self) -> Mat4 {
                curve_to_mat(&self.0)
            }
            fn from_mat(m: &Mat4) -> Self {
                Self(curve_from_mat(&m.to_cols_array()))
            }
            fn repair(m: &mut Mat4) {
                repair_curve(m)
            }
        }
    };
}

curve_gene!(
    /// StarveCurve: Satiety -> death chance per s (StatRates.starve_curve).
    StarveCurveGene,
    StarveCurve
);
curve_gene!(
    /// NeedCurve, tag = the StatKind index: stat value -> urgency.
    NeedCurveGene,
    NeedCurve
);
curve_gene!(
    /// AgeCurve, tag = the aged trait: 0 size, 1 max_speed, 2 metabolism, 3 recovery, 4 health_regen.
    AgeCurveGene,
    AgeCurve
);

// ---- actions, advertisers, dangers, poop --------------------------------------------------------

/// ActionRates, the non-spray fields (the spray fields come from Male).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionGene {
    pub walk_frac: f32,
    pub satiety_move: f32,
    pub energy_move: f32,
    pub idle_satiety: f32,
    pub idle_energy: f32,
    pub sleep_satiety: f32,
    pub sleep_gain: f32,
    pub social_gain: f32,
    pub bite_power: f32,
    /// Odd, 1 to 9 texels per side.
    pub bite_size: u8,
    pub bite_interval: f32,
    pub bite_energy: f32,
    pub bite_toilet: f32,
    pub poop_energy: f32,
}

impl Gene for ActionGene {
    const KIND: ChainKind = ChainKind::ActionRates;
    const LAYOUT: [Elem; 16] = pad([
        r(0.0, 1.0),
        r(0.0, 1.0),
        r(0.0, 1.0),
        r(0.0, 1.0),
        r(0.0, 1.0),
        r(0.0, 1.0),
        r(0.0, 50.0),
        r(0.0, 50.0),
        r(1.0, 100.0),
        p(5),
        r(0.1, 3.0),
        r(0.0, 5.0),
        r(0.0, 10.0),
        r(0.0, 10.0),
    ]);
    fn to_mat(&self) -> Mat4 {
        let size_idx = ((self.bite_size.max(1) - 1) / 2).min(4) as f32;
        pack(&[
            self.walk_frac,
            self.satiety_move,
            self.energy_move,
            self.idle_satiety,
            self.idle_energy,
            self.sleep_satiety,
            self.sleep_gain,
            self.social_gain,
            self.bite_power,
            size_idx,
            self.bite_interval,
            self.bite_energy,
            self.bite_toilet,
            self.poop_energy,
        ])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            walk_frac: f[0],
            satiety_move: f[1],
            energy_move: f[2],
            idle_satiety: f[3],
            idle_energy: f[4],
            sleep_satiety: f[5],
            sleep_gain: f[6],
            social_gain: f[7],
            bite_power: f[8],
            bite_size: (2 * pick(f[9], 5) + 1) as u8,
            bite_interval: f[10],
            bite_energy: f[11],
            bite_toilet: f[12],
            poop_energy: f[13],
        }
    }
}

/// One advertiser. The action id is the chain tag, not a field here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdvertiserGene {
    /// None: no hue (grey only, or none of the colours).
    pub hue: Option<HueSpan>,
    pub val_min: u8,
    pub val_max: u8,
    pub grey: bool,
    /// None: self-advertised (no colour to look for).
    pub group: Option<LayerGroup>,
    /// Up to three (stat, delta) pairs. A zero delta is not stored.
    pub deltas: Vec<(StatKind, f32)>,
    pub atten: f32,
    pub full_count: u16,
    /// Urgency 0..=1 at which the action is forced. None: never.
    pub force_at: Option<f32>,
}

impl Gene for AdvertiserGene {
    const KIND: ChainKind = ChainKind::Advertiser;
    const LAYOUT: [Elem; 16] = pad([
        r(-1.0, 1535.0),
        r(-1.0, 1535.0),
        r(0.0, 255.0),
        r(0.0, 255.0),
        p(2),
        p(3),
        p(7),
        r(-100.0, 100.0),
        p(7),
        r(-100.0, 100.0),
        p(7),
        r(-100.0, 100.0),
        r(0.5, 30.0),
        r(1.0, 255.0),
        r(-1.0, 1.0),
    ]);
    fn to_mat(&self) -> Mat4 {
        let mut f = [0.0f32; 16];
        let (hmin, hmax) = match self.hue {
            Some(h) => (h.min as f32, h.max as f32),
            None => (-1.0, -1.0),
        };
        f[0] = hmin;
        f[1] = hmax;
        f[2] = self.val_min as f32;
        f[3] = self.val_max as f32;
        f[4] = self.grey as u8 as f32;
        f[5] = match self.group {
            None => 0.0,
            Some(LayerGroup::Lower) => 1.0,
            Some(LayerGroup::Higher) => 2.0,
        };
        for (k, (s, d)) in self.deltas.iter().take(3).enumerate() {
            f[6 + 2 * k] = STATS.iter().position(|x| x == s).unwrap_or(0) as f32;
            f[7 + 2 * k] = *d;
        }
        f[12] = self.atten;
        f[13] = self.full_count as f32;
        f[14] = enc_opt(self.force_at);
        Mat4::from_cols_array(&f)
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        let hue = if f[0] < 0.0 {
            None
        } else {
            Some(HueSpan { min: f[0].round().max(0.0) as u16, max: f[1].round().max(0.0) as u16 })
        };
        let group = match pick(f[5], 3) {
            0 => None,
            1 => Some(LayerGroup::Lower),
            _ => Some(LayerGroup::Higher),
        };
        let mut deltas = Vec::new();
        for k in 0..3 {
            let d = f[7 + 2 * k];
            if d != 0.0 {
                deltas.push((stat_at(f[6 + 2 * k]), d));
            }
        }
        Self {
            hue,
            val_min: f[2].round().clamp(0.0, 255.0) as u8,
            val_max: f[3].round().clamp(0.0, 255.0) as u8,
            grey: pick(f[4], 2) == 1,
            group,
            deltas,
            atten: f[12],
            full_count: f[13].round().clamp(1.0, 255.0) as u16,
            force_at: dec_opt(f[14]),
        }
    }
    fn repair(m: &mut Mat4) {
        let mut f = m.to_cols_array();
        repair_colour(&mut f, 0);
        *m = Mat4::from_cols_array(&f);
    }
}

/// One danger: a colour range to look for in a layer group, the safety drop it causes at 0 m and its atten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DangerGene {
    pub hue: Option<HueSpan>,
    pub val_min: u8,
    pub val_max: u8,
    pub grey: bool,
    pub group: LayerGroup,
    pub value: f32,
    pub atten: f32,
}

impl Gene for DangerGene {
    const KIND: ChainKind = ChainKind::Danger;
    const LAYOUT: [Elem; 16] = pad([r(-1.0, 1535.0), r(-1.0, 1535.0), r(0.0, 255.0), r(0.0, 255.0), p(2), p(2), r(0.0, 100.0), r(0.5, 30.0)]);
    fn to_mat(&self) -> Mat4 {
        let (hmin, hmax) = match self.hue {
            Some(h) => (h.min as f32, h.max as f32),
            None => (-1.0, -1.0),
        };
        let g = match self.group {
            LayerGroup::Lower => 0.0,
            LayerGroup::Higher => 1.0,
        };
        pack(&[hmin, hmax, self.val_min as f32, self.val_max as f32, self.grey as u8 as f32, g, self.value, self.atten])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            hue: if f[0] < 0.0 { None } else { Some(HueSpan { min: f[0].round().max(0.0) as u16, max: f[1].round().max(0.0) as u16 }) },
            val_min: f[2].round().clamp(0.0, 255.0) as u8,
            val_max: f[3].round().clamp(0.0, 255.0) as u8,
            grey: pick(f[4], 2) == 1,
            group: if pick(f[5], 2) == 0 { LayerGroup::Lower } else { LayerGroup::Higher },
            value: f[6],
            atten: f[7],
        }
    }
    fn repair(m: &mut Mat4) {
        let mut f = m.to_cols_array();
        repair_colour(&mut f, 0);
        *m = Mat4::from_cols_array(&f);
    }
}

/// Poop, as built by build_poop: size, colour, nutrition and comfort.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoopGene {
    pub size: f32,
    pub color: Rgba8,
    pub nutrition: f32,
    pub comfort: f32,
}

impl Gene for PoopGene {
    const KIND: ChainKind = ChainKind::Poop;
    const LAYOUT: [Elem; 16] = pad([r(1.0, 20.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 200.0), r(-1.0, 1.0)]);
    fn to_mat(&self) -> Mat4 {
        let c = rgba_f(self.color);
        pack(&[self.size, c[0], c[1], c[2], c[3], self.nutrition, self.comfort])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { size: f[0], color: rgba_from(&f[1..5]), nutrition: f[5], comfort: f[6] }
    }
}

// ---- genetics, sex parts, ageing ----------------------------------------------------------------

/// Genetics: the match threshold, anomaly and new-species settings, and the male share of births.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneticsGene {
    pub match_min: f32,
    pub anomaly_chance: f32,
    pub anomaly_scale: f32,
    pub new_species_chance: f32,
    pub species_jump: f32,
    pub male_ratio: f32,
}

impl Gene for GeneticsGene {
    const KIND: ChainKind = ChainKind::Genetics;
    const LAYOUT: [Elem; 16] = pad([r(0.0, 1.0), r(0.0, 1.0), r(0.0, 1.0), r(0.0, 1.0), r(1.0, 10.0), r(0.0, 1.0)]);
    fn to_mat(&self) -> Mat4 {
        pack(&[self.match_min, self.anomaly_chance, self.anomaly_scale, self.new_species_chance, self.species_jump, self.male_ratio])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            match_min: f[0],
            anomaly_chance: f[1],
            anomaly_scale: f[2],
            new_species_chance: f[3],
            species_jump: f[4],
            male_ratio: f[5],
        }
    }
}

/// The male expression: spray rates and the spray square, size and tint.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaleGene {
    pub spray_social: f32,
    pub spray_every: f32,
    /// Odd: 1, 3 or 5 texels per side.
    pub spray_size: u8,
    /// Seconds a sample stays on the map.
    pub sample_life: f32,
    pub size_mul: f32,
    pub tint: Rgba8,
    pub tint_w: f32,
    /// Comfort this male adds to the map (negative: a male lowers the comfort of his place). Each creature gets its
    /// sex's value as a ComfortSource.
    #[serde(default = "male_comfort")]
    pub comfort: f32,
}

/// The default comfort of a male: -0.1.
fn male_comfort() -> f32 {
    -0.1
}

impl Gene for MaleGene {
    const KIND: ChainKind = ChainKind::Male;
    const LAYOUT: [Elem; 16] = pad([
        r(0.0, 100.0),
        r(0.5, 10.0),
        p(3),
        r(5.0, 600.0),
        r(0.5, 1.5),
        r(0.0, 255.0),
        r(0.0, 255.0),
        r(0.0, 255.0),
        r(0.0, 255.0),
        r(0.0, 1.0),
        r(-1.0, 1.0),
    ]);
    fn to_mat(&self) -> Mat4 {
        let c = rgba_f(self.tint);
        let idx = ((self.spray_size.max(1) - 1) / 2).min(2) as f32;
        pack(&[
            self.spray_social,
            self.spray_every,
            idx,
            self.sample_life,
            self.size_mul,
            c[0],
            c[1],
            c[2],
            c[3],
            self.tint_w,
            self.comfort,
        ])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self {
            spray_social: f[0],
            spray_every: f[1],
            spray_size: (2 * pick(f[2], 3) + 1) as u8,
            sample_life: f[3],
            size_mul: f[4],
            tint: rgba_from(&f[5..9]),
            tint_w: f[9],
            comfort: f[10],
        }
    }
}

/// The female expression: the cooldown after a birth or a rejection, size, tint and comfort.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FemaleGene {
    pub cooldown: f32,
    pub size_mul: f32,
    pub tint: Rgba8,
    pub tint_w: f32,
    /// Comfort this female adds to the map (positive). Each creature gets its sex's value as a ComfortSource.
    #[serde(default = "female_comfort")]
    pub comfort: f32,
}

/// The default comfort of a female: +0.1.
fn female_comfort() -> f32 {
    0.1
}

impl Gene for FemaleGene {
    const KIND: ChainKind = ChainKind::Female;
    const LAYOUT: [Elem; 16] = pad([r(1.0, 120.0), r(0.5, 1.5), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 255.0), r(0.0, 1.0), r(-1.0, 1.0)]);
    fn to_mat(&self) -> Mat4 {
        let c = rgba_f(self.tint);
        pack(&[self.cooldown, self.size_mul, c[0], c[1], c[2], c[3], self.tint_w, self.comfort])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { cooldown: f[0], size_mul: f[1], tint: rgba_from(&f[2..6]), tint_w: f[6], comfort: f[7] }
    }
}

/// Aging: pregnancy length, lifespan and maturity, in sim seconds. A creature breeds from its maturity age on (0 = from
/// birth).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgingGene {
    pub gestation: f32,
    pub lifespan: f32,
    /// Age (sim s) from which the creature breeds. 0 = from birth.
    #[serde(default)]
    pub maturity: f32,
}

impl Gene for AgingGene {
    const KIND: ChainKind = ChainKind::Aging;
    const LAYOUT: [Elem; 16] = pad([r(1.0, 120.0), r(30.0, 3600.0), r(0.0, 3600.0)]);
    fn to_mat(&self) -> Mat4 {
        pack(&[self.gestation, self.lifespan, self.maturity])
    }
    fn from_mat(m: &Mat4) -> Self {
        let f = m.to_cols_array();
        Self { gestation: f[0], lifespan: f[1], maturity: f[2] }
    }
}

/// NeedAi: the cancel margin of need_based_ai (element 0, the rest reserved). A creature without it uses the config.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NeedAiGene {
    pub cancel_margin: f32,
}

impl Gene for NeedAiGene {
    const KIND: ChainKind = ChainKind::NeedAi;
    const LAYOUT: [Elem; 16] = pad([r(0.05, 0.5)]);
    fn to_mat(&self) -> Mat4 {
        pack(&[self.cancel_margin])
    }
    fn from_mat(m: &Mat4) -> Self {
        Self { cancel_margin: m.to_cols_array()[0] }
    }
}

// ---- dispatch -----------------------------------------------------------------------------------

/// The layout of a kind's chain (every tag of a kind shares it).
pub fn layout(kind: ChainKind) -> [Elem; 16] {
    match kind {
        ChainKind::Bio => BioGene::LAYOUT,
        ChainKind::Body => BodyGene::LAYOUT,
        ChainKind::Vision => VisionGene::LAYOUT,
        ChainKind::Render => RenderGene::LAYOUT,
        ChainKind::StatRates => StatRatesGene::LAYOUT,
        ChainKind::StartStats => StartStatsGene::LAYOUT,
        ChainKind::StarveCurve => StarveCurveGene::LAYOUT,
        ChainKind::NeedCurve => NeedCurveGene::LAYOUT,
        ChainKind::ActionRates => ActionGene::LAYOUT,
        ChainKind::Advertiser => AdvertiserGene::LAYOUT,
        ChainKind::Danger => DangerGene::LAYOUT,
        ChainKind::Poop => PoopGene::LAYOUT,
        ChainKind::Genetics => GeneticsGene::LAYOUT,
        ChainKind::Male => MaleGene::LAYOUT,
        ChainKind::Female => FemaleGene::LAYOUT,
        ChainKind::Aging => AgingGene::LAYOUT,
        ChainKind::AgeCurve => AgeCurveGene::LAYOUT,
        ChainKind::NeedAi => NeedAiGene::LAYOUT,
    }
}

/// The repair step of a kind, after mixing.
pub fn repair(kind: ChainKind, m: &mut Mat4) {
    match kind {
        ChainKind::StarveCurve => StarveCurveGene::repair(m),
        ChainKind::NeedCurve => NeedCurveGene::repair(m),
        ChainKind::AgeCurve => AgeCurveGene::repair(m),
        ChainKind::Advertiser => AdvertiserGene::repair(m),
        ChainKind::Danger => DangerGene::repair(m),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_clamps_into_range() {
        assert_eq!(pick(-3.0, 4), 0);
        assert_eq!(pick(1.4, 4), 1);
        assert_eq!(pick(9.0, 4), 3);
    }

    #[test]
    fn curve_repair_sorts_and_pads() {
        let mut m = Mat4::from_cols_array(&[0.0; 16]);
        let mut f = m.to_cols_array();
        // Points out of order, one repeated x, the rest zero (x 0, y 0): the zero pads must not stay as a point.
        f[0] = 80.0;
        f[1] = 0.2;
        f[2] = 20.0;
        f[3] = 0.9;
        f[4] = 80.0;
        f[5] = 0.5;
        m = Mat4::from_cols_array(&f);
        repair_curve(&mut m);
        let c = curve_from_mat(&m.to_cols_array());
        let pts = c.points();
        assert!(pts.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(pts.iter().all(|p| (0.0..=100.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)));
    }

    #[test]
    fn advertiser_none_hue_gets_grey() {
        let mut f = [0.0f32; 16];
        f[0] = -1.0;
        f[1] = -1.0;
        f[4] = 0.0;
        let mut m = Mat4::from_cols_array(&f);
        AdvertiserGene::repair(&mut m);
        let g = AdvertiserGene::from_mat(&m);
        assert!(g.hue.is_none() && g.grey);
    }
}
