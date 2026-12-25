#![allow(clippy::expect_used)]

use crate::*;

#[test]
#[allow(non_snake_case)]
fn falsify_ORC_007_an_answer_needs_a_vote() {
    assert_eq!(leading_class(&[]), None);
    assert_eq!(leading_class(&[0.0, 0.0]), None);
    assert_eq!(leading_class(&[f32::NAN, f32::NAN]), None);
    assert_eq!(leading_class(&[f32::NAN, 0.5]), None);
    assert_eq!(leading_class(&[0.5, f32::NAN]), None);
    assert_eq!(leading_class(&[-0.1, -0.0]), None);
    assert_eq!(leading_class(&[1.0]), Some((0, 1.0)));
    assert_eq!(leading_class(&[0.0, 0.1]), Some((1, 0.1)));
}

/// #1430: a tree-less model was read as trained, and each answer was the first class with NaN confidence.
#[test]
#[allow(non_snake_case)]
fn falsify_ORC_008_a_model_that_loads_answers() {
    let folder = tempfile::tempdir().expect("Failed to create temp dir");
    let path = folder.path().join("model.apr");
    let error = Oracle::new().save(&path).expect_err("nothing to save");
    assert!(error.to_string().contains("not trained"), "{error}");
    assert!(!path.exists());

    // A model file saved without training (no trees).
    let empty = RandomForestClassifier::new(10);
    format::save(
        &empty,
        ModelType::RandomForest,
        &path,
        SaveOptions::default(),
    )
    .expect("a model without trees can be written");
    let error = Oracle::load(&path).err().expect("a model without trees");
    assert!(error.to_string().contains("has no trees"), "{error}");
    assert!(vote(&empty, &[1.0; ErrorFeatures::SIZE])
        .expect("one row")
        .is_none());

    let config = OracleConfig {
        n_estimators: 3,
        ..OracleConfig::default()
    };
    let corpus = Corpus::generate_synthetic(60);
    let oracle = Oracle::train_from_corpus(&corpus, config).expect("Training should work");
    oracle.save(&path).expect("Save should succeed");
    let loaded = Oracle::load(&path).expect("Load should succeed");
    for number in [f32::MIN, -1.0, 0.0, 0.5, 1.0, 200.0, f32::MAX] {
        let answer = vote(&loaded.classifier, &[number; ErrorFeatures::SIZE]);
        assert!(answer.expect("one row").is_some(), "{number}");
    }
}
