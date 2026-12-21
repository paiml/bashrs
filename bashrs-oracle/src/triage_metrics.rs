//! Metrics of the lint-triage model (GH-1221, GH-1225).
//!
//! One rule for every scorer, baselines included (contract
//! `.pmat-work/1225/contract.json`, TRAIN-005):
//!
//! - A row is predicted positive when `score >= threshold`.
//! - The MCC threshold is chosen on validation only: the one that maximises
//!   validation MCC, the smallest on a tie, among the distinct validation
//!   scores and [`NOTHING`] (predict no positive). It is carried to test
//!   unchanged. A validation split with under two rows or one class gives
//!   no choice and the threshold is 0.5.
//! - Precision at 95% recall: the highest threshold whose validation recall
//!   is at least 0.95; test precision and recall at that threshold.
//! - MCC is 0 when its denominator is 0; an undefined ratio is `None`.

use serde::Serialize;

/// A threshold above every score: predicts no positive.
pub const NOTHING: f64 = 2.0;

/// Confusion counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Confusion {
    /// Predicted 1, label 1.
    pub tp: usize,
    /// Predicted 1, label 0.
    pub fp: usize,
    /// Predicted 0, label 0.
    pub tn: usize,
    /// Predicted 0, label 1.
    pub fn_: usize,
}

impl Confusion {
    /// Matthews correlation coefficient; 0 when undefined.
    pub fn mcc(&self) -> f64 {
        let (tp, fp, tn, fn_) = (
            self.tp as f64,
            self.fp as f64,
            self.tn as f64,
            self.fn_ as f64,
        );
        let denom = ((tp + fp) * (tp + fn_) * (tn + fp) * (tn + fn_)).sqrt();
        if denom == 0.0 {
            0.0
        } else {
            (tp * tn - fp * fn_) / denom
        }
    }

    /// TP / (TP + FP); `None` when nothing is predicted positive.
    pub fn precision(&self) -> Option<f64> {
        let n = self.tp + self.fp;
        (n > 0).then(|| self.tp as f64 / n as f64)
    }

    /// TP / (TP + FN); `None` when there is no positive.
    pub fn recall(&self) -> Option<f64> {
        let n = self.tp + self.fn_;
        (n > 0).then(|| self.tp as f64 / n as f64)
    }
}

/// Counts at a threshold: positive when `score >= threshold`.
pub fn confusion_at(scores: &[f64], labels: &[u8], threshold: f64) -> Confusion {
    let mut c = Confusion::default();
    for (&score, &label) in scores.iter().zip(labels) {
        match (score >= threshold, label == 1) {
            (true, true) => c.tp += 1,
            (true, false) => c.fp += 1,
            (false, false) => c.tn += 1,
            (false, true) => c.fn_ += 1,
        }
    }
    c
}

/// One distinct score and the counts of everything scoring at least that.
#[derive(Debug, Clone, Copy)]
struct Point {
    threshold: f64,
    tp: usize,
    fp: usize,
}

/// Distinct scores from the highest down, with cumulative counts.
fn points(scores: &[f64], labels: &[u8]) -> Vec<Point> {
    let mut order: Vec<usize> = (0..scores.len().min(labels.len())).collect();
    order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let (mut tp, mut fp) = (0, 0);
    let mut out: Vec<Point> = Vec::new();
    for i in order {
        if labels[i] == 1 {
            tp += 1;
        } else {
            fp += 1;
        }
        let threshold = scores[i];
        match out.last_mut() {
            Some(last) if last.threshold == threshold => {
                last.tp = tp;
                last.fp = fp;
            }
            _ => out.push(Point { threshold, tp, fp }),
        }
    }
    out
}

fn totals(labels: &[u8]) -> (usize, usize) {
    let positives = labels.iter().filter(|&&l| l == 1).count();
    (positives, labels.len() - positives)
}

/// The threshold that maximises MCC on these rows; `None` when the rows
/// cannot guide a choice (under two rows or one class).
pub fn best_mcc_threshold(scores: &[f64], labels: &[u8]) -> Option<f64> {
    let (p, n) = totals(labels);
    if p == 0 || n == 0 {
        return None;
    }
    let mut best = (NOTHING, 0.0_f64);
    // Highest threshold first, so `>=` leaves the smallest of equal MCCs.
    for pt in points(scores, labels) {
        let c = Confusion {
            tp: pt.tp,
            fp: pt.fp,
            tn: n - pt.fp,
            fn_: p - pt.tp,
        };
        let mcc = c.mcc();
        if mcc >= best.1 {
            best = (pt.threshold, mcc);
        }
    }
    Some(best.0)
}

/// The highest threshold whose recall on these rows is at least `percent`
/// (integer percent, exact arithmetic); `None` when there is no positive.
pub fn threshold_for_recall(scores: &[f64], labels: &[u8], percent: usize) -> Option<f64> {
    let (p, _) = totals(labels);
    if p == 0 {
        return None;
    }
    points(scores, labels)
        .into_iter()
        .find(|pt| pt.tp * 100 >= percent * p)
        .map(|pt| pt.threshold)
}

/// Where the MCC threshold came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThresholdSource {
    /// Maximum validation MCC.
    Validation,
    /// The validation split could not guide a choice.
    Default,
}

/// Test precision and recall at the threshold that gives 95% validation recall.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct RecallPoint {
    /// The threshold, chosen on validation.
    pub threshold: f64,
    /// Test precision (`None` when no test row is predicted positive).
    pub test_precision: Option<f64>,
    /// Test recall (`None` when the test split has no positive).
    pub test_recall: Option<f64>,
    /// Test rows predicted positive.
    pub test_predicted_positive: usize,
}

/// Quality of one scorer on the held-out split.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Quality {
    /// The MCC threshold, chosen on validation.
    pub threshold: f64,
    /// Where it came from.
    pub threshold_source: ThresholdSource,
    /// MCC on validation at that threshold.
    pub val_mcc: f64,
    /// MCC on test at that threshold.
    pub test_mcc: f64,
    /// MCC on test at the fixed threshold 0.5.
    pub test_mcc_at_0_5: f64,
    /// Test counts at the threshold.
    pub test_confusion: Confusion,
    /// Precision at 95% recall.
    pub at_95_recall: Option<RecallPoint>,
}

/// Evaluate scores of the validation and test splits under the rule above.
pub fn quality(
    val_scores: &[f64],
    val_labels: &[u8],
    test_scores: &[f64],
    test_labels: &[u8],
) -> Quality {
    let chosen = best_mcc_threshold(val_scores, val_labels);
    let threshold = chosen.unwrap_or(0.5);
    let at_95_recall = threshold_for_recall(val_scores, val_labels, 95).map(|t| {
        let c = confusion_at(test_scores, test_labels, t);
        RecallPoint {
            threshold: t,
            test_precision: c.precision(),
            test_recall: c.recall(),
            test_predicted_positive: c.tp + c.fp,
        }
    });
    Quality {
        threshold,
        threshold_source: if chosen.is_some() {
            ThresholdSource::Validation
        } else {
            ThresholdSource::Default
        },
        val_mcc: confusion_at(val_scores, val_labels, threshold).mcc(),
        test_mcc: confusion_at(test_scores, test_labels, threshold).mcc(),
        test_mcc_at_0_5: confusion_at(test_scores, test_labels, 0.5).mcc(),
        test_confusion: confusion_at(test_scores, test_labels, threshold),
        at_95_recall,
    }
}
