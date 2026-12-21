#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use aprender::primitives::Matrix;
use aprender::tree::{DecisionTreeClassifier, GradientBoostingClassifier, RandomForestClassifier};
use serde_json::Value;

fn x_with(first: f32) -> [f32; WIDTH] {
    let mut x = [0.0_f32; WIDTH];
    x[0] = first;
    x
}

/// feature 0 <= 0.5 -> leaf 0.25, else leaf 0.75
fn stump(low: f32, high: f32) -> FlatTree {
    FlatTree::validated(vec![
        Node::Split {
            feature: 0,
            threshold: 0.5,
            right: 2,
        },
        Node::Leaf { value: low },
        Node::Leaf { value: high },
    ])
    .unwrap()
}

/// Toy data: label 1 when features 0 and 1 are both above 0.5.
fn toy(n: usize) -> (Matrix<f32>, Vec<usize>) {
    let mut data = Vec::new();
    let mut y = Vec::new();
    for i in 0..n {
        let a = (i % 10) as f32 / 10.0;
        let b = ((i / 10) % 10) as f32 / 10.0;
        let mut row = [0.0_f32; WIDTH];
        row[0] = a;
        row[1] = b;
        row[2] = ((i * 7) % 13) as f32 / 13.0;
        data.extend_from_slice(&row);
        y.push(usize::from(a > 0.5 && b > 0.5));
    }
    (Matrix::from_vec(n, WIDTH, data).unwrap(), y)
}

fn row_at(x: &Matrix<f32>, i: usize) -> [f32; WIDTH] {
    let mut r = [0.0_f32; WIDTH];
    for (j, slot) in r.iter_mut().enumerate() {
        *slot = x.get(i, j);
    }
    r
}

// TRAIN-007 : the compact format ------------------------------------------

#[test]
fn test_TRAIN_007_flat_tree_routes_by_threshold() {
    let t = stump(0.25, 0.75);
    assert_eq!(t.leaf_value(&x_with(0.5)), 0.25, "equal goes left");
    assert_eq!(t.leaf_value(&x_with(0.51)), 0.75);
    assert_eq!(t.len(), 3);
    assert!(!t.is_empty());
}

#[test]
fn test_TRAIN_007_round_trip_every_kind() {
    for model in [
        TriageModel::new(Kind::Single, 0.0, 0.0, vec![stump(0.25, 0.75)]),
        TriageModel::new(Kind::Mean, 0.0, 0.0, vec![stump(0.0, 1.0), stump(1.0, 0.0)]),
        TriageModel::new(Kind::Boosted, -1.5, 0.1, vec![stump(-2.0, 3.0); 4]),
    ] {
        let bytes = model.to_bytes();
        let back = TriageModel::from_bytes(&bytes).unwrap();
        assert_eq!(back, model);
        assert_eq!(back.to_bytes(), bytes);
        for v in [0.0, 0.4, 0.5, 0.9] {
            assert_eq!(back.score(&x_with(v)), model.score(&x_with(v)));
        }
    }
}

#[test]
fn test_TRAIN_007_scores_by_kind() {
    let single = TriageModel::new(Kind::Single, 0.0, 0.0, vec![stump(0.25, 0.75)]);
    assert_eq!(single.score(&x_with(0.9)), 0.75);
    let mean = TriageModel::new(Kind::Mean, 0.0, 0.0, vec![stump(0.0, 1.0), stump(0.0, 0.0)]);
    assert_eq!(mean.score(&x_with(0.9)), 0.5);
    assert_eq!(mean.tree_count(), 2);
    let boosted = TriageModel::new(Kind::Boosted, 0.0, 1.0, vec![stump(0.0, 0.0)]);
    assert_eq!(boosted.score(&x_with(0.9)), 0.5, "sigmoid(0)");
    let strong = TriageModel::new(Kind::Boosted, 0.0, 1.0, vec![stump(-30.0, 30.0)]);
    assert!(strong.score(&x_with(0.9)) > 0.999);
    assert!(strong.score(&x_with(0.1)) < 0.001);
    assert_eq!(strong.kind(), Kind::Boosted);
}

fn good_bytes() -> Vec<u8> {
    TriageModel::new(Kind::Single, 0.0, 0.0, vec![stump(0.25, 0.75)]).to_bytes()
}

#[test]
fn test_TRAIN_007_rejects_bad_magic_kind_width_and_truncation() {
    let good = good_bytes();
    assert!(TriageModel::from_bytes(&good).is_ok());
    let mut bad_magic = good.clone();
    bad_magic[0] ^= 0xff;
    assert!(TriageModel::from_bytes(&bad_magic).is_err());
    let mut bad_kind = good.clone();
    bad_kind[4] = 9;
    assert!(TriageModel::from_bytes(&bad_kind).is_err());
    let mut bad_width = good.clone();
    bad_width[5] = 31;
    assert!(TriageModel::from_bytes(&bad_width).is_err());
    for cut in 0..good.len() {
        assert!(
            TriageModel::from_bytes(&good[..cut]).is_err(),
            "cut at {cut} must be an error"
        );
    }
    let mut trailing = good;
    trailing.push(0);
    assert!(TriageModel::from_bytes(&trailing).is_err());
}

#[test]
fn test_TRAIN_007_rejects_unsafe_trees() {
    let leaf = |v: f32| Node::Leaf { value: v };
    let split = |feature: u8, threshold: f32, right: u32| Node::Split {
        feature,
        threshold,
        right,
    };
    // A child that points back (a loop), at itself, past the end, or a split
    // with no left child, a feature out of range, a NaN threshold or leaf.
    for nodes in [
        vec![],
        vec![split(0, 0.5, 0), leaf(0.0), leaf(1.0)],
        vec![split(0, 0.5, 1), leaf(0.0), leaf(1.0)],
        vec![split(0, 0.5, 3), leaf(0.0), leaf(1.0)],
        vec![split(0, 0.5, 2)],
        vec![split(32, 0.5, 2), leaf(0.0), leaf(1.0)],
        vec![split(0, f32::NAN, 2), leaf(0.0), leaf(1.0)],
        vec![leaf(f32::INFINITY)],
    ] {
        assert!(FlatTree::validated(nodes.clone()).is_err(), "{nodes:?}");
    }
}

#[test]
fn test_TRAIN_007_rejects_bad_tree_counts() {
    let mut bytes = good_bytes();
    // tree count field: after magic(4) kind(1) width(1) init(4) lr(4)
    bytes[14..18].copy_from_slice(&0_u32.to_le_bytes());
    assert!(TriageModel::from_bytes(&bytes).is_err());
    let mut two = good_bytes();
    two[14..18].copy_from_slice(&2_u32.to_le_bytes());
    assert!(
        TriageModel::from_bytes(&two).is_err(),
        "a single-tree model with two trees"
    );
    let mut huge = good_bytes();
    huge[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(TriageModel::from_bytes(&huge).is_err());
}

#[test]
fn test_TRAIN_007_rejects_non_finite_header() {
    let mut bytes = good_bytes();
    bytes[6..10].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(TriageModel::from_bytes(&bytes).is_err());
}

// TRAIN-007 : conversions agree with aprender --------------------------------

fn leaf(class: u64, gini: f64) -> Value {
    serde_json::json!({"class_label": class, "n_samples": 4, "impurity": gini})
}

#[test]
fn test_TRAIN_007_leaf_probability_from_gini() {
    // 3 positives and 1 negative: gini = 2 * 0.75 * 0.25 = 0.375, class 1.
    let p = leaf_probability(&leaf(1, 0.375)).unwrap();
    assert!((p - 0.75).abs() < 1e-6, "{p}");
    // The same impurity with class 0 is 3 negatives and 1 positive.
    let q = leaf_probability(&leaf(0, 0.375)).unwrap();
    assert!((q - 0.25).abs() < 1e-6, "{q}");
    // Pure leaves.
    assert_eq!(leaf_probability(&leaf(1, 0.0)).unwrap(), 1.0);
    assert_eq!(leaf_probability(&leaf(0, 0.0)).unwrap(), 0.0);
    // Impurity above 0.5 cannot happen for two classes; it reads as a tie.
    assert_eq!(leaf_probability(&leaf(1, 0.9)).unwrap(), 0.5);
    assert!(leaf_probability(&serde_json::json!({"impurity": 0.1})).is_err());
}

#[test]
fn test_TRAIN_007_leaf_vote_and_residual() {
    assert_eq!(leaf_vote(&leaf(0, 0.1)).unwrap(), 0.0);
    assert_eq!(leaf_vote(&leaf(1, 0.1)).unwrap(), 1.0);
    assert!(leaf_vote(&leaf(2, 0.1)).is_err());
    let r = serde_json::json!({"value": -0.25, "n_samples": 3, "impurity": 0.0});
    assert_eq!(leaf_residual(&r).unwrap(), -0.25);
    assert!(leaf_residual(&leaf(1, 0.1)).is_err());
}

#[test]
fn test_TRAIN_007_decision_tree_matches_aprender() {
    let (x, y) = toy(200);
    let mut t = DecisionTreeClassifier::new().with_max_depth(6);
    t.fit(&x, &y).unwrap();
    let model = TriageModel::from_decision_tree(&t).unwrap();
    assert_eq!(model.kind(), Kind::Single);
    let predicted = t.predict(&x);
    for (i, &class) in predicted.iter().enumerate() {
        let score = model.score(&row_at(&x, i));
        assert!(score != 0.5, "toy data separates; no tied leaf");
        assert_eq!(score > 0.5, class == 1, "row {i}");
    }
}

#[test]
fn test_TRAIN_007_forest_matches_aprender_votes() {
    let (x, y) = toy(200);
    let mut f = RandomForestClassifier::new(11)
        .with_max_depth(5)
        .with_random_state(7);
    f.fit(&x, &y).unwrap();
    let model = TriageModel::from_forest(&f).unwrap();
    assert_eq!(model.kind(), Kind::Mean);
    assert_eq!(model.tree_count(), 11);
    let proba = f.predict_proba(&x);
    for i in 0..y.len() {
        assert_eq!(proba.get(i, 1), model.score(&row_at(&x, i)), "row {i}");
    }
}

#[test]
fn test_TRAIN_007_boosting_matches_aprender() {
    let (x, y) = toy(200);
    let mut g = GradientBoostingClassifier::new()
        .with_n_estimators(20)
        .with_max_depth(3)
        .with_learning_rate(0.1);
    g.fit(&x, &y).unwrap();
    let model = TriageModel::from_boosting(&g, boosting_init(&y)).unwrap();
    assert_eq!(model.kind(), Kind::Boosted);
    let proba = g.predict_proba(&x).unwrap();
    for (i, p) in proba.iter().enumerate() {
        assert!(
            (p[1] - model.score(&row_at(&x, i))).abs() < 1e-5,
            "row {i}: {} vs {}",
            p[1],
            model.score(&row_at(&x, i))
        );
    }
}

#[test]
fn test_TRAIN_007_boosting_init_is_the_log_odds() {
    let y = [1_usize, 0, 0, 0];
    let want = (0.25_f32 / 0.75).ln();
    assert!((boosting_init(&y) - want).abs() < 1e-6);
    assert_eq!(boosting_init(&[1, 1]), 5.0, "clamped at the edge");
    assert_eq!(boosting_init(&[0, 0]), -5.0);
}

#[test]
fn test_TRAIN_007_model_bytes_do_not_carry_training_rows() {
    let (x, y) = toy(200);
    let mut f = RandomForestClassifier::new(5)
        .with_max_depth(3)
        .with_random_state(1);
    f.fit(&x, &y).unwrap();
    let model = TriageModel::from_forest(&f).unwrap();
    let serde_len = serde_json::to_vec(&f).unwrap().len();
    assert!(
        model.to_bytes().len() * 20 < serde_len,
        "compact {} vs serde {serde_len}",
        model.to_bytes().len()
    );
}
