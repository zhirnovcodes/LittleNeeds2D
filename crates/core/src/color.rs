use serde::{Deserialize, Serialize};

/// Brightness rows: V / 64 gives 0..=3.
pub const HUE_STEPS: u32 = 1536;
/// Hue column 7 holds grey, black, white and pale colours.
pub const GREY_COLUMN: u8 = 7;
/// Colours with V below this are grey.
pub const MIN_COLOUR_VALUE: u8 = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(C)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// 0xRRGGBBAA.
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 24) | ((self.g as u32) << 16) | ((self.b as u32) << 8) | self.a as u32
    }

    pub const fn from_u32(v: u32) -> Self {
        Self {
            r: (v >> 24) as u8,
            g: (v >> 16) as u8,
            b: (v >> 8) as u8,
            a: v as u8,
        }
    }
}

const fn max_of(a: u32, b: u32, c: u32) -> u32 {
    let m = if a > b { a } else { b };
    if m > c { m } else { c }
}

const fn min_of(a: u32, b: u32, c: u32) -> u32 {
    let m = if a < b { a } else { b };
    if m < c { m } else { c }
}

/// V = max(r, g, b).
pub const fn value_of(c: Rgba8) -> u8 {
    max_of(c.r as u32, c.g as u32, c.b as u32) as u8
}

/// Integer hue 0..=1535, None when the colour has no chroma.
/// Red 0, yellow 256, green 512, cyan 768, blue 1024, magenta 1280. Ties check r, then g, then b.
pub const fn hue_of(c: Rgba8) -> Option<u16> {
    let (r, g, b) = (c.r as u32, c.g as u32, c.b as u32);
    let v = max_of(r, g, b);
    let ch = v - min_of(r, g, b);
    if ch == 0 {
        return None;
    }
    let h = if r == v {
        if g >= b {
            (g - b) * 256 / ch
        } else {
            1536 - (b - g) * 256 / ch
        }
    } else if g == v {
        if b >= r {
            512 + (b - r) * 256 / ch
        } else {
            512 - (r - b) * 256 / ch
        }
    } else if r >= g {
        1024 + (r - g) * 256 / ch
    } else {
        1024 - (g - r) * 256 / ch
    };
    Some(h as u16)
}

/// Bucket from a hue (None = grey) and a value. The single place that defines bucket geometry.
pub const fn bucket_parts(hue: Option<u16>, v: u8) -> u8 {
    let row = v >> 6;
    match hue {
        Some(h) if v >= MIN_COLOUR_VALUE => row * 8 + (h as u32 * 7 / HUE_STEPS) as u8,
        _ => row * 8 + GREY_COLUMN,
    }
}

pub const fn bucket_of(c: Rgba8) -> u8 {
    let v = value_of(c);
    let ch = v - min_of(c.r as u32, c.g as u32, c.b as u32) as u8;
    let grey = v < MIN_COLOUR_VALUE || (ch as u16) * 4 < v as u16;
    bucket_parts(if grey { None } else { hue_of(c) }, v)
}

/// Inclusive hue interval of hue column 0..=6: ((c*1536+6)/7, ((c+1)*1536+6)/7 - 1).
pub const fn column_hues(col: u8) -> (u16, u16) {
    let c = col as u32;
    let lo = (c * HUE_STEPS + 6) / 7;
    let hi = ((c + 1) * HUE_STEPS + 6) / 7 - 1;
    (lo as u16, hi as u16)
}

/// One bit per bucket (32 buckets: 4 brightness rows x 8 columns).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ColorMask(pub u32);

impl ColorMask {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self(u32::MAX);

    pub const fn from_bucket(b: u8) -> Self {
        Self(1 << (b & 31))
    }

    pub const fn of(c: Rgba8) -> Self {
        Self::from_bucket(bucket_of(c))
    }

    pub const fn with(self, b: u8) -> Self {
        Self(self.0 | (1 << (b & 31)))
    }

    pub const fn contains(self, b: u8) -> bool {
        ((self.0 >> (b & 31)) & 1) == 1
    }

    pub const fn contains_any(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn union(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }

    pub const fn intersect(self, o: Self) -> Self {
        Self(self.0 & o.0)
    }

    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Set buckets in ascending order: take trailing_zeros, then clear the lowest bit (m &= m - 1).
    pub fn iter(self) -> impl Iterator<Item = u8> {
        let mut m = self.0;
        std::iter::from_fn(move || {
            if m == 0 {
                None
            } else {
                let b = m.trailing_zeros() as u8;
                m &= m - 1;
                Some(b)
            }
        })
    }
}

impl std::ops::BitOr for ColorMask {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        self.union(o)
    }
}

impl std::ops::BitOrAssign for ColorMask {
    fn bitor_assign(&mut self, o: Self) {
        self.0 |= o.0;
    }
}

impl std::ops::BitAnd for ColorMask {
    type Output = Self;
    fn bitand(self, o: Self) -> Self {
        self.intersect(o)
    }
}

/// Inclusive hue span on 0..=1535. min > max wraps through 0 (red ranges: 1450..120).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HueSpan {
    pub min: u16,
    pub max: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorRange {
    /// None: no coloured buckets.
    pub hue: Option<HueSpan>,
    /// V = max(r, g, b), inclusive.
    pub val_min: u8,
    pub val_max: u8,
    /// Also cover grey column 7 in the rows the values touch.
    pub include_grey: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorRangeError {
    HueOutOfRange,
    ValuesReversed,
    Empty,
}

fn in_span(s: HueSpan, h: u16) -> bool {
    if s.min <= s.max {
        s.min <= h && h <= s.max
    } else {
        h >= s.min || h <= s.max
    }
}

/// Inclusive interval overlap, all compared as u16.
const fn overlaps(a0: u16, a1: u16, b0: u16, b1: u16) -> bool {
    a0 <= b1 && b0 <= a1
}

impl ColorRange {
    /// hue <= 1535; val_min <= val_max; hue.is_some() || include_grey.
    pub fn validate(&self) -> Result<(), ColorRangeError> {
        if let Some(s) = self.hue {
            if s.min > 1535 || s.max > 1535 {
                return Err(ColorRangeError::HueOutOfRange);
            }
        }
        if self.val_min > self.val_max {
            return Err(ColorRangeError::ValuesReversed);
        }
        if self.hue.is_none() && !self.include_grey {
            return Err(ColorRangeError::Empty);
        }
        Ok(())
    }

    /// The buckets this range overlaps, in (hue, V) space. Coarse: the mask cannot tell two colours of one bucket apart.
    pub fn to_mask(&self) -> ColorMask {
        let mut m = ColorMask::EMPTY;
        let (vmin, vmax) = (self.val_min as u16, self.val_max as u16);
        for row in 0..4u8 {
            let lo = row as u16 * 64;
            let hi = lo + 63;
            if self.include_grey && overlaps(vmin, vmax, lo, hi) {
                m = m.with(row * 8 + GREY_COLUMN);
            }
            let Some(span) = self.hue else { continue };
            if !overlaps(vmin, vmax, lo.max(32), hi) {
                continue;
            }
            for col in 0..7u8 {
                let (h0, h1) = column_hues(col);
                let hit = if span.min <= span.max {
                    overlaps(span.min, span.max, h0, h1)
                } else {
                    overlaps(span.min, 1535, h0, h1) || overlaps(0, span.max, h0, h1)
                };
                if hit {
                    m = m.with(row * 8 + col);
                }
            }
        }
        m
    }

    /// Exact per-colour test (host and tests).
    pub fn contains(&self, c: Rgba8) -> bool {
        let v = value_of(c);
        if v < self.val_min || v > self.val_max {
            return false;
        }
        let b = bucket_of(c);
        if b % 8 == GREY_COLUMN {
            return self.include_grey;
        }
        match self.hue {
            None => false,
            Some(s) => in_span(s, hue_of(c).unwrap_or(0)),
        }
    }
}
