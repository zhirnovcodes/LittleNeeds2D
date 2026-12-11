//! C8: need curves.

use ln_core::{Curve, CurveError};

#[test]
fn c8_need_curve() {
    let lin = Curve::linear();
    assert_eq!(lin.sample(0.0), 1.0);
    assert_eq!(lin.sample(100.0), 0.0);
    assert_eq!(lin.sample(50.0), 0.5);

    let sq = Curve::square();
    for &(x, y) in sq.points() {
        assert_eq!(sq.sample(x), y, "square must equal its point at x = {x}");
    }
    let mut prev = f32::INFINITY;
    for k in 0..=10_000u32 {
        let x = k as f32 * 0.01;
        let y = sq.sample(x);
        assert!(y <= prev, "square increases at x = {x}");
        prev = y;
        let exact = (1.0 - x / 100.0).powi(2);
        assert!((y - exact).abs() <= 0.0101, "square at x = {x} is {y}, exact {exact}");
    }

    assert_eq!(lin.sample(-5.0), 1.0);
    assert_eq!(lin.sample(150.0), 0.0);
    assert_eq!(lin.sample(f32::NAN), 1.0);

    assert_eq!(Curve::new(&[(0.0, 1.0)]), Err(CurveError::TooFewPoints));
    let nine: Vec<(f32, f32)> = (0..9).map(|i| (i as f32 * 10.0, 1.0 - i as f32 / 9.0)).collect();
    assert_eq!(Curve::new(&nine), Err(CurveError::TooManyPoints));
    assert_eq!(Curve::new(&[(0.0, 1.0), (0.0, 0.0)]), Err(CurveError::XNotIncreasing(1)));
    assert_eq!(Curve::new(&[(0.0, 1.0), (101.0, 0.0)]), Err(CurveError::XOutOfRange(1)));
    assert_eq!(Curve::new(&[(0.0, 1.0), (100.0, 1.5)]), Err(CurveError::YOutOfRange(1)));
    assert_eq!(Curve::new(&[(0.0, 1.0), (f32::NAN, 0.0)]), Err(CurveError::NotFinite(1)));
}
