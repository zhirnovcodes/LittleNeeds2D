//! The one place for every cadence (update_times, in ticks) and the per-crate behaviour parameters (params).
//! `apply_tuning` writes each crate's config resource; the cadence fields of those configs are #[serde(skip)], so
//! only this module sets them.

use ln_core::Rgba8;
use serde::{Deserialize, Serialize};

use actions::ActionsConfig;
use dna::DnaConfig;
use need_based_ai::NeedAiConfig;
use needs::NeedsConfig;
use pathfinding::NavConfig;
use physics::PhysicsConfig;
use stats::StatsConfig;
use vision::VisionConfig;

/// Every cadence in ticks (30 ticks = 1 sim second). A tick is a fixed sim step, not a frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateTimes {
    pub maps_comfort: u32,
    pub vision_scan: u32,
    pub needs_score: u32,
    pub path_nav_refresh: u32,
    pub path_check: u32,
    pub actions_track: u32,
    pub stats_safety: u32,
    pub stats_comfort: u32,
    pub stats_social: u32,
    pub stats_toilet: u32,
    pub stats_health: u32,
    pub stats_nutrition: u32,
    pub stats_communication: u32,
    pub stats_dna_check: u32,
    pub dna_take: u32,
    pub dna_expire: u32,
    pub dna_age: u32,
    pub grass_age: u32,
    pub grass_seed: u32,
    pub grass_wave: u32,
}

impl Default for UpdateTimes {
    fn default() -> Self {
        Self {
            maps_comfort: 15,
            vision_scan: 15,
            needs_score: 15,
            path_nav_refresh: 15,
            path_check: 10,
            actions_track: 5,
            stats_safety: 15,
            stats_comfort: 15,
            stats_social: 15,
            stats_toilet: 15,
            stats_health: 15,
            stats_nutrition: 30,
            stats_communication: 30,
            stats_dna_check: 300,
            dna_take: 5,
            dna_expire: 30,
            dna_age: 15,
            grass_age: 150,
            grass_seed: 300,
            grass_wave: 600,
        }
    }
}

impl UpdateTimes {
    /// Every key and its value, for validation and the index.
    pub fn entries(&self) -> Vec<(&'static str, u32)> {
        vec![
            ("maps_comfort", self.maps_comfort),
            ("vision_scan", self.vision_scan),
            ("needs_score", self.needs_score),
            ("path_nav_refresh", self.path_nav_refresh),
            ("path_check", self.path_check),
            ("actions_track", self.actions_track),
            ("stats_safety", self.stats_safety),
            ("stats_comfort", self.stats_comfort),
            ("stats_social", self.stats_social),
            ("stats_toilet", self.stats_toilet),
            ("stats_health", self.stats_health),
            ("stats_nutrition", self.stats_nutrition),
            ("stats_communication", self.stats_communication),
            ("stats_dna_check", self.stats_dna_check),
            ("dna_take", self.dna_take),
            ("dna_expire", self.dna_expire),
            ("dna_age", self.dna_age),
            ("grass_age", self.grass_age),
            ("grass_seed", self.grass_seed),
            ("grass_wave", self.grass_wave),
        ]
    }
}

/// The sim's own objects: rocks, grass (algae and weed), corpses and poop (none of them is a crate).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Objects {
    pub rock: RockObj,
    #[serde(deserialize_with = "algae_group")]
    pub algae: GrassObj,
    #[serde(deserialize_with = "weed_group")]
    pub weed: GrassObj,
    pub corpse: CorpseObj,
    pub poop: PoopObj,
}

impl Default for Objects {
    fn default() -> Self {
        Self {
            rock: RockObj::default(),
            algae: GrassObj::algae(),
            weed: GrassObj::weed(),
            corpse: CorpseObj::default(),
            poop: PoopObj::default(),
        }
    }
}

/// Rocks are static, density-50 bodies. A low rock is on Ground and blocks only the Ground collision layer; a tall
/// one (tall_share of them) also has a copy on Crowd, so it blocks both layers and shows in the higher colour map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RockObj {
    pub colour: Rgba8,
    pub density: f32,
    /// 0 to 1: how uneven a rock's round outline is (0 a circle; 1 dips to the centre in places).
    pub roughness: f32,
    /// 0 to 1: the share of rocks that are two layers high (Ground and Crowd).
    pub tall_share: f32,
}

impl Default for RockObj {
    fn default() -> Self {
        Self { colour: Rgba8::new(90, 90, 96, 255), density: 50.0, roughness: 0.35, tall_share: 0.3 }
    }
}

/// One grass kind (algae or weed): its colour and growth, its food, comfort and reproduction. Lengths are texels,
/// times are sim seconds, height has no unit (only `high_at` gives it meaning). A plant grows from the seedling
/// values to the maximum; its colour runs from `colour_young` to `colour_old` over its life. See sim-grass.html.
///
/// Inside `Objects`, a field left out of a group takes that kind's own default (algae or weed), see `GrassPatch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GrassObj {
    /// Colour at age 0.
    pub colour_young: Rgba8,
    /// Colour at max_age_s; linear in between.
    pub colour_old: Rgba8,
    /// (seedling side, max side) in texels.
    pub size: (f32, f32),
    /// Side growth per second, up to size.1.
    pub size_per_s: f32,
    /// (seedling height, max height).
    pub height: (f32, f32),
    /// Height growth per second, up to height.1.
    pub height_per_s: f32,
    /// Height at or above this puts the plant on Layer::HigherGrass, below on LowerGrass.
    pub high_at: f32,
    /// The plant dies (is despawned) at this age.
    pub max_age_s: f32,
    /// 0 to 1: share of the footprint texels painted at each wave.
    pub cover: f32,
    /// Nutrition per texel. 0 gives no Edible. Max nutrition = side² × this.
    pub nutrition_per_texel: f32,
    /// Nutrition regrowth, as a share of the max per second.
    pub regen_per_s: f32,
    /// Comfort it gives. 0 gives no ComfortSource.
    pub comfort: f32,
    /// A plant can reproduce from this age.
    pub seed_age_s: f32,
    /// 0 to 1: chance per reproduction run, per mature plant.
    pub seed_chance: f32,
    /// 0 to 1: the kind stops spreading when Σ side² ≥ seed_cap × w × h.
    pub seed_cap: f32,
}

macro_rules! grass_patch {
    ($($f:ident: $t:ty),* $(,)?) => {
        /// A written-out grass group: only the fields it names, laid over the kind's own defaults.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct GrassPatch { $(#[serde(default, deserialize_with = "plain")] $f: Option<$t>,)* }

        impl GrassPatch {
            fn over(self, mut base: GrassObj) -> GrassObj {
                $(if let Some(v) = self.$f { base.$f = v; })*
                base
            }
        }
    };
}

grass_patch!(
    colour_young: Rgba8, colour_old: Rgba8, size: (f32, f32), size_per_s: f32, height: (f32, f32),
    height_per_s: f32, high_at: f32, max_age_s: f32, cover: f32, nutrition_per_texel: f32, regen_per_s: f32,
    comfort: f32, seed_age_s: f32, seed_chance: f32, seed_cap: f32,
);

/// A written field is a plain value (`cover: 0.5`), not `Some(0.5)`.
fn plain<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn algae_group<'de, D: serde::Deserializer<'de>>(d: D) -> Result<GrassObj, D::Error> {
    Ok(GrassPatch::deserialize(d)?.over(GrassObj::algae()))
}

fn weed_group<'de, D: serde::Deserializer<'de>>(d: D) -> Result<GrassObj, D::Error> {
    Ok(GrassPatch::deserialize(d)?.over(GrassObj::weed()))
}

impl Default for GrassObj {
    fn default() -> Self {
        Self::algae()
    }
}

impl GrassObj {
    /// Algae: lower-layer food.
    pub fn algae() -> Self {
        Self {
            colour_young: Rgba8::new(40, 125, 45, 255),
            colour_old: Rgba8::new(55, 105, 45, 255),
            size: (1.0, 6.0),
            size_per_s: 0.02,
            height: (0.0, 0.4),
            height_per_s: 0.005,
            high_at: 1.0,
            max_age_s: 600.0,
            cover: 0.7,
            nutrition_per_texel: 2.0,
            regen_per_s: 0.05,
            comfort: 0.0,
            seed_age_s: 60.0,
            seed_chance: 0.05,
            seed_cap: 0.2,
        }
    }

    /// Weed: higher-layer cover that gives comfort and is not eaten.
    pub fn weed() -> Self {
        Self {
            colour_young: Rgba8::new(40, 160, 140, 255),
            colour_old: Rgba8::new(30, 90, 80, 255),
            size: (1.0, 12.0),
            size_per_s: 0.03,
            height: (0.0, 2.0),
            height_per_s: 0.01,
            high_at: 0.5,
            max_age_s: 900.0,
            cover: 0.6,
            nutrition_per_texel: 0.0,
            regen_per_s: 0.0,
            comfort: 0.6,
            seed_age_s: 120.0,
            seed_chance: 0.05,
            seed_cap: 0.15,
        }
    }

    /// Range checks. The message names the field by `path` (for example `params.objects.weed`).
    pub fn validate(&self, path: &str) -> Result<(), crate::scenario::SimError> {
        use crate::scenario::err;
        let (a, b) = self.size;
        if !(a > 0.0 && a <= b && b.is_finite()) {
            return err(format!("{path}.size: needs 0 < min <= max (got ({a}, {b}))"));
        }
        let (h0, h1) = self.height;
        if !(h0 >= 0.0 && h0 <= h1 && h1.is_finite()) {
            return err(format!("{path}.height: needs 0 <= seedling <= max (got ({h0}, {h1}))"));
        }
        for (name, v) in [("cover", self.cover), ("seed_chance", self.seed_chance), ("seed_cap", self.seed_cap)] {
            if !(0.0..=1.0).contains(&v) {
                return err(format!("{path}.{name}: must be between 0 and 1 (got {v})"));
            }
        }
        if !(self.max_age_s > 0.0 && self.max_age_s.is_finite()) {
            return err(format!("{path}.max_age_s: must be above 0 (got {})", self.max_age_s));
        }
        for (name, v) in [
            ("size_per_s", self.size_per_s),
            ("height_per_s", self.height_per_s),
            ("nutrition_per_texel", self.nutrition_per_texel),
            ("regen_per_s", self.regen_per_s),
            ("seed_age_s", self.seed_age_s),
        ] {
            if !(v >= 0.0 && v.is_finite()) {
                return err(format!("{path}.{name}: must be 0 or more (got {v})"));
            }
        }
        Ok(())
    }
}

/// Corpses: left by a death, darkened, food that falls linearly to 0 over life_s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CorpseObj {
    pub nutrition_per_texel: f32,
    pub life_s: f32,
}

impl Default for CorpseObj {
    fn default() -> Self {
        Self { nutrition_per_texel: 4.0, life_s: 30.0 }
    }
}

/// Poop: dropped by a toilet action, decays over life_s. Its size, colour and nutrition come from the species.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoopObj {
    pub life_s: f32,
}

impl Default for PoopObj {
    fn default() -> Self {
        Self { life_s: 20.0 }
    }
}

/// The per-crate behaviour sections. Cadence fields are not here: they come from update_times.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Params {
    pub physics: PhysicsConfig,
    pub pathfinding: NavConfig,
    pub needs: NeedsConfig,
    pub need_ai: NeedAiConfig,
    pub actions: ActionsConfig,
    pub stats: StatsConfig,
    pub dna: DnaConfig,
    pub vision: VisionConfig,
    pub objects: Objects,
}

/// Writes every crate's config from params and update_times. Call after the plugins are added (each plugin inserts its
/// defaults in build). PhysicsConfig is passed to PhysicsPlugin instead, so it is not touched here.
pub fn apply_tuning(app: &mut bevy_app::App, p: &Params, ut: &UpdateTimes) {
    let mut nav = p.pathfinding.clone();
    nav.nav_every = ut.path_nav_refresh;
    nav.check_every = ut.path_check;
    app.insert_resource(nav);

    app.insert_resource(NeedAiConfig { ..p.need_ai });
    app.insert_resource(NeedsConfig { every: ut.needs_score, ..p.needs });
    app.insert_resource(VisionConfig { every: ut.vision_scan, ..p.vision });

    let mut actions = p.actions;
    actions.track_every = ut.actions_track;
    app.insert_resource(actions);

    let s = p.stats;
    app.insert_resource(StatsConfig {
        safety: ut.stats_safety,
        comfort: ut.stats_comfort,
        social: ut.stats_social,
        toilet: ut.stats_toilet,
        nutrition: ut.stats_nutrition,
        communication: ut.stats_communication,
        health: ut.stats_health,
        dna_check: ut.stats_dna_check,
        comfort_ring: s.comfort_ring,
    });

    app.insert_resource(DnaConfig {
        take_every_ticks: ut.dna_take,
        expire_every_ticks: ut.dna_expire,
        age_every_ticks: ut.dna_age,
        age_speed: p.dna.age_speed,
    });
}
