//! C6–C7: colour buckets and colour ranges to masks.

use ln_core::{bucket_of, bucket_parts, hue_of, value_of, ColorMask, ColorRange, HueSpan, Rgba8, SimRng};

/// (colour, expected hue or None for grey, expected bucket)
const REFERENCE: &[((u8, u8, u8), Option<u16>, u8)] = &[
    ((255, 0, 0), Some(0), 24),
    ((255, 10, 0), Some(10), 24),
    ((255, 0, 10), Some(1526), 30),
    ((255, 165, 0), Some(165), 24),
    ((255, 219, 0), Some(219), 24),
    ((255, 220, 0), Some(220), 25),
    ((255, 255, 0), Some(256), 25),
    ((0, 255, 0), Some(512), 26),
    ((0, 255, 146), Some(658), 26),
    ((0, 255, 147), Some(659), 27),
    ((0, 255, 255), Some(768), 27),
    ((0, 0, 255), Some(1024), 28),
    ((255, 0, 255), Some(1280), 29),
    ((255, 0, 128), Some(1408), 30),
    ((0, 0, 0), None, 7),
    ((31, 0, 0), None, 7),
    ((32, 0, 0), Some(0), 0),
    ((63, 0, 0), Some(0), 0),
    ((64, 0, 0), Some(0), 8),
    ((127, 127, 127), None, 15),
    ((128, 128, 128), None, 23),
    ((255, 255, 255), None, 31),
    ((200, 150, 150), Some(0), 24),
    ((200, 151, 151), None, 31),
    ((180, 190, 200), None, 31),
    ((120, 72, 30), Some(119), 8),
    ((40, 110, 60), Some(585), 10),
];

/// C6: every reference colour lands in its expected bucket. The hue is checked where the table gives one;
/// rows the table marks "grey" by value or saturation are checked on the bucket only.
#[test]
fn c6_reference_colours() {
    for &((r, g, b), hue, bucket) in REFERENCE {
        let c = Rgba8::rgb(r, g, b);
        if let Some(h) = hue {
            assert_eq!(hue_of(c), Some(h), "hue of ({r},{g},{b})");
        }
        assert_eq!(bucket_of(c), bucket, "bucket of ({r},{g},{b})");
    }
}

/// C6: the whole RGB cube gives exactly this histogram, bucket 0 first.
const HISTOGRAM: [u64; 32] = [
    31461, 30599, 31012, 30608, 31012, 30599, 30301, 46552, //
    248987, 244538, 247818, 244514, 247818, 244538, 244363, 112432, //
    673111, 663355, 672371, 663254, 672371, 663355, 665415, 307504, //
    1308467, 1291441, 1309055, 1291290, 1309055, 1291441, 1297699, 600880, //
];

/// C6: histogram over all 16,777,216 colours, plus the properties over the cube.
#[test]
fn c6_whole_cube() {
    let mut counts = [0u64; 32];
    for r in 0..=255u8 {
        for g in 0..=255u8 {
            for b in 0..=255u8 {
                let c = Rgba8::rgb(r, g, b);
                let bucket = bucket_of(c);
                counts[bucket as usize] += 1;
                assert!(bucket < 32);
                let v = value_of(c) as u32;
                let chroma = v - r.min(g).min(b) as u32;
                let grey = v < 32 || 4 * chroma < v;
                assert_eq!(bucket % 8 == 7, grey, "grey rule failed for ({r},{g},{b})");
                match hue_of(c) {
                    Some(h) => assert!(h < 1536),
                    None => assert!(chroma == 0 || grey, "no hue for ({r},{g},{b})"),
                }
            }
        }
    }
    assert_eq!(counts, HISTOGRAM);
}

/// Reference mask by brute force over (hue, V). Colour buckets need V >= 32; grey needs include_grey.
fn reference_mask(r: &ColorRange) -> ColorMask {
    let mut m = ColorMask::EMPTY;
    if let Some(span) = r.hue {
        for h in 0..1536u16 {
            let inside = if span.min <= span.max {
                span.min <= h && h <= span.max
            } else {
                h >= span.min || h <= span.max
            };
            if !inside {
                continue;
            }
            for v in r.val_min.max(32)..=r.val_max {
                m = m.with(bucket_parts(Some(h), v));
            }
        }
    }
    if r.include_grey {
        for v in r.val_min..=r.val_max {
            m = m.with(bucket_parts(None, v));
        }
    }
    m
}

fn random_range(rng: &mut SimRng) -> ColorRange {
    let grey = rng.range_u32(0, 2) == 1;
    let hue = if grey && rng.range_u32(0, 3) == 0 {
        None
    } else {
        Some(HueSpan {
            min: rng.range_u32(0, 1536) as u16,
            max: rng.range_u32(0, 1536) as u16,
        })
    };
    let (a, b) = (rng.range_u32(0, 256) as u8, rng.range_u32(0, 256) as u8);
    ColorRange {
        hue,
        val_min: a.min(b),
        val_max: a.max(b),
        include_grey: grey || hue.is_none(),
    }
}

/// C7: a range covers exactly the buckets it overlaps (coarse), checked by brute force.
#[test]
fn c7_range_to_mask() {
    let mut rng = SimRng::from_seed(7);
    for _ in 0..200 {
        let r = random_range(&mut rng);
        r.validate().expect("random ranges are valid");
        assert_eq!(r.to_mask(), reference_mask(&r), "mask of {r:?}");
    }

    let full = HueSpan { min: 0, max: 1535 };
    let cases = [
        (
            ColorRange { hue: Some(HueSpan { min: 1450, max: 120 }), val_min: 64, val_max: 255, include_grey: false },
            0x4141_4100u32,
        ),
        (
            ColorRange { hue: Some(HueSpan { min: 500, max: 520 }), val_min: 0, val_max: 40, include_grey: true },
            0x84,
        ),
        (
            ColorRange { hue: Some(HueSpan { min: 500, max: 520 }), val_min: 0, val_max: 31, include_grey: false },
            0,
        ),
        (
            ColorRange { hue: Some(full), val_min: 0, val_max: 255, include_grey: true },
            0xFFFF_FFFF,
        ),
        (
            ColorRange { hue: None, val_min: 0, val_max: 255, include_grey: true },
            0x8080_8080,
        ),
    ];
    for (range, want) in cases {
        assert_eq!(range.to_mask().0, want, "fixed case {range:?}");
    }

    // Invariant: contains(c) implies the mask has bucket_of(c). 1M colours against 200 random ranges.
    let ranges: Vec<ColorRange> = (0..200).map(|_| random_range(&mut rng)).collect();
    let masks: Vec<ColorMask> = ranges.iter().map(|r| r.to_mask()).collect();
    for i in 0..1_000_000usize {
        let c = Rgba8::rgb(
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
            rng.range_u32(0, 256) as u8,
        );
        let k = i % ranges.len();
        if ranges[k].contains(c) {
            assert!(masks[k].contains(bucket_of(c)), "{c:?} in {:?} but bucket missing", ranges[k]);
        }
    }
}
