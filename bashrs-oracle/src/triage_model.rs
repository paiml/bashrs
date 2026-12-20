//! Compact model format of the lint-triage model (GH-1221, GH-1225).
//!
//! The trees come from aprender (`DecisionTreeClassifier`,
//! `RandomForestClassifier`, `GradientBoostingClassifier`). aprender's own
//! serialisation is not used: the forest's serde form carries the whole
//! training set, and the boosting model has no serde form and no getter for
//! its initial prediction. A [`TriageModel`] keeps what scoring needs and
//! nothing else: flat pre-order trees of 5 bytes (leaf) or 10 bytes (split).
//!
//! Scoring is a pure function of the 32 features and these bytes (contract
//! `lint-triage-v1`, phase `score`).
//!
//! ## Bytes (little endian)
//!
//! `BTM1`, kind (1 tree, 2 mean of trees, 3 boosted), feature count (32),
//! initial prediction f32, learning rate f32, tree count u32; then per tree
//! the node count u32 and the nodes in pre-order: tag 0 + value f32 for a
//! leaf, tag 1 + feature u8 + threshold f32 + right-child index u32 for a
//! split (the left child is the next node).

use serde_json::Value;

use crate::triage::DiagnosticFeatures;

const MAGIC: &[u8; 4] = b"BTM1";
const WIDTH: usize = DiagnosticFeatures::SIZE;
/// Deepest tree accepted when converting an aprender tree.
const MAX_DEPTH: usize = 64;
/// Most nodes accepted in one tree when reading bytes.
const MAX_NODES: usize = 1 << 22;
/// Most trees accepted when reading bytes.
const MAX_TREES: usize = 1 << 16;

/// Error from converting, writing or reading a model.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ModelError(pub String);

fn bad(message: impl Into<String>) -> ModelError {
    ModelError(message.into())
}

/// One node of a flat tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Node {
    /// Terminal node with its value.
    Leaf {
        /// P(label 1) for a classifier leaf, a vote (0 or 1) or a residual step.
        value: f32,
    },
    /// Split: `x[feature] <= threshold` goes to the next node, else to `right`.
    Split {
        /// Feature index.
        feature: u8,
        /// Threshold.
        threshold: f32,
        /// Index of the right child.
        right: u32,
    },
}

/// A tree in pre-order.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatTree {
    nodes: Vec<Node>,
}

impl FlatTree {
    /// Check the nodes form a tree that scoring cannot leave or loop in.
    fn validated(nodes: Vec<Node>) -> Result<Self, ModelError> {
        if nodes.is_empty() {
            return Err(bad("a tree has no nodes"));
        }
        for (i, node) in nodes.iter().enumerate() {
            check_node(i, node, nodes.len())?;
        }
        Ok(Self { nodes })
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// A tree always has a node; kept for the `len` convention.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Value of the leaf `x` reaches.
    pub fn leaf_value(&self, x: &[f32; WIDTH]) -> f32 {
        let mut i = 0;
        loop {
            match self.nodes[i] {
                Node::Leaf { value } => return value,
                Node::Split {
                    feature,
                    threshold,
                    right,
                } => {
                    i = if x[usize::from(feature)] <= threshold {
                        i + 1
                    } else {
                        right as usize
                    };
                }
            }
        }
    }
}

fn check_node(i: usize, node: &Node, len: usize) -> Result<(), ModelError> {
    match *node {
        Node::Leaf { value } if !value.is_finite() => Err(bad(format!("node {i}: leaf value"))),
        Node::Leaf { .. } => Ok(()),
        Node::Split {
            feature,
            threshold,
            right,
        } => {
            if usize::from(feature) >= WIDTH {
                return Err(bad(format!("node {i}: feature {feature} out of range")));
            }
            if !threshold.is_finite() {
                return Err(bad(format!("node {i}: threshold")));
            }
            // Both children come after the node, so scoring always ends.
            if i + 1 >= len || (right as usize) <= i + 1 || (right as usize) >= len {
                return Err(bad(format!("node {i}: child index out of range")));
            }
            Ok(())
        }
    }
}

/// How the trees of a model combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One tree; the score is its leaf value.
    Single,
    /// Mean of the leaf values (a forest of 0/1 votes gives the vote share).
    Mean,
    /// `sigmoid(init + learning_rate * sum of leaf values)`, added one tree at a time.
    Boosted,
}

impl Kind {
    fn code(self) -> u8 {
        match self {
            Kind::Single => 1,
            Kind::Mean => 2,
            Kind::Boosted => 3,
        }
    }

    fn from_code(code: u8) -> Result<Self, ModelError> {
        match code {
            1 => Ok(Kind::Single),
            2 => Ok(Kind::Mean),
            3 => Ok(Kind::Boosted),
            other => Err(bad(format!("unknown model kind {other}"))),
        }
    }
}

/// A frozen triage model.
#[derive(Debug, Clone, PartialEq)]
pub struct TriageModel {
    kind: Kind,
    init: f32,
    learning_rate: f32,
    trees: Vec<FlatTree>,
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

impl TriageModel {
    fn new(kind: Kind, init: f32, learning_rate: f32, trees: Vec<FlatTree>) -> Self {
        Self {
            kind,
            init,
            learning_rate,
            trees,
        }
    }

    /// How the trees combine.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Number of trees.
    pub fn tree_count(&self) -> usize {
        self.trees.len()
    }

    /// Score in `[0, 1]`: P(true defect).
    pub fn score(&self, x: &[f32; WIDTH]) -> f32 {
        let raw = match self.kind {
            Kind::Single => self.trees[0].leaf_value(x),
            Kind::Mean => {
                let sum: f32 = self.trees.iter().map(|t| t.leaf_value(x)).sum();
                sum / self.trees.len() as f32
            }
            Kind::Boosted => {
                let mut raw = self.init;
                for tree in &self.trees {
                    raw += self.learning_rate * tree.leaf_value(x);
                }
                sigmoid(raw)
            }
        };
        raw.clamp(0.0, 1.0)
    }

    /// The bytes of this model.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(self.kind.code());
        out.push(WIDTH as u8);
        out.extend_from_slice(&self.init.to_le_bytes());
        out.extend_from_slice(&self.learning_rate.to_le_bytes());
        out.extend_from_slice(&(self.trees.len() as u32).to_le_bytes());
        for tree in &self.trees {
            out.extend_from_slice(&(tree.nodes.len() as u32).to_le_bytes());
            for node in &tree.nodes {
                write_node(&mut out, node);
            }
        }
        out
    }

    /// Read a model; every structural fault is an error, never a panic.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(bad("not a triage model (bad magic)"));
        }
        let kind = Kind::from_code(r.u8()?)?;
        let width = r.u8()?;
        if usize::from(width) != WIDTH {
            return Err(bad(format!("feature count {width}, expected {WIDTH}")));
        }
        let init = r.f32()?;
        let learning_rate = r.f32()?;
        if !init.is_finite() || !learning_rate.is_finite() {
            return Err(bad("initial prediction or learning rate is not finite"));
        }
        let count = r.u32()? as usize;
        if count == 0 || count > MAX_TREES || (kind == Kind::Single && count != 1) {
            return Err(bad(format!("tree count {count} for this kind")));
        }
        let trees = (0..count)
            .map(|_| read_tree(&mut r))
            .collect::<Result<Vec<_>, _>>()?;
        if r.at != bytes.len() {
            return Err(bad("trailing bytes after the last tree"));
        }
        Ok(Self::new(kind, init, learning_rate, trees))
    }
}

fn write_node(out: &mut Vec<u8>, node: &Node) {
    match *node {
        Node::Leaf { value } => {
            out.push(0);
            out.extend_from_slice(&value.to_le_bytes());
        }
        Node::Split {
            feature,
            threshold,
            right,
        } => {
            out.push(1);
            out.push(feature);
            out.extend_from_slice(&threshold.to_le_bytes());
            out.extend_from_slice(&right.to_le_bytes());
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ModelError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| bad("model bytes end early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, ModelError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, ModelError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f32(&mut self) -> Result<f32, ModelError> {
        Ok(f32::from_bits(self.u32()?))
    }
}

fn read_tree(r: &mut Reader<'_>) -> Result<FlatTree, ModelError> {
    let count = r.u32()? as usize;
    if count == 0 || count > MAX_NODES {
        return Err(bad(format!("node count {count}")));
    }
    let mut nodes = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        let node = match r.u8()? {
            0 => Node::Leaf { value: r.f32()? },
            1 => Node::Split {
                feature: r.u8()?,
                threshold: r.f32()?,
                right: r.u32()?,
            },
            tag => return Err(bad(format!("unknown node tag {tag}"))),
        };
        nodes.push(node);
    }
    FlatTree::validated(nodes)
}

// ---------------------------------------------------------------------------
// Conversion from aprender trees, through their serde form
// ---------------------------------------------------------------------------

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a Value, ModelError> {
    value
        .get(name)
        .ok_or_else(|| bad(format!("tree has no field `{name}`")))
}

fn number(value: &Value, name: &str) -> Result<f64, ModelError> {
    field(value, name)?
        .as_f64()
        .ok_or_else(|| bad(format!("field `{name}` is not a number")))
}

/// How a leaf's serde form becomes a value.
type LeafFn = fn(&Value) -> Result<f32, ModelError>;

/// P(label 1) of a classifier leaf, from its class and Gini impurity.
fn leaf_probability(leaf: &Value) -> Result<f32, ModelError> {
    let class = field(leaf, "class_label")?
        .as_u64()
        .ok_or_else(|| bad("class_label is not a number"))?;
    let impurity = number(leaf, "impurity")?;
    let major = (1.0 + (1.0 - 2.0 * impurity).max(0.0).sqrt()) / 2.0;
    let p1 = if class == 1 { major } else { 1.0 - major };
    Ok(p1 as f32)
}

/// 0 or 1: the class a forest leaf votes for.
fn leaf_vote(leaf: &Value) -> Result<f32, ModelError> {
    match field(leaf, "class_label")?.as_u64() {
        Some(0) => Ok(0.0),
        Some(1) => Ok(1.0),
        _ => Err(bad("class_label is not 0 or 1")),
    }
}

/// Mean residual of a boosting leaf.
fn leaf_residual(leaf: &Value) -> Result<f32, ModelError> {
    Ok(number(leaf, "value")? as f32)
}

fn flatten(
    value: &Value,
    leaf: LeafFn,
    depth: usize,
    out: &mut Vec<Node>,
) -> Result<(), ModelError> {
    if depth > MAX_DEPTH {
        return Err(bad("tree is deeper than 64"));
    }
    if let Some(l) = value.get("Leaf") {
        out.push(Node::Leaf { value: leaf(l)? });
        return Ok(());
    }
    let n = value
        .get("Node")
        .ok_or_else(|| bad("tree node is neither Node nor Leaf"))?;
    let feature = field(n, "feature_idx")?
        .as_u64()
        .filter(|&f| (f as usize) < WIDTH)
        .ok_or_else(|| bad("feature_idx out of range"))?;
    let at = out.len();
    out.push(Node::Split {
        feature: feature as u8,
        threshold: number(n, "threshold")? as f32,
        right: 0,
    });
    flatten(field(n, "left")?, leaf, depth + 1, out)?;
    let right_at = out.len() as u32;
    if let Node::Split { right, .. } = &mut out[at] {
        *right = right_at;
    }
    flatten(field(n, "right")?, leaf, depth + 1, out)
}

fn tree_from_serde(model: &Value, leaf: LeafFn) -> Result<FlatTree, ModelError> {
    let root = field(model, "tree")?;
    let mut nodes = Vec::new();
    flatten(root, leaf, 0, &mut nodes)?;
    FlatTree::validated(nodes)
}

fn to_value<T: serde::Serialize>(model: &T) -> Result<Value, ModelError> {
    serde_json::to_value(model).map_err(|e| bad(format!("cannot read the trained model: {e}")))
}

impl TriageModel {
    /// From a fitted aprender decision tree; leaf scores are P(label 1).
    pub fn from_decision_tree(
        tree: &aprender::tree::DecisionTreeClassifier,
    ) -> Result<Self, ModelError> {
        let t = tree_from_serde(&to_value(tree)?, leaf_probability)?;
        Ok(Self::new(Kind::Single, 0.0, 0.0, vec![t]))
    }

    /// From a fitted aprender forest; the score is the vote share of label 1.
    pub fn from_forest(
        forest: &aprender::tree::RandomForestClassifier,
    ) -> Result<Self, ModelError> {
        let value = to_value(forest)?;
        let trees = field(&value, "trees")?
            .as_array()
            .ok_or_else(|| bad("`trees` is not a list"))?
            .iter()
            .map(|t| tree_from_serde(t, leaf_vote))
            .collect::<Result<Vec<_>, _>>()?;
        if trees.is_empty() {
            return Err(bad("the forest has no trees"));
        }
        Ok(Self::new(Kind::Mean, 0.0, 0.0, trees))
    }

    /// From a fitted aprender boosting model. `init` is its initial
    /// prediction, which the API does not expose (see [`boosting_init`]).
    pub fn from_boosting(
        model: &aprender::tree::GradientBoostingClassifier,
        init: f32,
    ) -> Result<Self, ModelError> {
        let trees = model
            .estimators()
            .iter()
            .map(|t| tree_from_serde(&to_value(t)?, leaf_residual))
            .collect::<Result<Vec<_>, _>>()?;
        if trees.is_empty() {
            return Err(bad("the boosting model has no trees"));
        }
        Ok(Self::new(Kind::Boosted, init, model.learning_rate(), trees))
    }
}

/// Initial log-odds of aprender's boosting `fit`, recomputed from the labels:
/// `ln(p / (1 - p))` for the positive share `p`, and 5 or -5 at the edges.
pub fn boosting_init(labels: &[usize]) -> f32 {
    let positives = labels.iter().filter(|&&l| l == 1).count();
    let p = positives as f32 / labels.len().max(1) as f32;
    if p > 0.0 && p < 1.0 {
        (p / (1.0 - p)).ln()
    } else if p >= 1.0 {
        5.0
    } else {
        -5.0
    }
}

#[cfg(test)]
#[path = "triage_model_tests.rs"]
mod tests;
