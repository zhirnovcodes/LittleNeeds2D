//! Building creatures and poop from DNA. build_parts walks the chains in order (from_mat for each), applies the
//! sex parts, and inserts the components. Male DNA and female DNA hold the same chains; sex only picks which
//! ones are expressed.

use arrayvec::ArrayVec;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::system::Commands;
use bevy_ecs::world::World;
use ln_core::{ActionId, ColorRange, Curve, Layer, Render, Rgba8, Transform2, Vec2, MAX_VISION_TARGETS};
use maps::{ComfortSource, Edible};
use needs::{Advertiser, Advertisers, LookFor, NeedCurves, MAX_ADVERTISERS};
use physics::{Dynamic, RigidBody};
use stats::{Bio, DangerFlag, Dangers, DnaRef, Sex, Stats};
use vision::{LongRangeVision, NearSightedVision, VisionTarget, VisionTargets};
use actions::ActionRates;
use need_based_ai::NeedAiParams;

use crate::aging::{aged, Age, AgedBase, Aging};
use crate::chain::{ChainKind, Dna};
use crate::genes::{
    ActionGene, AdvertiserGene, AgeCurveGene, AgingGene, BioGene, BodyGene, DangerGene, FemaleGene, Gene, GeneticsGene, NeedAiGene,
    MaleGene, NeedCurveGene, PoopGene, RenderGene, StarveCurveGene, StartStatsGene, StatRatesGene, VisionGene,
};
use crate::repro::Fertile;
use crate::species::SpeciesId;

/// The species of a creature (set at build, never changed).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Species(pub SpeciesId);

/// Every chain of a Dna, decoded once.
pub struct Decoded {
    pub bio: BioGene,
    pub body: BodyGene,
    pub vision: VisionGene,
    pub render: RenderGene,
    pub rates: StatRatesGene,
    pub start: StartStatsGene,
    pub starve: Curve,
    pub needs: [Curve; 7],
    pub action: ActionGene,
    pub advertisers: Vec<(u16, AdvertiserGene)>,
    pub dangers: Vec<(u16, DangerGene)>,
    pub poop: PoopGene,
    pub genetics: GeneticsGene,
    pub male: MaleGene,
    pub female: FemaleGene,
    pub aging: AgingGene,
    pub need_ai: NeedAiGene,
    pub ages: [Curve; 5],
}

pub fn decode(dna: &Dna) -> Decoded {
    Decoded {
        bio: BioGene::from_mat(&dna.mat(ChainKind::Bio, 0)),
        body: BodyGene::from_mat(&dna.mat(ChainKind::Body, 0)),
        vision: VisionGene::from_mat(&dna.mat(ChainKind::Vision, 0)),
        render: RenderGene::from_mat(&dna.mat(ChainKind::Render, 0)),
        rates: StatRatesGene::from_mat(&dna.mat(ChainKind::StatRates, 0)),
        start: StartStatsGene::from_mat(&dna.mat(ChainKind::StartStats, 0)),
        starve: StarveCurveGene::from_mat(&dna.mat(ChainKind::StarveCurve, 0)).0,
        needs: std::array::from_fn(|i| NeedCurveGene::from_mat(&dna.mat(ChainKind::NeedCurve, i as u16)).0),
        action: ActionGene::from_mat(&dna.mat(ChainKind::ActionRates, 0)),
        advertisers: dna
            .chains
            .iter()
            .filter(|c| c.kind == ChainKind::Advertiser)
            .map(|c| (c.tag, AdvertiserGene::from_mat(&c.value)))
            .collect(),
        dangers: dna
            .chains
            .iter()
            .filter(|c| c.kind == ChainKind::Danger)
            .map(|c| (c.tag, DangerGene::from_mat(&c.value)))
            .collect(),
        poop: PoopGene::from_mat(&dna.mat(ChainKind::Poop, 0)),
        genetics: GeneticsGene::from_mat(&dna.mat(ChainKind::Genetics, 0)),
        male: MaleGene::from_mat(&dna.mat(ChainKind::Male, 0)),
        female: FemaleGene::from_mat(&dna.mat(ChainKind::Female, 0)),
        aging: AgingGene::from_mat(&dna.mat(ChainKind::Aging, 0)),
        need_ai: NeedAiGene::from_mat(&dna.mat(ChainKind::NeedAi, 0)),
        ages: std::array::from_fn(|i| AgeCurveGene::from_mat(&dna.mat(ChainKind::AgeCurve, i as u16)).0),
    }
}

fn colour_range(g: &DangerGene) -> ColorRange {
    ColorRange { hue: g.hue, val_min: g.val_min, val_max: g.val_max, include_grey: g.grey }
}

fn advertiser(tag: u16, g: &AdvertiserGene) -> Advertiser {
    let mut deltas = ArrayVec::new();
    for d in g.deltas.iter().take(3) {
        let _ = deltas.try_push(*d);
    }
    Advertiser {
        look_for: g.group.map(|group| LookFor {
            color: ColorRange { hue: g.hue, val_min: g.val_min, val_max: g.val_max, include_grey: g.grey },
            group,
        }),
        action: ActionId(tag),
        deltas,
        atten: g.atten,
        full_count: g.full_count,
        force_at: g.force_at,
    }
}

fn lerp_colour(a: Rgba8, b: Rgba8, t: f32) -> Rgba8 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Rgba8::new(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b), l(a.a, b.a))
}

/// Inserts a creature's components on `creature` (not its Dna). Used by build_creature and by the birth step.
pub fn build_parts(cmd: &mut Commands, creature: Entity, dna: &Dna, sex: Sex, pos: Vec2, age: f32) {
    let d = decode(dna);
    let (size_mul, tint, tint_w, spray_social, spray_every) = match sex {
        Sex::Male => (d.male.size_mul, d.male.tint, d.male.tint_w, d.male.spray_social, d.male.spray_every),
        Sex::Female => (d.female.size_mul, d.female.tint, d.female.tint_w, 0.0, 0.0),
    };
    let colour = lerp_colour(d.render.color, tint, tint_w);
    let aging = Aging {
        lifespan: d.aging.lifespan,
        maturity: d.aging.maturity,
        curves: d.ages.clone(),
        base: AgedBase {
            size: d.bio.size * size_mul,
            max_speed: d.bio.max_speed,
            metabolism: d.bio.metabolism,
            recovery: d.bio.recovery,
            health_regen: d.rates.health_regen,
        },
    };
    let v = aged(&aging, age);

    cmd.entity(creature).insert((
        Transform2 { pos, size: v.size, layer: d.bio.layer, rot: 0.0 },
        Bio { max_speed: v.max_speed, metabolism: v.metabolism, recovery: v.recovery },
        RigidBody { density: d.body.density, layers: d.body.cover.mask() },
        Dynamic { inertia: d.body.inertia, velocity: Vec2::ZERO, friction: d.body.friction },
    ));
    cmd.entity(creature).insert(NeedAiParams { cancel_margin: d.need_ai.cancel_margin });
    // Comfort: the sex's own value, so a male lowers the comfort of his place and a female raises it.
    let comfort = match sex {
        Sex::Male => d.male.comfort,
        Sex::Female => d.female.comfort,
    };
    cmd.entity(creature).insert(ComfortSource::new(comfort));
    cmd.entity(creature).insert((
        NearSightedVision { range: d.vision.range, groups: d.vision.sees.groups() },
        Render::new(colour),
        d.rates.to_rates(d.starve.clone()),
        Stats(d.start.to_array()),
        ActionRates {
            walk_frac: d.action.walk_frac,
            satiety_move: d.action.satiety_move,
            energy_move: d.action.energy_move,
            idle_satiety: d.action.idle_satiety,
            idle_energy: d.action.idle_energy,
            sleep_satiety: d.action.sleep_satiety,
            bite_energy: d.action.bite_energy,
            bite_toilet: d.action.bite_toilet,
            poop_energy: d.action.poop_energy,
            sleep_gain: d.action.sleep_gain,
            social_gain: d.action.social_gain,
            bite_power: d.action.bite_power,
            bite_size: d.action.bite_size,
            bite_interval: d.action.bite_interval,
            spray_social,
            spray_every,
        },
    ));

    // Dangers first, so a danger's index in VisionTargets is its own (needs appends the advertisers' targets).
    let mut dangers: ArrayVec<DangerFlag, 4> = ArrayVec::new();
    let mut targets: ArrayVec<VisionTarget, MAX_VISION_TARGETS> = ArrayVec::new();
    for (_, g) in &d.dangers {
        if dangers.is_full() || targets.is_full() {
            break;
        }
        let mask = colour_range(g).to_mask();
        targets.push(VisionTarget { mask, group: g.group });
        dangers.push(DangerFlag { target: (targets.len() - 1) as u8, value: g.value, atten: g.atten });
    }
    let mut ads: ArrayVec<Advertiser, MAX_ADVERTISERS> = ArrayVec::new();
    for (tag, g) in &d.advertisers {
        let _ = ads.try_push(advertiser(*tag, g));
    }
    cmd.entity(creature).insert((
        Advertisers(ads),
        NeedCurves(d.needs.clone()),
        Dangers(dangers),
        VisionTargets(targets),
        Species(dna.species),
        sex,
        Age(age),
        aging,
    ));
    if sex == Sex::Female {
        cmd.entity(creature).insert(Fertile { ready_in: 0.0 });
    }
    if d.vision.long_range > d.vision.range {
        let groups = d.vision.sees.groups();
        cmd.entity(creature).insert(LongRangeVision { range: d.vision.long_range, groups, refine_k: 4 });
    }
}

/// A creature and its Dna entity (ChildOf the creature, so despawning the creature removes it). The creature's
/// DnaRef names the Dna entity. Sex picks the expressed parts; age sets the aged values.
pub fn build_creature(cmd: &mut Commands, dna: Dna, sex: Sex, pos: Vec2, age: f32) -> Entity {
    let creature = cmd.spawn_empty().id();
    build_parts(cmd, creature, &dna, sex, pos, age);
    let dna_entity = cmd.spawn((dna, ChildOf(creature))).id();
    cmd.entity(creature).insert(DnaRef(dna_entity));
    creature
}

/// The Dna of a creature, by its DnaRef. Round trip: build_creature then read_back gives the same chains.
pub fn read_back(world: &World, creature: Entity) -> Dna {
    let id = world.get::<DnaRef>(creature).expect("creature has no DnaRef").0;
    world.get::<Dna>(id).expect("DnaRef names no DNA").clone()
}

/// A poop: its size, colour, nutrition and comfort, from the Poop chain. On Ground.
pub fn build_poop(dna: &Dna, pos: Vec2) -> impl bevy_ecs::bundle::Bundle {
    let p = PoopGene::from_mat(&dna.mat(ChainKind::Poop, 0));
    (
        Transform2 { pos, size: p.size, layer: Layer::Ground, rot: 0.0 },
        Render::new(p.color).with_order(ln_core::draw_order::POOP),
        Edible { nutrition: p.nutrition },
        ComfortSource::new(p.comfort),
    )
}

