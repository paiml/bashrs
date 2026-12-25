#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]
    // `crate::*`, not `super::*`: this file is pulled in by lib_cont.rs via
    // `#[path = "lib_tests_oracle_creat.rs"] mod tests_extracted;`, so `super`
    // is lib_cont — not the crate root where Oracle/ErrorCategory/Corpus/
    // OracleConfig/ErrorFeatures/DriftStatus actually live. PMAT-229 renamed
    // the file into that submodule and `super::*` quietly stopped reaching
    // them; nothing built this member, so it stayed broken. See GH-214.
    use crate::*;

    #[test]
    fn test_oracle_creation() {
        let oracle = Oracle::new();
        assert_eq!(oracle.categories.len(), ErrorCategory::all().len());
        assert!(!oracle.is_trained());
    }

    #[test]
    fn test_fix_templates_coverage() {
        let oracle = Oracle::new();
        for category in ErrorCategory::all() {
            assert!(
                oracle.fix_templates.contains_key(category),
                "Missing fix template for {category:?}"
            );
        }
    }

    #[test]
    fn test_drift_detection_insufficient_data() {
        let mut oracle = Oracle::new();
        let status = oracle.check_drift(0.95);
        assert!(matches!(status, DriftStatus::NoDrift));
    }

    #[test]
    fn test_default_model_path() {
        let path = Oracle::default_model_path();
        assert!(path.to_string_lossy().contains("bashrs_oracle.apr"));
    }

    #[test]
    fn test_suggest_fix_fallback() {
        let oracle = Oracle::new();
        // Without training, should fall back to keyword classifier
        let suggestion = oracle.suggest_fix(127, "bash: foo: command not found", None);
        assert!(
            suggestion.contains("command") || suggestion.contains("Command"),
            "Got: {suggestion}"
        );
    }

    #[test]
    fn test_train_from_corpus() {
        let corpus = Corpus::generate_synthetic(100);
        let oracle = Oracle::train_from_corpus(&corpus, OracleConfig::default())
            .expect("Training should succeed");

        assert!(oracle.is_trained());

        // Should be able to classify after training
        let features = ErrorFeatures::extract(127, "command not found", None);
        let result = oracle.classify(&features);
        assert!(result.is_ok());
    }

    #[test]
    fn test_classify_error_convenience() {
        let corpus = Corpus::generate_synthetic(100);
        let oracle = Oracle::train_from_corpus(&corpus, OracleConfig::default())
            .expect("Training should succeed");

        let result = oracle
            .classify_error(127, "bash: foo: command not found", None)
            .expect("Classification should succeed");

        assert!(result.confidence > 0.0);
        assert!(result.suggested_fix.is_some());
    }

    proptest::proptest! {
        /// The property `Leads` of lean/ProvableContracts/Theorems/Oracle/Classify.lean
        #[test]
        #[allow(non_snake_case)]
        fn falsify_ORC_001_the_answer_leads_the_votes(
            votes in proptest::collection::vec(0_u16..=6, 0..12),
        ) {
            let trees = f32::from(votes.iter().sum::<u16>().max(1));
            let shares: Vec<f32> = votes.iter().map(|count| f32::from(*count) / trees).collect();
            let answer = leading_class(&shares);
            proptest::prop_assert_eq!(answer.is_none(), votes.iter().all(|count| *count == 0));
            if let Some((class, confidence)) = answer {
                proptest::prop_assert!((confidence * trees - f32::from(votes[class])).abs() < 1e-3);
                proptest::prop_assert!(votes.iter().all(|count| *count <= votes[class]));
                proptest::prop_assert!(votes[..class].iter().all(|count| *count < votes[class]));
            }
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn falsify_ORC_007_an_answer_needs_a_class() {
        assert_eq!(leading_class(&[]), None);
        assert_eq!(leading_class(&[0.0, 0.0]), None);
        assert_eq!(leading_class(&[f32::NAN, f32::NAN]), None);
        assert_eq!(leading_class(&[f32::NAN, 0.5]), None);
        assert_eq!(leading_class(&[0.5, f32::NAN]), None);
        assert_eq!(leading_class(&[-0.1, -0.0]), None);
        assert_eq!(leading_class(&[0.0, 0.1]), Some((1, 0.1)));
    }

    /// #1430: it was read as a trained model, and each answer was the first class with the confidence NaN
    #[test]
    #[allow(non_snake_case)]
    fn falsify_ORC_008_a_model_that_loads_answers() {
        let folder = tempfile::tempdir().expect("Failed to create temp dir");
        let path = folder.path().join("model.apr");
        let error = Oracle::new().save(&path).expect_err("nothing to save");
        assert!(error.to_string().contains("not trained"), "{error}");
        assert!(!path.exists());

        // The file that 8.0.0 wrote.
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

    /// The proof counts whole votes. The code compares shares in `f32`.
    #[test]
    #[allow(non_snake_case)]
    fn falsify_ORC_002_f32_keeps_the_order_of_the_votes() {
        for trees in 1_u16..=4096 {
            let share = |votes: u16| f32::from(votes) / f32::from(trees);
            assert!(
                (0..trees).all(|votes| share(votes) < share(votes + 1)),
                "{trees} trees"
            );
            assert!(share(trees) <= 1.0 && share(trees) >= 1.0, "{trees} trees");
        }
    }

    /// #1423: it looked for words in the numbers of the features, and always had 0.5
    #[test]
    fn test_1423_an_untrained_oracle_reads_the_message() {
        let oracle = Oracle::new();
        let result = oracle
            .classify_error(127, "bash: foo: command not found", None)
            .expect("Classification should succeed");
        assert_eq!(result.category, ErrorCategory::CommandNotFound);
        assert!(result.confidence > 0.6);
        let line = oracle.suggest_fix(127, "bash: foo: command not found", None);
        assert!(line.contains(result.category.name()), "{line}");

        let features = ErrorFeatures::extract(127, "bash: foo: command not found", None);
        let error = oracle
            .classify(&features)
            .expect_err("numbers need the forest");
        assert!(error.to_string().contains("not trained"), "{error}");
    }

    /// #1423: the confidence of a trained oracle was always 0.85
    #[test]
    fn test_1423_the_confidence_is_the_share_of_the_trees() {
        let corpus = Corpus::generate_synthetic(200);
        let config = OracleConfig {
            n_estimators: 10,
            ..OracleConfig::default()
        };
        let mut oracle = Oracle::train_from_corpus(&corpus, config).expect("Training should work");
        let folder = tempfile::tempdir().expect("Failed to create temp dir");
        let path = folder.path().join("model.apr");
        oracle.save(&path).expect("Save should succeed");
        let loaded = Oracle::load(&path).expect("Load should succeed");
        let messages = [
            "bash: foo: command not found",
            "unexpected EOF while looking for matching",
            "Permission denied",
            "xyz",
            "",
        ];
        for message in messages {
            let features = ErrorFeatures::extract(1, message, None);
            let result = oracle
                .classify(&features)
                .expect("Classification should work");
            let row = Matrix::from_vec(1, ErrorFeatures::SIZE, features.as_slice().to_vec());
            let predicted = oracle.classifier.predict(&row.expect("one row"));
            assert_eq!(
                result.category,
                ErrorCategory::from_label_index(predicted[0])
            );
            let trees = result.confidence * 10.0;
            assert!(
                trees >= 1.0 && (trees - trees.round()).abs() < 1e-4,
                "{trees}"
            );
            let again = loaded
                .classify(&features)
                .expect("Classification should work");
            assert_eq!(
                (again.category, again.confidence),
                (result.category, result.confidence)
            );
        }
        oracle.is_trained = false;
        assert!(oracle
            .classify(&ErrorFeatures::extract(1, "", None))
            .is_err());
    }

    #[test]
    fn test_save_and_load() {
        let corpus = Corpus::generate_synthetic(100);
        let oracle = Oracle::train_from_corpus(&corpus, OracleConfig::default())
            .expect("Training should succeed");

        let temp_dir = tempfile::tempdir().expect("Failed to create temp dir");
        let path = temp_dir.path().join("test_model.apr");

        oracle.save(&path).expect("Save should succeed");
        assert!(path.exists());

        let loaded = Oracle::load(&path).expect("Load should succeed");
        assert_eq!(loaded.categories.len(), oracle.categories.len());
        assert!(loaded.is_trained());
    }

    #[test]
    fn test_oracle_config_default() {
        let config = OracleConfig::default();
        assert_eq!(config.n_estimators, 100);
        assert_eq!(config.max_depth, 10);
        assert_eq!(config.random_state, Some(42));
    }
}
