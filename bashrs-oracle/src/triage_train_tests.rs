#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use crate::triage_data::{priority, resolve, without_source};
use crate::triage_labels::{script_hash, split_of_hash};
use crate::triage_metrics::{
    best_mcc_threshold, confusion_at, threshold_for_recall, Confusion, ThresholdSource, NOTHING,
};
use crate::triage_model::TriageModel;

// Fixture -------------------------------------------------------------------

/// A small deterministic generator (no `rand`).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as f64 / (1_u64 << 31) as f64
    }
}

const CODES: [&str; 6] = ["SC2086", "SC2046", "DET001", "IDEM002", "SEC010", "SC2154"];
const SOURCES: [&str; 4] = ["corpus", "mutation", "shellcheck_diff", "fix_history"];

struct Spec {
    hash: String,
    source: &'static str,
    code: &'static str,
    line: usize,
    features: Vec<f64>,
    label: u8,
    rule: &'static str,
}

fn line_of(s: &Spec) -> String {
    serde_json::json!({
        "script_hash": s.hash,
        "source": s.source,
        "code": s.code,
        "severity": "warning",
        "start_line": s.line,
        "start_col": 1,
        "end_line": s.line,
        "end_col": 5,
        "file_kind": "shell",
        "features": s.features,
        "label": s.label,
        "label_rule": s.rule,
        "split": split_of_hash(&s.hash).name(),
    })
    .to_string()
}

/// `n` rows. When `learnable`, the label is a function of features 0 and 1
/// (not of the code), so trees can beat the keyword baseline; otherwise the
/// label is fixed by the code (up to a small flip rate), so the keyword
/// baseline is as good as anything.
fn fixture(n: usize, learnable: bool, seed: u64) -> Vec<Spec> {
    let mut rng = Lcg(seed);
    (0..n)
        .map(|i| {
            let code_ix = i % CODES.len();
            let mut features: Vec<f64> = (0..32).map(|_| rng.next()).collect();
            let label = if learnable {
                u8::from(features[0] > 0.6 && features[1] > 0.5)
            } else {
                let by_code = u8::from(code_ix < 2);
                let flip = rng.next() < 0.03;
                features[0] = rng.next();
                by_code ^ u8::from(flip)
            };
            Spec {
                hash: script_hash(&format!("script-{seed}-{i}")),
                source: SOURCES[i % SOURCES.len()],
                code: CODES[code_ix],
                line: 1 + i % 7,
                features,
                label,
                rule: "fixture",
            }
        })
        .collect()
}

fn text_of(specs: &[Spec]) -> String {
    specs.iter().map(|s| line_of(s) + "\n").collect()
}

fn learnable_text() -> String {
    text_of(&fixture(1500, true, 1))
}

fn spec(source: &'static str, label: u8, hash: &str) -> Spec {
    Spec {
        hash: hash.to_string(),
        source,
        code: "SC2086",
        line: 3,
        features: vec![0.5; 32],
        label,
        rule: "r",
    }
}

fn hash_in(split: Split, tag: &str) -> String {
    (0..)
        .map(|i| script_hash(&format!("{tag}{i}")))
        .find(|h| split_of_hash(h) == split)
        .expect("a hash in every split exists")
}

// TRAIN-001 : strict row parser ----------------------------------------------

#[test]
fn test_TRAIN_001_parse_reads_every_field() {
    let s = fixture(3, true, 9);
    let rows = parse_rows(&text_of(&s)).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].code, s[0].code);
    assert_eq!(rows[0].script_hash, s[0].hash);
    assert_eq!(rows[0].label, s[0].label);
    assert_eq!(rows[0].features[0], s[0].features[0] as f32);
    assert_eq!(rows[1].start_line, s[1].line);
    assert_eq!(rows[0].source.name(), s[0].source);
    assert_eq!(rows[0].split, split_of_hash(&s[0].hash));
}

fn mutate(field: &str, value: serde_json::Value) -> String {
    let s = fixture(1, true, 4);
    let mut v: serde_json::Value = serde_json::from_str(&line_of(&s[0])).unwrap();
    v[field] = value;
    v.to_string()
}

#[test]
fn test_TRAIN_001_parse_rejects_every_fault_and_names_the_line() {
    let good = line_of(&fixture(1, true, 4)[0]);
    let cases = [
        mutate("label", 2.into()),
        mutate("source", "elsewhere".into()),
        mutate("split", "dev".into()),
        mutate("script_hash", "abc".into()),
        mutate("script_hash", "G".repeat(64).into()),
        mutate("features", vec![0.5; 31].into()),
        mutate("features", vec![1.5; 32].into()),
        mutate("features", vec![-0.1; 32].into()),
        mutate("start_line", "x".into()),
        mutate("extra", 1.into()),
        "not json".to_string(),
        String::new(),
    ];
    for bad in cases {
        let text = format!("{good}\n{bad}\n");
        let err = parse_rows(&text).expect_err(&bad);
        assert!(err.0.starts_with("line 2:"), "{}: {}", bad, err.0);
    }
}

#[test]
fn test_TRAIN_001_parse_rejects_missing_field_nan_and_empty_input() {
    let mut v: serde_json::Value = serde_json::from_str(&line_of(&fixture(1, true, 4)[0])).unwrap();
    v.as_object_mut().unwrap().remove("label_rule");
    assert!(parse_rows(&v.to_string()).is_err());
    assert!(parse_rows("").is_err());
    assert!(parse_rows("\n").is_err());
}

#[test]
fn test_TRAIN_001_parse_rejects_a_script_in_two_splits() {
    let mut a = spec("corpus", 0, &hash_in(Split::Train, "p"));
    let mut b = spec("mutation", 0, &a.hash);
    b.line = 9;
    let mut text = line_of(&a) + "\n";
    let mut json: serde_json::Value = serde_json::from_str(&line_of(&b)).unwrap();
    json["split"] = "test".into();
    text.push_str(&json.to_string());
    let err = parse_rows(&text).unwrap_err();
    assert!(
        err.0.contains("line 2") && err.0.contains("splits"),
        "{}",
        err.0
    );
    a.line = 1;
}

// TRAIN-002 : conflict rule -----------------------------------------------------

fn samples(specs: &[Spec]) -> Vec<Sample> {
    parse_rows(&text_of(specs)).unwrap()
}

#[test]
fn test_TRAIN_002_priority_order_is_the_documented_one() {
    let order = [
        Source::FixHistory,
        Source::ShellcheckDiff,
        Source::Wild,
        Source::Mutation,
        Source::Corpus,
    ];
    for pair in order.windows(2) {
        assert!(priority(pair[0]) < priority(pair[1]), "{pair:?}");
    }
}

#[test]
fn test_TRAIN_002_resolve_keeps_the_best_source_and_counts_drops() {
    let h = hash_in(Split::Train, "c");
    let rows = samples(&[
        spec("corpus", 0, &h),
        spec("shellcheck_diff", 1, &h),
        spec("mutation", 1, &h),
    ]);
    let (kept, stats) = resolve(&rows);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].source, Source::ShellcheckDiff);
    assert_eq!(kept[0].label, 1);
    assert_eq!(stats.input_rows, 3);
    assert_eq!(stats.kept, 1);
    assert_eq!(stats.merged_same_label, 1, "the mutation row agrees");
    assert_eq!(stats.dropped_conflicting, 1, "the corpus row disagrees");
    assert_eq!(stats.dropped_conflicting_by_source["corpus"], 1);
    assert!(!stats.dropped_conflicting_by_source.contains_key("mutation"));
}

#[test]
fn test_TRAIN_002_fix_history_beats_shellcheck_and_wild_beats_mutation() {
    let h = hash_in(Split::Train, "d");
    let (kept, _) = resolve(&samples(&[
        spec("shellcheck_diff", 0, &h),
        spec("fix_history", 1, &h),
    ]));
    assert_eq!((kept[0].source, kept[0].label), (Source::FixHistory, 1));
    let g = hash_in(Split::Train, "e");
    let (kept, _) = resolve(&samples(&[spec("mutation", 1, &g), spec("wild", 0, &g)]));
    assert_eq!((kept[0].source, kept[0].label), (Source::Wild, 0));
}

/// The whole of F-LT-017 in one test: the fixed priority ladder, independence
/// from row order, drops counted per losing source, and ablation resolving
/// again after a source is dropped.
#[test]
fn test_TRAIN_002_conflicting_labels_priority_order_counts_and_ablation() {
    // Priority: each source beats every source after it in the ladder. The
    // winner's label is 1 and the loser's 0, so a wrong winner flips the label.
    let ladder = [
        "fix_history",
        "shellcheck_diff",
        "wild",
        "mutation",
        "corpus",
    ];
    for (i, high) in ladder.iter().enumerate() {
        for low in &ladder[i + 1..] {
            let h = hash_in(Split::Train, &format!("{high}-{low}"));
            for pair in [
                [spec(high, 1, &h), spec(low, 0, &h)],
                [spec(low, 0, &h), spec(high, 1, &h)],
            ] {
                let (kept, stats) = resolve(&samples(&pair));
                assert_eq!(kept.len(), 1, "{high} over {low}");
                assert_eq!(kept[0].source.name(), *high, "{high} over {low}");
                assert_eq!(kept[0].label, 1, "{high} over {low}");
                assert_eq!(stats.dropped_conflicting, 1);
                assert_eq!(stats.dropped_conflicting_by_source[*low], 1);
                assert_eq!(stats.dropped_conflicting_by_source.len(), 1);
            }
        }
    }
    // Row order: all five sources on one diagnostic, in every rotation and
    // reversed, give the same kept row and the same counts.
    let h = hash_in(Split::Train, "all-five");
    let mut rows: Vec<Spec> = ladder
        .iter()
        .enumerate()
        .map(|(i, s)| spec(s, u8::from(i % 2 == 0), &h))
        .collect();
    let (first_kept, first_stats) = resolve(&samples(&rows));
    assert_eq!(first_kept[0].source, Source::FixHistory);
    assert_eq!(first_stats.input_rows, 5);
    // wild and corpus agree with the winner (label 1); the other two disagree.
    assert_eq!(first_stats.merged_same_label, 2);
    assert_eq!(first_stats.dropped_conflicting, 2);
    assert_eq!(
        first_stats.dropped_conflicting_by_source["shellcheck_diff"],
        1
    );
    assert_eq!(first_stats.dropped_conflicting_by_source["mutation"], 1);
    for step in 0..10 {
        if step == 5 {
            rows.reverse();
        }
        rows.rotate_left(1);
        let (kept, stats) = resolve(&samples(&rows));
        assert_eq!(kept, first_kept, "order {step}");
        assert_eq!(stats, first_stats, "order {step}");
    }
    // Ablation: drop the winner from the raw rows and the next source in the
    // ladder wins, with its own label.
    let train_raw = samples(&[spec("corpus", 0, &h), spec("shellcheck_diff", 1, &h)]);
    let (train, _) = resolve(&train_raw);
    assert_eq!(train[0].label, 1);
    let data = Data {
        train_raw,
        train,
        val: Vec::new(),
        test: Vec::new(),
        splits: BTreeMap::new(),
    };
    let dropped = ablate(&data, None, Source::ShellcheckDiff, 42);
    assert_eq!(dropped.raw_rows_removed, 1);
    assert_eq!(dropped.train_rows_after, 1, "the corpus row came back");
    let (after, _) = resolve(&without_source(&data.train_raw, Source::ShellcheckDiff));
    assert_eq!((after[0].source, after[0].label), (Source::Corpus, 0));
}

#[test]
fn test_TRAIN_002_same_source_conflict_takes_the_lower_label_in_any_order() {
    let h = hash_in(Split::Train, "f");
    let a = spec("corpus", 1, &h);
    let b = spec("corpus", 0, &h);
    let forward = resolve(&samples(&[spec("corpus", 1, &h), spec("corpus", 0, &h)])).0;
    let backward = resolve(&samples(&[b, a])).0;
    assert_eq!(forward, backward);
    assert_eq!(forward[0].label, 0);
}

#[test]
fn test_TRAIN_002_different_keys_do_not_conflict() {
    let h = hash_in(Split::Train, "g");
    let mut b = spec("corpus", 1, &h);
    b.line = 4;
    let (kept, stats) = resolve(&samples(&[spec("corpus", 0, &h), b]));
    assert_eq!(kept.len(), 2);
    assert_eq!(stats.dropped_conflicting + stats.merged_same_label, 0);
    let mut c = spec("corpus", 1, &h);
    c.code = "SC2046";
    let (kept, _) = resolve(&samples(&[spec("corpus", 0, &h), c]));
    assert_eq!(kept.len(), 2, "the code is part of the key");
}

#[test]
fn test_TRAIN_002_without_source_removes_only_that_source() {
    let rows = samples(&fixture(40, true, 3));
    let kept = without_source(&rows, Source::Mutation);
    assert_eq!(
        kept.len(),
        rows.iter().filter(|r| r.source != Source::Mutation).count()
    );
    assert!(kept.iter().all(|r| r.source != Source::Mutation));
}

// TRAIN-005 : metrics ----------------------------------------------------------

#[test]
fn test_TRAIN_005_mcc_known_values() {
    let perfect = Confusion {
        tp: 5,
        fp: 0,
        tn: 5,
        fn_: 0,
    };
    assert_eq!(perfect.mcc(), 1.0);
    let inverted = Confusion {
        tp: 0,
        fp: 5,
        tn: 0,
        fn_: 5,
    };
    assert_eq!(inverted.mcc(), -1.0);
    let c = Confusion {
        tp: 6,
        fp: 2,
        tn: 8,
        fn_: 4,
    };
    let want = (6.0 * 8.0 - 2.0 * 4.0) / ((8.0_f64 * 10.0 * 10.0 * 12.0).sqrt());
    assert!((c.mcc() - want).abs() < 1e-12);
    assert_eq!(
        Confusion {
            tp: 0,
            fp: 0,
            tn: 9,
            fn_: 1
        }
        .mcc(),
        0.0,
        "no positive predicted"
    );
    assert_eq!(Confusion::default().mcc(), 0.0);
}

#[test]
fn test_TRAIN_005_precision_and_recall_are_none_when_undefined() {
    let c = Confusion {
        tp: 0,
        fp: 0,
        tn: 4,
        fn_: 0,
    };
    assert_eq!(c.precision(), None);
    assert_eq!(c.recall(), None);
    let d = Confusion {
        tp: 3,
        fp: 1,
        tn: 0,
        fn_: 1,
    };
    assert_eq!(d.precision(), Some(0.75));
    assert_eq!(d.recall(), Some(0.75));
}

#[test]
fn test_TRAIN_005_confusion_is_positive_at_or_above_the_threshold() {
    let scores = [0.2, 0.5, 0.5, 0.9];
    let labels = [0, 1, 0, 1];
    let c = confusion_at(&scores, &labels, 0.5);
    assert_eq!((c.tp, c.fp, c.tn, c.fn_), (2, 1, 1, 0));
    let c = confusion_at(&scores, &labels, 0.51);
    assert_eq!((c.tp, c.fp, c.tn, c.fn_), (1, 0, 2, 1));
    let none = confusion_at(&scores, &labels, NOTHING);
    assert_eq!((none.tp, none.fp), (0, 0));
}

#[test]
fn test_TRAIN_005_best_threshold_maximises_mcc_and_prefers_the_smallest() {
    // Perfect separation between 0.4 and 0.6: any threshold in (0.4, 0.6] is
    // perfect; the candidates are the scores, so the smallest is 0.6.
    let scores = [0.1, 0.4, 0.6, 0.9];
    let labels = [0, 0, 1, 1];
    assert_eq!(best_mcc_threshold(&scores, &labels), Some(0.6));
    // Positives at 0.3, 0.7; a negative at 0.5: best is 0.7 (MCC 0.577),
    // 0.3 gives 0.0.
    let scores = [0.3, 0.5, 0.7, 0.1];
    let labels = [1, 0, 1, 0];
    let t = best_mcc_threshold(&scores, &labels).unwrap();
    let mcc = |t| confusion_at(&scores, &labels, t).mcc();
    for other in [0.1, 0.3, 0.5, 0.7, NOTHING] {
        assert!(mcc(t) >= mcc(other), "{t} vs {other}");
    }
}

#[test]
fn test_TRAIN_005_best_threshold_none_without_two_classes() {
    assert_eq!(best_mcc_threshold(&[0.1, 0.9], &[1, 1]), None);
    assert_eq!(best_mcc_threshold(&[0.1, 0.9], &[0, 0]), None);
    assert_eq!(best_mcc_threshold(&[], &[]), None);
}

#[test]
fn test_TRAIN_005_constant_scores_predict_nothing_or_everything_never_beat_zero() {
    let t = best_mcc_threshold(&[0.5; 6], &[1, 0, 1, 0, 0, 0]).unwrap();
    assert_eq!(confusion_at(&[0.5; 6], &[1, 0, 1, 0, 0, 0], t).mcc(), 0.0);
}

#[test]
fn test_TRAIN_005_recall_threshold_is_the_highest_that_reaches_the_recall() {
    // 20 positives scored 0.80..=0.99, 20 negatives scored 0.0..=0.19.
    let mut scores: Vec<f64> = (0..20).map(|i| 0.80 + f64::from(i) / 100.0).collect();
    scores.extend((0..20).map(|i| f64::from(i) / 100.0));
    let mut labels = vec![1_u8; 20];
    labels.extend(vec![0_u8; 20]);
    // 95% of 20 is 19: the 19th highest positive is 0.81.
    let t = threshold_for_recall(&scores, &labels, 95).unwrap();
    assert!((t - 0.81).abs() < 1e-12, "{t}");
    let t100 = threshold_for_recall(&scores, &labels, 100).unwrap();
    assert!((t100 - 0.80).abs() < 1e-12);
    assert_eq!(threshold_for_recall(&scores, &[0; 40], 95), None);
}

#[test]
fn test_TRAIN_005_recall_threshold_handles_ties_as_one_step() {
    // Two positives tie at 0.7 with a negative: one cannot take just one.
    let scores = [0.7, 0.7, 0.7, 0.1];
    let labels = [1, 1, 0, 0];
    assert_eq!(threshold_for_recall(&scores, &labels, 95), Some(0.7));
    let c = confusion_at(&scores, &labels, 0.7);
    assert_eq!(c.precision(), Some(2.0 / 3.0));
}

#[test]
fn test_TRAIN_005_quality_chooses_on_validation_and_reports_on_test() {
    use crate::triage_metrics::quality;
    // Validation separates at 0.6; test has the same scores but one positive
    // below the threshold, so test MCC differs from validation MCC.
    let val_s = [0.1, 0.2, 0.7, 0.9];
    let val_l = [0, 0, 1, 1];
    let test_s = [0.1, 0.7, 0.5, 0.9];
    let test_l = [0, 0, 1, 1];
    let q = quality(&val_s, &val_l, &test_s, &test_l);
    assert_eq!(q.threshold, 0.7);
    assert_eq!(q.threshold_source, ThresholdSource::Validation);
    assert_eq!(q.val_mcc, 1.0);
    let want = confusion_at(&test_s, &test_l, 0.7);
    assert_eq!(q.test_confusion, want);
    assert_eq!(q.test_mcc, want.mcc());
    assert!(q.test_mcc < 1.0);
    let r = q.at_95_recall.unwrap();
    assert_eq!(r.threshold, 0.7);
    assert_eq!(r.test_precision, Some(0.5));
    assert_eq!(r.test_recall, Some(0.5));
}

#[test]
fn test_TRAIN_005_quality_falls_back_to_one_half_without_a_guide() {
    use crate::triage_metrics::quality;
    let q = quality(&[0.9], &[1], &[0.4, 0.6], &[0, 1]);
    assert_eq!(q.threshold, 0.5);
    assert_eq!(q.threshold_source, ThresholdSource::Default);
    assert_eq!(q.test_mcc, 1.0);
    let none = quality(&[], &[], &[0.4], &[1]);
    assert!(none.at_95_recall.is_none());
}

// TRAIN-003 / TRAIN-004 : baselines and models -----------------------------------

#[test]
fn test_TRAIN_003_majority_and_keyword_scores() {
    let rows = samples(&fixture(600, false, 5));
    let train = in_split(&rows, Split::Train);
    let majority = train_majority(&train);
    let rate = train.iter().filter(|r| r.label == 1).count() as f64 / train.len() as f64;
    assert!(majority.scores(&train).unwrap().iter().all(|&s| s == rate));
    let keyword = train_keyword(&train);
    let scores = keyword.scores(&train).unwrap();
    for (r, s) in train.iter().zip(&scores) {
        let same: Vec<_> = train.iter().filter(|t| t.code == r.code).collect();
        let want = same.iter().filter(|t| t.label == 1).count() as f64 / same.len() as f64;
        assert_eq!(*s, want, "{}", r.code);
    }
}

#[test]
fn test_TRAIN_003_keyword_uses_the_global_rate_for_an_unseen_code() {
    let rows = samples(&fixture(600, false, 5));
    let train = in_split(&rows, Split::Train);
    let keyword = train_keyword(&train);
    let mut unseen = train[0].clone();
    unseen.code = "SC9999".to_string();
    let rate = train.iter().filter(|r| r.label == 1).count() as f64 / train.len() as f64;
    assert_eq!(keyword.scores(&[unseen]).unwrap(), vec![rate]);
}

#[test]
fn test_TRAIN_003_keyword_family_is_a_fixed_rule() {
    let rows = samples(&fixture(12, true, 5));
    let scores = Scorer::KeywordFamily.scores(&rows).unwrap();
    for (r, s) in rows.iter().zip(scores) {
        let want =
            r.code.starts_with("SEC") || r.code.starts_with("DET") || r.code.starts_with("IDEM");
        assert_eq!(s == 1.0, want, "{}", r.code);
    }
}

#[test]
fn test_TRAIN_003_knn_scores_a_training_row_by_its_neighbours() {
    let rows = samples(&fixture(300, true, 5));
    let train = in_split(&rows, Split::Train);
    let knn = train_knn(&train).unwrap();
    let scores = knn.scores(&train[..20]).unwrap();
    assert!(scores.iter().all(|s| (0.0..=1.0).contains(s)));
    // A row is its own nearest neighbour: at least 1 of 5 votes is its label.
    for (r, s) in train.iter().zip(&scores) {
        if r.label == 1 {
            assert!(*s >= 0.2, "{s}");
        }
    }
    assert_eq!(knn.size_bytes(), train.len() * (32 * 4 + 1));
    assert!(train_knn(&[]).is_err());
}

#[test]
fn test_TRAIN_004_single_class_training_is_an_error_not_a_panic() {
    let rows = samples(&fixture(400, true, 5));
    let mut train = in_split(&rows, Split::Train);
    for r in &mut train {
        r.label = 0;
    }
    for kind in TreeKind::ALL {
        let err = train_tree(kind, &train, 42).err().expect("must fail");
        assert!(err.0.contains("single-class"), "{}", err.0);
    }
    assert!(train_tree(TreeKind::DecisionTree, &[], 42).is_err());
}

#[test]
fn test_TRAIN_004_trees_learn_a_learnable_label() {
    let rows = samples(&fixture(1500, true, 6));
    let train = in_split(&rows, Split::Train);
    let test = in_split(&rows, Split::Test);
    let labels: Vec<u8> = test.iter().map(|r| r.label).collect();
    for kind in TreeKind::ALL {
        let model = train_tree(kind, &train, 42).unwrap();
        let scores = model.scores(&test).unwrap();
        let right = scores
            .iter()
            .zip(&labels)
            .filter(|(s, l)| (**s >= 0.5) == (**l == 1))
            .count();
        assert!(
            right * 100 >= test.len() * 90,
            "{}: {right} of {}",
            kind.name(),
            test.len()
        );
        assert!(model.model().is_some());
        assert!(model.size_bytes() > 0);
    }
}

#[test]
fn test_TRAIN_004_seed_changes_only_the_forest() {
    let rows = samples(&fixture(900, true, 6));
    let train = in_split(&rows, Split::Train);
    let bytes = |kind, seed| {
        train_tree(kind, &train, seed)
            .unwrap()
            .model()
            .unwrap()
            .to_bytes()
    };
    assert_eq!(
        bytes(TreeKind::DecisionTree, 1),
        bytes(TreeKind::DecisionTree, 2)
    );
    assert_eq!(
        bytes(TreeKind::GradientBoosting, 1),
        bytes(TreeKind::GradientBoosting, 2)
    );
    assert_ne!(
        bytes(TreeKind::RandomForest, 1),
        bytes(TreeKind::RandomForest, 2)
    );
    assert_eq!(
        bytes(TreeKind::RandomForest, 7),
        bytes(TreeKind::RandomForest, 7)
    );
}

#[test]
fn test_TRAIN_004_hyper_parameters_are_the_documented_ones() {
    assert_eq!(HYPER.forest_trees % 2, 1, "an odd forest has no tied vote");
    assert_eq!(HYPER.knn_k, 5);
    assert_eq!(HYPER.decision_tree_max_depth, 8);
    assert_eq!(HYPER.boosting_trees, 100);
    let rows = samples(&fixture(900, true, 6));
    let train = in_split(&rows, Split::Train);
    let forest = train_tree(TreeKind::RandomForest, &train, 3).unwrap();
    assert_eq!(forest.model().unwrap().tree_count(), HYPER.forest_trees);
    let boost = train_tree(TreeKind::GradientBoosting, &train, 3).unwrap();
    assert_eq!(boost.model().unwrap().tree_count(), HYPER.boosting_trees);
}

// TRAIN-006 : the run and the report ----------------------------------------------

#[test]
fn test_TRAIN_006_report_has_every_section() {
    let t = train(&learnable_text(), 42).unwrap();
    let r = &t.report;
    assert_eq!(r.seed, 42);
    assert_eq!(r.input_sha256.len(), 64);
    for name in ["majority", "keyword", "keyword_family", "knn"] {
        let b = &r.baselines[name];
        assert!(b.quality.is_some() && b.size_bytes.is_some(), "{name}");
    }
    for kind in TreeKind::ALL {
        let m = &r.models[kind.name()];
        assert!(m.quality.is_some(), "{}", kind.name());
    }
    for split in ["train", "val", "test"] {
        let s = &r.splits[split];
        assert!(s.raw.rows >= s.resolved.rows);
        assert_eq!(s.conflicts.kept, s.resolved.rows);
    }
    assert!(r.selected_model.is_some());
    assert_eq!(r.hyper_parameters, HYPER);
}

#[test]
fn test_TRAIN_006_selected_model_is_the_best_on_validation() {
    let t = train(&learnable_text(), 42).unwrap();
    let r = &t.report;
    let chosen = r.selected_model.unwrap();
    let chosen_val = r.models[chosen].quality.unwrap().val_mcc;
    for kind in TreeKind::ALL {
        assert!(r.models[kind.name()].quality.unwrap().val_mcc <= chosen_val);
    }
}

#[test]
fn test_TRAIN_006_model_bytes_are_the_selected_model_and_reload() {
    let t = train(&learnable_text(), 42).unwrap();
    let model = TriageModel::from_bytes(&t.model_bytes).unwrap();
    let chosen = t.report.selected_model.unwrap();
    assert_eq!(
        t.report.models[chosen].size_bytes,
        Some(t.model_bytes.len()),
        "reported size is the byte length"
    );
    // The reloaded model scores the test rows exactly as the live one.
    let (_, live) = t.scorers.iter().find(|(n, _)| n == chosen).unwrap();
    let want = live.scores(&t.test).unwrap();
    let got: Vec<f64> = t
        .test
        .iter()
        .map(|r| f64::from(model.score(&r.features)))
        .collect();
    assert_eq!(got, want);
}

#[test]
fn test_TRAIN_006_report_json_has_no_speed_field() {
    let t = train(&learnable_text(), 42).unwrap();
    let json = t.report_json().unwrap();
    assert!(json.ends_with("}\n"));
    for word in ["per_second", "seconds", "elapsed", "predictions"] {
        assert!(!json.contains(word), "{word}");
    }
    let speed = t.measure_speed(Duration::from_millis(5));
    assert_eq!(speed.len(), t.scorers.len());
    assert!(speed.iter().all(|s| s.predictions_per_second > 0.0));
}

// TRAIN-008 : KILL-1 ----------------------------------------------------------------

#[test]
fn test_TRAIN_008_kill_1_is_not_triggered_when_trees_beat_keyword_by_the_margin() {
    let t = train(&learnable_text(), 42).unwrap();
    let k = &t.report.kill_1;
    assert_eq!(k.required_margin, 0.10);
    assert!(!k.triggered, "{k:?}");
    assert!(k.margin.unwrap() >= 0.10);
    assert!(k.best_tree_test_mcc.unwrap() >= k.keyword_baseline_test_mcc + 0.10);
    assert!(k.selected_margin.is_some());
}

#[test]
fn test_TRAIN_008_kill_1_triggers_when_the_keyword_baseline_is_as_good() {
    let text = text_of(&fixture(1500, false, 2));
    let t = train(&text, 42).unwrap();
    let k = &t.report.kill_1;
    assert!(k.keyword_baseline_test_mcc > 0.7, "{k:?}");
    assert!(k.triggered, "{k:?}");
    assert!(k.margin.unwrap() < 0.10);
}

fn model_report(mcc: f64) -> ScorerReport {
    ScorerReport {
        quality: Some(Quality {
            threshold: 0.5,
            threshold_source: ThresholdSource::Validation,
            // Validation is the mirror image, so a rule that read it instead of the test value
            // would rank the models in the opposite order.
            val_mcc: 1.0 - mcc,
            test_mcc: mcc,
            test_mcc_at_0_5: mcc,
            test_confusion: Confusion::default(),
            at_95_recall: None,
        }),
        size_bytes: Some(1),
        size_note: Some("n"),
        error: None,
    }
}

fn reports(
    keyword: f64,
    family: f64,
    trees: [f64; 3],
) -> (
    BTreeMap<String, ScorerReport>,
    BTreeMap<String, ScorerReport>,
) {
    let baselines = BTreeMap::from([
        ("keyword".to_string(), model_report(keyword)),
        ("keyword_family".to_string(), model_report(family)),
    ]);
    let models = TreeKind::ALL
        .iter()
        .zip(trees)
        .map(|(k, m)| (k.name().to_string(), model_report(m)))
        .collect();
    (baselines, models)
}

#[test]
fn test_TRAIN_008_kill_1_boundary_and_variant_choice() {
    let (b, m) = reports(0.40, 0.10, [0.20, 0.55, 0.30]);
    let k = kill_1(&b, &m, Some("random_forest"));
    assert!(!k.triggered, "0.55 >= 0.40 + 0.10");
    assert_eq!(k.best_tree_model, Some("random_forest"));
    assert_eq!(k.keyword_baseline_variant, "keyword");
    // Just under the margin triggers.
    let (b, m) = reports(0.40, 0.10, [0.20, 0.49, 0.30]);
    assert!(kill_1(&b, &m, None).triggered);
    // Exactly at the margin does not trigger (0.40 + 0.10 == 0.50 in f64).
    assert_eq!(0.40_f64 + KILL_1_MARGIN, 0.50);
    let (b, m) = reports(0.40, 0.10, [0.20, 0.50, 0.30]);
    let k = kill_1(&b, &m, None);
    assert!(!k.triggered, "the best tree is exactly keyword + 0.10");
    assert_eq!(k.best_tree_test_mcc, Some(0.50));
    // The stronger keyword variant is the one compared.
    let (b, m) = reports(0.10, 0.50, [0.20, 0.55, 0.30]);
    let k = kill_1(&b, &m, None);
    assert_eq!(k.keyword_baseline_variant, "keyword_family");
    assert!(k.triggered, "0.55 < 0.50 + 0.10");
    // No model at all triggers, and reports no best model and no margin.
    let k = kill_1(&b, &BTreeMap::new(), None);
    assert!(k.triggered);
    assert_eq!(k.best_tree_model, None);
    assert_eq!(k.best_tree_test_mcc, None);
    assert_eq!(k.margin, None);
    assert_eq!(k.selected_margin, None);
    assert_unmeasured_keyword_baseline_triggers();
}

/// Part of F-LT-016: a keyword baseline with no test MCC cannot be beaten.
fn assert_unmeasured_keyword_baseline_triggers() {
    // Trees far above any keyword score: only the missing measurement can trigger.
    let (full, m) = reports(0.10, 0.10, [0.90, 0.90, 0.90]);
    assert!(!kill_1(&full, &m, None).triggered);
    for missing in ["keyword", "keyword_family"] {
        let mut absent = full.clone();
        absent.remove(missing);
        assert!(kill_1(&absent, &m, None).triggered, "{missing} absent");
        let mut unmeasured = full.clone();
        unmeasured.get_mut(missing).unwrap().quality = None;
        assert!(
            kill_1(&unmeasured, &m, None).triggered,
            "{missing} has no quality"
        );
    }
    assert!(
        kill_1(&BTreeMap::new(), &m, None).triggered,
        "no baseline at all"
    );
}

// TRAIN-009 : ablation ---------------------------------------------------------------

#[test]
fn test_TRAIN_009_ablation_covers_every_source_and_keeps_the_test_rows() {
    let t = train(&learnable_text(), 42).unwrap();
    let a = &t.report.ablation;
    for name in [
        "decision_tree",
        "random_forest",
        "gradient_boosting",
        "keyword",
    ] {
        let per_source = &a[name];
        assert_eq!(per_source.len(), 5, "{name}");
        for s in Source::ALL {
            assert!(per_source.contains_key(s.name()));
        }
    }
    let test_rows = t.report.splits["test"].resolved.rows;
    let train_rows = t.report.splits["train"].resolved.rows;
    for entry in a["decision_tree"].values() {
        if let Some(q) = entry.result.quality {
            let c = q.test_confusion;
            assert_eq!(c.tp + c.fp + c.tn + c.fn_, test_rows, "same test rows");
        }
    }
    let corpus = &a["decision_tree"]["corpus"];
    assert!(corpus.raw_rows_removed > 0);
    assert!(corpus.train_rows_after < train_rows);
    let wild = &a["decision_tree"]["wild"];
    assert_eq!(wild.raw_rows_removed, 0, "the fixture has no wild rows");
    assert_eq!(
        wild.train_rows_after, train_rows,
        "dropping nothing changes nothing"
    );
    assert_eq!(
        wild.result.quality,
        t.report.models["decision_tree"].quality
    );
}

#[test]
fn test_TRAIN_009_ablation_resolves_conflicts_after_the_drop() {
    // Row A: corpus says 0, shellcheck says 1, same key. With all sources the
    // shellcheck row wins; without shellcheck the corpus row must come back.
    let h = hash_in(Split::Train, "abl");
    let raw = samples(&[spec("corpus", 0, &h), spec("shellcheck_diff", 1, &h)]);
    let (all, _) = resolve(&raw);
    assert_eq!(all[0].label, 1);
    let (without, _) = resolve(&without_source(&raw, Source::ShellcheckDiff));
    assert_eq!(without.len(), 1);
    assert_eq!(without[0].label, 0);
}

#[test]
fn test_TRAIN_009_ablate_resolves_the_raw_rows_after_the_drop() {
    // Same key twice: corpus says 0, shellcheck says 1. The resolved training
    // set holds only the shellcheck row. `ablate` must drop from the raw rows
    // and resolve again, so the corpus row comes back; filtering the resolved
    // rows instead would leave nothing.
    let h = hash_in(Split::Train, "abl-fn");
    let train_raw = samples(&[spec("corpus", 0, &h), spec("shellcheck_diff", 1, &h)]);
    let (train, _) = resolve(&train_raw);
    assert_eq!(train.len(), 1);
    let data = Data {
        train_raw,
        train,
        val: Vec::new(),
        test: Vec::new(),
        splits: BTreeMap::new(),
    };
    let dropped = ablate(&data, None, Source::ShellcheckDiff, 42);
    assert_eq!(dropped.raw_rows_removed, 1);
    assert_eq!(dropped.train_rows_after, 1, "the corpus row came back");
    // Dropping the losing source removes a raw row and changes nothing else.
    let kept = ablate(&data, None, Source::Corpus, 42);
    assert_eq!(kept.raw_rows_removed, 1);
    assert_eq!(kept.train_rows_after, 1);
    // A source with no rows removes nothing.
    let none = ablate(&data, None, Source::Wild, 42);
    assert_eq!(none.raw_rows_removed, 0);
    assert_eq!(none.train_rows_after, 1);
}

#[test]
fn test_TRAIN_009_ablation_reports_a_failure_instead_of_dropping_the_entry() {
    // Only one source supplies positives; dropping it leaves a single class.
    let mut specs = fixture(1200, true, 8);
    for s in &mut specs {
        s.source = if s.label == 1 {
            "fix_history"
        } else {
            "corpus"
        };
    }
    let t = train(&text_of(&specs), 42).unwrap();
    let entry = &t.report.ablation["decision_tree"]["fix_history"];
    assert!(entry.result.quality.is_none());
    assert!(entry
        .result
        .error
        .as_deref()
        .unwrap()
        .contains("single-class"));
    assert!(entry.raw_rows_removed > 0);
}

// TRAIN-010 : determinism --------------------------------------------------------------

#[test]
fn test_TRAIN_010_two_runs_give_identical_model_bytes_and_report() {
    let text = learnable_text();
    let a = train(&text, 42).unwrap();
    let b = train(&text, 42).unwrap();
    // One rayon thread and eight give the same bytes as the default pool.
    for threads in [1, 8] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        // Training and scoring both run inside the pool, so a score that depended on the
        // thread count would differ from the default-pool score below.
        let (t, pooled) = pool.install(|| {
            let t = train(&text, 42).unwrap();
            let scores: Vec<_> = t
                .scorers
                .iter()
                .map(|(_, s)| s.scores(&t.test).unwrap())
                .collect();
            assert_eq!(rayon::current_num_threads(), threads);
            (t, scores)
        });
        assert_eq!(t.model_bytes, a.model_bytes, "{threads} thread(s)");
        assert_eq!(t.report, a.report, "{threads} thread(s)");
        assert_eq!(pooled.len(), a.scorers.len());
        for (((nt, _), st), (na, sa)) in t.scorers.iter().zip(&pooled).zip(&a.scorers) {
            assert_eq!(nt, na, "{threads} thread(s)");
            assert_eq!(
                st,
                &sa.scores(&a.test).unwrap(),
                "{nt} at {threads} thread(s)"
            );
        }
    }
    assert_eq!(a.model_bytes, b.model_bytes);
    assert_eq!(a.report_json().unwrap(), b.report_json().unwrap());
    assert_eq!(a.report, b.report);
    for ((na, sa), (nb, sb)) in a.scorers.iter().zip(&b.scorers) {
        assert_eq!(na, nb);
        assert_eq!(sa.scores(&a.test).unwrap(), sb.scores(&b.test).unwrap());
        if let (Some(ma), Some(mb)) = (sa.model(), sb.model()) {
            assert_eq!(ma.to_bytes(), mb.to_bytes(), "{na}");
        }
    }
}

#[test]
fn test_TRAIN_010_row_order_does_not_change_the_result() {
    let text = learnable_text();
    let reversed: String = text.lines().rev().map(|l| format!("{l}\n")).collect();
    let a = train(&text, 42).unwrap();
    let b = train(&reversed, 42).unwrap();
    assert_eq!(a.model_bytes, b.model_bytes);
    assert_eq!(a.report.models, b.report.models);
    assert_ne!(
        a.report.input_sha256, b.report.input_sha256,
        "the input hash is of the text"
    );
}

#[test]
fn test_TRAIN_010_the_seed_is_recorded_and_moves_the_forest() {
    let text = learnable_text();
    let a = train(&text, 1).unwrap();
    let b = train(&text, 2).unwrap();
    assert_eq!((a.report.seed, b.report.seed), (1, 2));
    assert_eq!(
        a.report.models["decision_tree"], b.report.models["decision_tree"],
        "no randomness in the decision tree"
    );
    let bytes = |t: &Trained, name: &str| {
        t.scorers
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, s)| s.model())
            .map(TriageModel::to_bytes)
    };
    assert_ne!(
        bytes(&a, "random_forest"),
        bytes(&b, "random_forest"),
        "the seed must reach the forest"
    );
    assert_eq!(bytes(&a, "decision_tree"), bytes(&b, "decision_tree"));
}

// Errors -------------------------------------------------------------------------------

#[test]
fn test_TRAIN_006_train_errors_on_unusable_input() {
    assert!(train("", 42).is_err());
    assert!(train("garbage\n", 42).is_err());
    // Only training rows: no test split.
    let h = hash_in(Split::Train, "only");
    let text = line_of(&spec("corpus", 1, &h)) + "\n";
    let err = train(&text, 42).err().unwrap();
    assert!(err.0.contains("test split"), "{}", err.0);
    // Only test rows: no training split.
    let h = hash_in(Split::Test, "only");
    let err = train(&(line_of(&spec("corpus", 1, &h)) + "\n"), 42)
        .err()
        .unwrap();
    assert!(err.0.contains("training split"), "{}", err.0);
}

#[test]
fn test_TRAIN_006_train_errors_when_no_tree_model_can_be_trained() {
    let mut specs = fixture(900, true, 8);
    for s in &mut specs {
        s.label = 0;
    }
    let err = train(&text_of(&specs), 42).err().unwrap();
    assert!(err.0.contains("no tree model"), "{}", err.0);
}

#[test]
fn test_TRAIN_008_no_tree_model_still_gives_a_report_with_kill_1_triggered() {
    let mut specs = fixture(900, true, 8);
    for s in &mut specs {
        s.label = 0;
    }
    let Outcome::NoModel(report) = run(&text_of(&specs), 42).unwrap() else {
        panic!("a single-class export cannot train a tree model");
    };
    assert!(report.kill_1.triggered);
    assert_eq!(report.kill_1.best_tree_model, None);
    assert_eq!(report.kill_1.best_tree_test_mcc, None);
    assert_eq!(report.selected_model, None);
    // Every tree model is listed with the reason it failed.
    for kind in TreeKind::ALL {
        assert!(report.models.contains_key(kind.name()), "{}", kind.name());
    }
    let json = report.to_json().unwrap();
    assert!(json.contains("\"triggered\": true"), "{json}");
    // The same export, twice: the report is still deterministic.
    let Outcome::NoModel(again) = run(&text_of(&specs), 42).unwrap() else {
        panic!("second run differs in kind");
    };
    assert_eq!(report, again);
}

// TRAIN-012 : test rows with a twin in training ------------------------------------------

#[test]
fn test_TRAIN_012_fresh_random_rows_have_no_twins() {
    let t = train(&learnable_text(), 42).unwrap();
    let n = &t.report.novel_test;
    assert_eq!(n.exact_twins_in_train, 0);
    assert_eq!(n.novel.rows, n.test_rows);
    assert_eq!(n.test_rows, t.report.splits["test"].resolved.rows);
    // With nothing removed the novel quality is the test quality.
    for kind in TreeKind::ALL {
        assert_eq!(n.scorers[kind.name()], t.report.models[kind.name()].quality);
    }
}

#[test]
fn test_TRAIN_012_twins_are_counted_and_removed_from_the_novel_rows() {
    let mut specs = fixture(1500, true, 11);
    let twins: Vec<Spec> = specs
        .iter()
        .filter(|s| split_of_hash(&s.hash) == Split::Test)
        .take(25)
        .enumerate()
        .map(|(i, s)| Spec {
            hash: hash_in(Split::Train, &format!("twin{i}-")),
            source: s.source,
            code: s.code,
            line: s.line,
            features: s.features.clone(),
            label: s.label,
            rule: "fixture",
        })
        .collect();
    assert_eq!(twins.len(), 25);
    specs.extend(twins);
    let t = train(&text_of(&specs), 42).unwrap();
    let n = &t.report.novel_test;
    assert_eq!(n.exact_twins_in_train, 25);
    assert_eq!(n.novel.rows + 25, n.test_rows);
    assert!(n.best_tree_margin_over_keyword.is_some());
}

#[test]
fn test_TRAIN_012_a_different_code_is_not_a_twin() {
    let mut specs = fixture(1500, true, 12);
    let copy = specs
        .iter()
        .find(|s| split_of_hash(&s.hash) == Split::Test && s.code == "SC2086")
        .map(|s| Spec {
            hash: hash_in(Split::Train, "othercode"),
            source: s.source,
            code: "SC2046",
            line: s.line,
            features: s.features.clone(),
            label: s.label,
            rule: "fixture",
        })
        .unwrap();
    specs.push(copy);
    let t = train(&text_of(&specs), 42).unwrap();
    assert_eq!(t.report.novel_test.exact_twins_in_train, 0);
}
