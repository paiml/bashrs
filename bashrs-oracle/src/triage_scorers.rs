//! Baselines and tree models of the lint-triage model (GH-1221, GH-1225).
//!
//! Contract: `.pmat-work/1225/contract.json` (TRAIN-003, TRAIN-004, TRAIN-006).
//!
//! | scorer           | score                                                       |
//! |------------------|-------------------------------------------------------------|
//! | `majority`       | training share of label 1, for every row                   |
//! | `keyword`        | training share of label 1 among rows of the same rule code  |
//! | `keyword_family` | 1 for the families SEC, DET, IDEM, else 0 (fixed rule)     |
//! | `knn`            | aprender `KNearestNeighbors`, k = 5, share of label 1       |
//! | `decision_tree`  | aprender tree, max depth 8, leaf purity                     |
//! | `random_forest`  | aprender bagging, 51 trees, max depth 8, share of votes     |
//! | `gradient_boosting` | aprender boosting, 100 trees, depth 3, rate 0.1          |
//!
//! The forest is bagging over all 32 features: aprender draws no feature
//! subset per split. The existing k-NN in `rash/src/quality` works on another
//! feature type and other labels, and lives in the `bashrs` crate that this
//! crate must not depend on, so aprender's k-NN is the k-NN baseline.

use std::collections::BTreeMap;

use aprender::classification::KNearestNeighbors;
use aprender::primitives::Matrix;
use aprender::tree::{DecisionTreeClassifier, GradientBoostingClassifier, RandomForestClassifier};
use serde::Serialize;

use crate::triage::DiagnosticFeatures;
use crate::triage_data::{fail, Sample, TrainError};
use crate::triage_model::{boosting_init, TriageModel};

const WIDTH: usize = DiagnosticFeatures::SIZE;

/// Fixed hyper-parameters, written to the report.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct HyperParameters {
    /// Neighbours of the k-NN baseline (lowered to the training size when smaller).
    pub knn_k: usize,
    /// Depth limit of the decision tree.
    pub decision_tree_max_depth: usize,
    /// Trees in the forest (odd).
    pub forest_trees: usize,
    /// Depth limit of each forest tree.
    pub forest_max_depth: usize,
    /// Boosting rounds.
    pub boosting_trees: usize,
    /// Depth limit of each boosting tree.
    pub boosting_max_depth: usize,
    /// Boosting learning rate.
    pub boosting_learning_rate: f32,
}

/// The values used by every run.
pub const HYPER: HyperParameters = HyperParameters {
    knn_k: 5,
    decision_tree_max_depth: 8,
    forest_trees: 51,
    forest_max_depth: 8,
    boosting_trees: 100,
    boosting_max_depth: 3,
    boosting_learning_rate: 0.1,
};

/// The tree models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeKind {
    /// One CART tree.
    DecisionTree,
    /// Bagged trees.
    RandomForest,
    /// Gradient boosting.
    GradientBoosting,
}

impl TreeKind {
    /// All three, in report order.
    pub const ALL: [TreeKind; 3] = [
        TreeKind::DecisionTree,
        TreeKind::RandomForest,
        TreeKind::GradientBoosting,
    ];

    /// Name used in the report.
    pub fn name(self) -> &'static str {
        match self {
            TreeKind::DecisionTree => "decision_tree",
            TreeKind::RandomForest => "random_forest",
            TreeKind::GradientBoosting => "gradient_boosting",
        }
    }
}

/// Something that gives each diagnostic a score in `[0, 1]`.
pub enum Scorer {
    /// Constant score.
    Majority(f64),
    /// Share of label 1 per rule code; the second field is the fallback.
    Keyword(BTreeMap<String, f64>, f64),
    /// Fixed rule on the rule family.
    KeywordFamily,
    /// Nearest neighbours; keeps the training set.
    Knn(Box<KNearestNeighbors>, usize),
    /// A tree model in the compact format.
    Tree(TriageModel),
}

fn labels_of(rows: &[Sample]) -> Vec<usize> {
    rows.iter().map(|r| usize::from(r.label)).collect()
}

fn matrix_of(rows: &[Sample]) -> Result<Matrix<f32>, TrainError> {
    let data: Vec<f32> = rows.iter().flat_map(|r| r.features).collect();
    Matrix::from_vec(rows.len(), WIDTH, data).map_err(|e| fail(format!("feature matrix: {e}")))
}

fn share(rows: &[Sample]) -> f64 {
    if rows.is_empty() {
        return 0.0;
    }
    rows.iter().filter(|r| r.label == 1).count() as f64 / rows.len() as f64
}

/// Majority baseline.
pub fn train_majority(train: &[Sample]) -> Scorer {
    Scorer::Majority(share(train))
}

/// Keyword baseline: per-code share of label 1.
pub fn train_keyword(train: &[Sample]) -> Scorer {
    let mut by_code: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for r in train {
        let e = by_code.entry(&r.code).or_insert((0, 0));
        e.0 += usize::from(r.label);
        e.1 += 1;
    }
    let rates = by_code
        .into_iter()
        .map(|(code, (pos, n))| (code.to_string(), pos as f64 / n as f64))
        .collect();
    Scorer::Keyword(rates, share(train))
}

/// k-NN baseline.
pub fn train_knn(train: &[Sample]) -> Result<Scorer, TrainError> {
    if train.is_empty() {
        return Err(fail("the training split has no rows"));
    }
    let mut knn = KNearestNeighbors::new(HYPER.knn_k.min(train.len()));
    knn.fit(&matrix_of(train)?, &labels_of(train))
        .map_err(|e| fail(format!("k-NN fit: {e}")))?;
    Ok(Scorer::Knn(Box::new(knn), train.len()))
}

fn require_two_classes(train: &[Sample]) -> Result<(), TrainError> {
    if train.is_empty() {
        return Err(fail("the training split has no rows"));
    }
    let positives = train.iter().filter(|r| r.label == 1).count();
    if positives == 0 || positives == train.len() {
        return Err(fail("single-class training set: all labels are the same"));
    }
    Ok(())
}

/// Train one tree model on resolved training rows. `seed` is the forest's
/// random state; the decision tree and boosting use no randomness.
pub fn train_tree(kind: TreeKind, train: &[Sample], seed: u64) -> Result<Scorer, TrainError> {
    require_two_classes(train)?;
    let x = matrix_of(train)?;
    let y = labels_of(train);
    let model = match kind {
        TreeKind::DecisionTree => fit_decision_tree(&x, &y)?,
        TreeKind::RandomForest => fit_forest(&x, &y, seed)?,
        TreeKind::GradientBoosting => fit_boosting(&x, &y)?,
    };
    Ok(Scorer::Tree(model))
}

fn fit_error(what: &str, e: impl std::fmt::Display) -> TrainError {
    fail(format!("{what} fit: {e}"))
}

fn fit_decision_tree(x: &Matrix<f32>, y: &[usize]) -> Result<TriageModel, TrainError> {
    let mut tree = DecisionTreeClassifier::new().with_max_depth(HYPER.decision_tree_max_depth);
    tree.fit(x, y).map_err(|e| fit_error("decision tree", e))?;
    let model = TriageModel::from_decision_tree(&tree).map_err(|e| fail(e.0))?;
    let predicted = tree.predict(x);
    for (i, &class) in predicted.iter().enumerate() {
        let score = model.score(&row_of(x, i));
        // A leaf with equal shares has score 0.5 and either class; skip those.
        if score != 0.5 && (score > 0.5) != (class == 1) {
            return Err(fail(format!("decision tree conversion differs at row {i}")));
        }
    }
    Ok(model)
}

fn fit_forest(x: &Matrix<f32>, y: &[usize], seed: u64) -> Result<TriageModel, TrainError> {
    let mut forest = RandomForestClassifier::new(HYPER.forest_trees)
        .with_max_depth(HYPER.forest_max_depth)
        .with_random_state(seed);
    forest.fit(x, y).map_err(|e| fit_error("forest", e))?;
    let model = TriageModel::from_forest(&forest).map_err(|e| fail(e.0))?;
    let proba = forest.predict_proba(x);
    for i in 0..y.len() {
        if proba.get(i, 1) != model.score(&row_of(x, i)) {
            return Err(fail(format!("forest conversion differs at row {i}")));
        }
    }
    Ok(model)
}

fn fit_boosting(x: &Matrix<f32>, y: &[usize]) -> Result<TriageModel, TrainError> {
    let mut boost = GradientBoostingClassifier::new()
        .with_n_estimators(HYPER.boosting_trees)
        .with_max_depth(HYPER.boosting_max_depth)
        .with_learning_rate(HYPER.boosting_learning_rate);
    boost.fit(x, y).map_err(|e| fit_error("boosting", e))?;
    let model = TriageModel::from_boosting(&boost, boosting_init(y)).map_err(|e| fail(e.0))?;
    let proba = boost
        .predict_proba(x)
        .map_err(|e| fit_error("boosting predict", e))?;
    for (i, p) in proba.iter().enumerate() {
        if (p[1] - model.score(&row_of(x, i))).abs() > 1e-5 {
            return Err(fail(format!("boosting conversion differs at row {i}")));
        }
    }
    Ok(model)
}

fn row_of(x: &Matrix<f32>, i: usize) -> [f32; WIDTH] {
    let mut row = [0.0_f32; WIDTH];
    for (j, slot) in row.iter_mut().enumerate() {
        *slot = x.get(i, j);
    }
    row
}

fn is_keyword_family(code: &str) -> bool {
    ["SEC", "DET", "IDEM"].iter().any(|p| code.starts_with(p))
}

impl Scorer {
    /// One score per row.
    pub fn scores(&self, rows: &[Sample]) -> Result<Vec<f64>, TrainError> {
        match self {
            Scorer::Majority(rate) => Ok(vec![*rate; rows.len()]),
            Scorer::Keyword(rates, fallback) => Ok(rows
                .iter()
                .map(|r| rates.get(&r.code).copied().unwrap_or(*fallback))
                .collect()),
            Scorer::KeywordFamily => Ok(rows
                .iter()
                .map(|r| f64::from(u8::from(is_keyword_family(&r.code))))
                .collect()),
            Scorer::Knn(knn, _) => knn_scores(knn, rows),
            Scorer::Tree(model) => Ok(rows
                .iter()
                .map(|r| f64::from(model.score(&r.features)))
                .collect()),
        }
    }

    /// Bytes of what ships (tree models, the keyword table, the majority
    /// rate) or, for the k-NN, of the training set it stores.
    pub fn size_bytes(&self) -> usize {
        match self {
            Scorer::Majority(_) => 4,
            Scorer::Keyword(rates, _) => {
                4 + rates.keys().map(|code| code.len() + 1 + 4).sum::<usize>()
            }
            Scorer::KeywordFamily => 0,
            Scorer::Knn(_, rows) => rows * (WIDTH * 4 + 1),
            Scorer::Tree(model) => model.to_bytes().len(),
        }
    }

    /// What `size_bytes` counts.
    pub fn size_note(&self) -> &'static str {
        match self {
            Scorer::Majority(_) => "one f32",
            Scorer::Keyword(..) => {
                "per code: its text, a separator and an f32, plus the fallback f32"
            }
            Scorer::KeywordFamily => "fixed rule in code, nothing stored",
            Scorer::Knn(..) => {
                "the stored training set (f32 features and a label byte per row); cannot ship"
            }
            Scorer::Tree(_) => "length of the triage_model byte format",
        }
    }

    /// The model when this is a tree model.
    pub fn model(&self) -> Option<&TriageModel> {
        match self {
            Scorer::Tree(model) => Some(model),
            _ => None,
        }
    }
}

fn knn_scores(knn: &KNearestNeighbors, rows: &[Sample]) -> Result<Vec<f64>, TrainError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let proba = knn
        .predict_proba(&matrix_of(rows)?)
        .map_err(|e| fit_error("k-NN predict", e))?;
    Ok(proba
        .iter()
        .map(|p| f64::from(p.get(1).copied().unwrap_or(0.0)))
        .collect())
}
