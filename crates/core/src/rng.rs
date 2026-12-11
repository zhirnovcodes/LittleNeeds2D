use bevy_ecs::resource::Resource;
use bevy_ecs::world::{FromWorld, World};

/// SplitMix64: one u64 of state, one add and two multiplies per value.
#[derive(Clone, Debug)]
pub struct SimRng {
    state: u64,
}

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl SimRng {
    pub const fn from_seed(seed: u64) -> Self {
        Self {
            state: mix64(seed ^ GOLDEN),
        }
    }

    /// Cheap independent generator for one entity (or one thread chunk) from a per-run base value.
    pub const fn derive(base: u64, index: u32) -> Self {
        Self {
            state: mix64(base ^ mix64(index as u64 ^ GOLDEN)),
        }
    }

    /// A new generator split off this one (one per thread, later).
    pub fn split(&mut self) -> Self {
        Self {
            state: mix64(self.next_u64()),
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        mix64(self.state)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    /// [0, 1): top 24 bits.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// [lo, hi), hi > lo. Multiply-shift; bias below 2^-32 per value is acceptable.
    pub fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        lo + ((self.next_u32() as u64 * (hi - lo) as u64) >> 32) as u32
    }

    /// [lo, hi]; hi can appear through float rounding.
    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }

    pub fn chance(&mut self, c: ChancePerSec) -> bool {
        c.roll(self)
    }
}

/// Hands out seeds to generators. Inserted by CorePlugin from its seed.
#[derive(Resource, Clone, Debug)]
pub struct RngSeeder {
    next: SimRng,
}

impl RngSeeder {
    pub fn new(seed: u64) -> Self {
        Self {
            next: SimRng::from_seed(seed),
        }
    }

    pub fn make(&mut self) -> SimRng {
        self.next.split()
    }
}

/// So a system can own one: `fn my_system(mut rng: Local<SimRng>, ...)`.
impl FromWorld for SimRng {
    fn from_world(world: &mut World) -> Self {
        world.resource_mut::<RngSeeder>().make()
    }
}

/// A chance P per sim second, rolled every n ticks. Stored as an integer threshold out of 2^32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChancePerSec {
    threshold: u64, // P(roll succeeds) = threshold / 2^32, 0..=2^32
}

impl ChancePerSec {
    pub const NEVER: Self = Self { threshold: 0 };

    pub fn new(p_per_sec: f32, every_n: u32) -> Self {
        assert!(every_n > 0);
        let p = p_per_sec as f64;
        if !(p > 0.0) {
            return Self::NEVER; // also NaN
        }
        if p >= 1.0 {
            return Self { threshold: 1 << 32 };
        }
        let p_roll = 1.0 - (1.0 - p).powf(every_n as f64 / 30.0);
        Self {
            threshold: ((p_roll * 4_294_967_296.0).round() as u64).min(1 << 32),
        }
    }

    pub fn per_roll(&self) -> f64 {
        self.threshold as f64 / 4_294_967_296.0
    }

    pub fn roll(&self, rng: &mut SimRng) -> bool {
        (rng.next_u32() as u64) < self.threshold
    }
}
