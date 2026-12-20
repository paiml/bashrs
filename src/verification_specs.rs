//! Formal Verification Specifications for bashrs
//!
//! Design-by-contract specifications using Verus-style pre/postconditions.
//!
//! # Examples
//!
//! ```rust,ignore
//! use crate::verification_specs::config_contracts;
//! assert!(config_contracts::validate_size(5, 10));
//! ```
//!
//! ```rust,ignore
//! use crate::verification_specs::numeric_contracts;
//! assert!(numeric_contracts::is_valid_float(1.0));
//! ```
//!
//! ```rust,ignore
//! let result = numeric_contracts::normalize(5.0, 0.0, 10.0);
//! assert!((result - 0.5).abs() < f64::EPSILON);
//! ```
//!
//! ```rust,ignore
//! assert_eq!(numeric_contracts::checked_add(1, 2), Some(3));
//! ```
//!
//! ```rust,ignore
//! assert!(config_contracts::validate_index(3, 5));
//! ```

/// Configuration validation invariants
///
/// #[requires(max_size > 0)]
/// #[ensures(result.is_ok() ==> result.unwrap().max_size == max_size)]
/// #[ensures(result.is_ok() ==> result.unwrap().max_size > 0)]
/// #[ensures(max_size == 0 ==> result.is_err())]
/// #[invariant(self.max_size > 0)]
/// #[decreases(remaining)]
/// #[recommends(max_size <= 1_000_000)]
pub mod config_contracts {
    /// #[requires(size > 0)]
    /// #[ensures(result == true ==> size <= max)]
    /// #[ensures(result == false ==> size > max)]
    pub fn validate_size(size: usize, max: usize) -> bool {
        size <= max
    }

    /// #[requires(len > 0)]
    /// #[ensures(result == true ==> index < len)]
    /// #[ensures(result == false ==> index >= len)]
    pub fn validate_index(index: usize, len: usize) -> bool {
        index < len
    }

    /// #[requires(data.len() > 0)]
    /// #[ensures(result == data.len())]
    /// #[invariant(data.len() > 0)]
    pub fn validated_len(data: &[u8]) -> usize {
        data.len()
    }
}

/// Numeric invariants
///
/// #[invariant(self.value.is_finite())]
/// #[requires(a.is_finite() && b.is_finite())]
/// #[ensures(result.is_finite())]
/// #[decreases(iterations)]
/// #[recommends(iterations <= 10_000)]
pub mod numeric_contracts {
    /// #[requires(a >= 0 && b >= 0)]
    /// #[ensures(result.is_some() ==> result.unwrap() == a + b)]
    /// #[ensures(result.is_some() ==> result.unwrap() >= a)]
    /// #[ensures(result.is_some() ==> result.unwrap() >= b)]
    pub fn checked_add(a: u64, b: u64) -> Option<u64> {
        a.checked_add(b)
    }

    /// #[ensures(result == true ==> val.is_finite())]
    /// #[ensures(result == true ==> !val.is_nan())]
    /// #[ensures(result == false ==> val.is_nan() || val.is_infinite())]
    pub fn is_valid_float(val: f64) -> bool {
        val.is_finite()
    }

    /// #[requires(max > min)]
    /// #[requires(val.is_finite() && min.is_finite() && max.is_finite())]
    /// #[ensures(result >= 0.0 && result <= 1.0)]
    /// #[invariant(max > min)]
    pub fn normalize(val: f64, min: f64, max: f64) -> f64 {
        debug_assert!(max > min);
        if val <= min {
            return 0.0;
        }
        if val >= max {
            return 1.0;
        }
        let range = max - min;
        // `max - min` overflows to infinity when the ends are far apart (#1278);
        // halving every term first keeps each difference finite.
        let ratio = if range.is_finite() {
            (val - min) / range
        } else {
            (val / 2.0 - min / 2.0) / (max / 2.0 - min / 2.0)
        };
        ratio.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_validate_size() {
        assert!(config_contracts::validate_size(5, 10));
        assert!(!config_contracts::validate_size(11, 10));
    }
    #[test]
    fn test_validate_index() {
        assert!(config_contracts::validate_index(0, 5));
        assert!(!config_contracts::validate_index(5, 5));
    }
    #[test]
    fn test_checked_add() {
        assert_eq!(numeric_contracts::checked_add(1, 2), Some(3));
        assert_eq!(numeric_contracts::checked_add(u64::MAX, 1), None);
    }
    #[test]
    fn test_is_valid_float() {
        assert!(numeric_contracts::is_valid_float(1.0));
        assert!(!numeric_contracts::is_valid_float(f64::NAN));
    }
    #[test]
    fn test_normalize() {
        assert!((numeric_contracts::normalize(5.0, 0.0, 10.0) - 0.5).abs() < f64::EPSILON);
    }

    /// Finite values at and near the ends of the `f64` range (#1278).
    const EXTREMES: [f64; 13] = [
        -f64::MAX,
        -f64::MAX / 2.0,
        -1.0e300,
        -1.0,
        -f64::MIN_POSITIVE,
        -0.0,
        0.0,
        f64::MIN_POSITIVE,
        1.0,
        1.0e300,
        f64::MAX / 2.0,
        f64::MAX * 0.75,
        f64::MAX,
    ];

    #[test]
    fn test_1278_normalize_range_overflow_is_not_nan() {
        // `max - min` and `val - min` both overflow to infinity here.
        let got = numeric_contracts::normalize(f64::MAX, -f64::MAX, f64::MAX);
        assert!(!got.is_nan(), "normalize returned NaN");
        assert!((0.0..=1.0).contains(&got), "{got}");
    }

    #[test]
    fn test_1278_normalize_extreme_grid_stays_in_unit_interval() {
        let mut checked = 0;
        for (i, min) in EXTREMES.iter().enumerate() {
            for max in &EXTREMES[i + 1..] {
                if max <= min {
                    continue; // -0.0 and 0.0 are equal
                }
                for val in EXTREMES {
                    let got = numeric_contracts::normalize(val, *min, *max);
                    assert!(
                        (0.0..=1.0).contains(&got),
                        "normalize({val:e}, {min:e}, {max:e}) = {got}"
                    );
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 77 * 13);
    }

    #[test]
    fn test_1278_normalize_ends_are_exact() {
        for (i, min) in EXTREMES.iter().enumerate() {
            for max in &EXTREMES[i + 1..] {
                if max <= min {
                    continue;
                }
                assert_eq!(numeric_contracts::normalize(*min, *min, *max), 0.0);
                assert_eq!(numeric_contracts::normalize(*max, *min, *max), 1.0);
                assert_eq!(numeric_contracts::normalize(-f64::MAX, *min, *max), 0.0);
                assert_eq!(numeric_contracts::normalize(f64::MAX, *min, *max), 1.0);
            }
        }
    }

    #[test]
    fn test_1278_normalize_is_monotone_across_the_overflow_branch() {
        // The range overflows, so the halved form is used; the midpoint is 0.5.
        let (min, max) = (-f64::MAX, f64::MAX);
        let points = [-f64::MAX, -1.0e300, -1.0, 0.0, 1.0, 1.0e300, f64::MAX];
        let got = points.map(|v| numeric_contracts::normalize(v, min, max));
        assert!(got.windows(2).all(|w| w[0] <= w[1]), "{got:?}");
        assert!((got[3] - 0.5).abs() < 1e-12, "{}", got[3]);
    }
}

/// Kani bounded model checking proofs
///
/// These proofs verify arithmetic safety and contract invariants
/// using CBMC-based symbolic execution.
#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn verify_checked_add_no_overflow() {
        let a: u64 = kani::any();
        let b: u64 = kani::any();
        let result = numeric_contracts::checked_add(a, b);
        if let Some(sum) = result {
            assert!(sum >= a);
            assert!(sum >= b);
        }
    }

    #[kani::proof]
    fn verify_normalize_bounds() {
        let val: f64 = kani::any();
        let min: f64 = kani::any();
        let max: f64 = kani::any();
        kani::assume(max > min);
        kani::assume(val.is_finite() && min.is_finite() && max.is_finite());
        let result = numeric_contracts::normalize(val, min, max);
        assert!(result >= 0.0 && result <= 1.0);
    }

    #[kani::proof]
    fn verify_validate_index_bounds() {
        let index: usize = kani::any();
        let len: usize = kani::any();
        kani::assume(len > 0);
        let valid = config_contracts::validate_index(index, len);
        if valid {
            assert!(index < len);
        }
    }
}
