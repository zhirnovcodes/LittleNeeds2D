//! C4–C5: chance per sim second, and RNG quality.

use ln_core::{ChancePerSec, SimRng};

/// Implied chance per sim second from observed hits, for a roll every n ticks.
fn implied_rate(hits: u64, rolls: u64, n: u32) -> f64 {
    let f = hits as f64 / rolls as f64;
    1.0 - (1.0 - f).powf(30.0 / n as f64)
}

/// C4: P = 0.1 per sim second, rolled every n ticks, within 1 % over `rolls` rolls.
pub fn c4_rate(n: u32, rolls: u64) {
    let chance = ChancePerSec::new(0.1, n);
    let mut rng = SimRng::from_seed(4);
    let mut hits = 0u64;
    for _ in 0..rolls {
        if chance.roll(&mut rng) {
            hits += 1;
        }
    }
    let rate = implied_rate(hits, rolls, n);
    assert!(
        (rate - 0.1).abs() <= 0.001,
        "n = {n}: implied rate {rate} is not within 1 % of 0.1 ({hits} hits in {rolls} rolls)"
    );
}

#[test]
fn c4_chance_per_sim_second() {
    // Thresholds against the reference values, allowing +-1 for libm differences.
    let reference = [
        (0.1f32, 1u32, 15_057_543i64),
        (0.1, 3, 45_014_444),
        (0.5, 1, 98_097_189),
    ];
    for (p, n, want) in reference {
        let c = ChancePerSec::new(p, n);
        let got = (c.per_roll() * 4_294_967_296.0).round() as i64;
        assert!((got - want).abs() <= 1, "P={p}, n={n}: threshold {got}, want {want} +-1");
    }

    // Round trip: 1 - (1 - per_roll)^(30/n) is P to within 1e-7.
    for n in [1u32, 3] {
        let c = ChancePerSec::new(0.1, n);
        let back = 1.0 - (1.0 - c.per_roll()).powf(30.0 / n as f64);
        assert!((back - 0.1).abs() < 1e-7, "n = {n}: round trip {back}");
    }

    c4_rate(1, 60_000_000);
    c4_rate(3, 20_000_000);
}

/// C5: chi-square of the top 8 bits into 256 bins, df 255. Band is about p = 1e-4 on both tails.
fn chi_square_top8(values: impl Iterator<Item = u32>) -> f64 {
    let mut bins = [0u64; 256];
    let mut n = 0u64;
    for v in values {
        bins[(v >> 24) as usize] += 1;
        n += 1;
    }
    let e = n as f64 / 256.0;
    bins.iter()
        .map(|&o| {
            let d = o as f64 - e;
            d * d / e
        })
        .sum()
}

fn assert_chi(chi: f64, what: &str) {
    assert!(
        (179.0..=348.0).contains(&chi),
        "{what}: chi-square {chi} outside 179..=348"
    );
}

#[test]
fn c5_rng_quality() {
    // Uniform: one stream, and the first value of 1M derived generators.
    let mut rng = SimRng::from_seed(5);
    assert_chi(chi_square_top8((0..1_000_000).map(|_| rng.next_u32())), "single stream");

    let base = SimRng::from_seed(6).next_u64();
    assert_chi(
        chi_square_top8((0..1_000_000u32).map(|i| SimRng::derive(base, i).next_u32())),
        "derived streams",
    );

    // Neighbours: Pearson r between derive(base, i) and derive(base, i + 1), first next_f32.
    let a: Vec<f64> = (0..=1_000_000u32)
        .map(|i| SimRng::derive(base, i).next_f32() as f64)
        .collect();
    let (mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let n = 1_000_000.0;
    for i in 0..1_000_000 {
        let (x, y) = (a[i], a[i + 1]);
        sx += x;
        sy += y;
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    let r = (n * sxy - sx * sy) / ((n * sxx - sx * sx) * (n * syy - sy * sy)).sqrt();
    assert!(r.abs() < 0.005, "neighbouring streams correlate: r = {r}");

    // Bits: each of the 32 bits is set in 50 % +- 0.5 points of 1M values.
    let mut rng = SimRng::from_seed(7);
    let mut counts = [0u32; 32];
    for _ in 0..1_000_000 {
        let v = rng.next_u32();
        for (b, c) in counts.iter_mut().enumerate() {
            *c += (v >> b) & 1;
        }
    }
    for (b, &c) in counts.iter().enumerate() {
        let frac = c as f64 / 1_000_000.0;
        assert!((0.495..=0.505).contains(&frac), "bit {b} is set in {frac} of values");
    }
}
