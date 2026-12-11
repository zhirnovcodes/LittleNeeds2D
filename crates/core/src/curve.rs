use arrayvec::ArrayVec;
use serde::{Deserialize, Serialize};

pub const MAX_CURVE_POINTS: usize = 8;

/// Stat value (0..=100) to urgency (0..=1), piecewise linear, at most 8 points.
/// RON: [(0, 1), (100, 0)].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<(f32, f32)>", into = "Vec<(f32, f32)>")]
pub struct Curve {
    points: ArrayVec<(f32, f32), MAX_CURVE_POINTS>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveError {
    TooFewPoints,
    TooManyPoints,
    NotFinite(usize),
    XOutOfRange(usize),
    YOutOfRange(usize),
    XNotIncreasing(usize),
}

impl std::fmt::Display for CurveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CurveError::TooFewPoints => write!(f, "a curve needs at least 2 points"),
            CurveError::TooManyPoints => write!(f, "a curve takes at most {MAX_CURVE_POINTS} points"),
            CurveError::NotFinite(i) => write!(f, "point {i} is not finite"),
            CurveError::XOutOfRange(i) => write!(f, "point {i}: x must be in 0..=100"),
            CurveError::YOutOfRange(i) => write!(f, "point {i}: y must be in 0..=1"),
            CurveError::XNotIncreasing(i) => write!(f, "point {i}: x must increase"),
        }
    }
}

impl Curve {
    /// 2..=8 points; every value finite; x in 0..=100 strictly increasing; y in 0..=1.
    /// The usize in the error is the index of the first bad point.
    pub fn new(points: &[(f32, f32)]) -> Result<Curve, CurveError> {
        if points.len() < 2 {
            return Err(CurveError::TooFewPoints);
        }
        if points.len() > MAX_CURVE_POINTS {
            return Err(CurveError::TooManyPoints);
        }
        for (i, &(x, y)) in points.iter().enumerate() {
            if !x.is_finite() || !y.is_finite() {
                return Err(CurveError::NotFinite(i));
            }
            if !(0.0..=100.0).contains(&x) {
                return Err(CurveError::XOutOfRange(i));
            }
            if !(0.0..=1.0).contains(&y) {
                return Err(CurveError::YOutOfRange(i));
            }
            if i > 0 && x <= points[i - 1].0 {
                return Err(CurveError::XNotIncreasing(i));
            }
        }
        let mut arr = ArrayVec::new();
        for &p in points {
            arr.push(p);
        }
        Ok(Curve { points: arr })
    }

    pub fn linear() -> Curve {
        Curve::new(&[(0.0, 1.0), (100.0, 0.0)]).expect("valid preset")
    }

    /// (1 - x/100)^2 at x = 0,20,35,50,65,80,90,100.
    pub fn square() -> Curve {
        Curve::new(&[
            (0.0, 1.0),
            (20.0, 0.64),
            (35.0, 0.4225),
            (50.0, 0.25),
            (65.0, 0.1225),
            (80.0, 0.04),
            (90.0, 0.01),
            (100.0, 0.0),
        ])
        .expect("valid preset")
    }

    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    pub fn sample(&self, x: f32) -> f32 {
        let p = &self.points;
        if !(x > p[0].0) {
            return p[0].1; // also catches NaN
        }
        if x >= p[p.len() - 1].0 {
            return p[p.len() - 1].1;
        }
        for i in 0..p.len() - 1 {
            let (x0, y0) = p[i];
            let (x1, y1) = p[i + 1];
            if x < x1 {
                if x == x0 {
                    return y0; // exact at every point
                }
                return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
            }
        }
        unreachable!("x is inside the curve range")
    }
}

impl TryFrom<Vec<(f32, f32)>> for Curve {
    type Error = CurveError;
    fn try_from(v: Vec<(f32, f32)>) -> Result<Self, Self::Error> {
        Curve::new(&v)
    }
}

impl From<Curve> for Vec<(f32, f32)> {
    fn from(c: Curve) -> Self {
        c.points.to_vec()
    }
}
