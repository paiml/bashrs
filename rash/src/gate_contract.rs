//! Typed gate contract (`gate-contract/v1`): types, parser and validation.
//!
//! Shape and cross-field rules only. The allowlist and per-binary argument
//! schema are checked elsewhere; no script is generated here.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// One variant per refused rule; `path` names the offending field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    #[error("yaml: {0}")]
    Syntax(String),
    #[error("shape: {0}")]
    Shape(String),
    #[error("{path}: unknown key `{key}`")]
    UnknownKey { path: String, key: String },
    #[error("{path}: schema must be gate-contract/v1")]
    Schema { path: String },
    #[error("{path}: invalid id `{id}`")]
    InvalidId { path: String, id: String },
    #[error("{path}: id `{id}` differs from file stem `{stem}`")]
    IdStemMismatch {
        path: String,
        id: String,
        stem: String,
    },
    #[error("{path}: duplicate id `{id}`")]
    DuplicateId { path: String, id: String },
    #[error("{path}: `{name}` does not resolve")]
    UnresolvedRef { path: String, name: String },
    #[error("{path}: extract `{id}` is never read")]
    UnusedExtract { path: String, id: String },
    #[error("{path}: {count} entries, expected {min} to {max}")]
    Count {
        path: String,
        count: usize,
        min: usize,
        max: usize,
    },
    #[error("{path}: timeout {value} outside 1..=600")]
    Timeout { path: String, value: i64 },
    #[error("{path}: asks must be one non-empty line")]
    Asks { path: String },
    #[error("{path}: operator not allowed for this type")]
    OpNotAllowed { path: String },
    #[error("{path}: literal does not match the type of the left side")]
    LiteralType { path: String },
    #[error("{path}: referenced value has a different type than the left side")]
    TypeMismatch { path: String },
    #[error("{path}: target must be relative with no `..`")]
    TargetPath { path: String },
    #[error("{path}: bin must be a bare name")]
    BinName { path: String },
    #[error("{path}: NUL byte")]
    NulByte { path: String },
    #[error("{path}: {kind} is refused in an argument")]
    ShellControl { path: String, kind: &'static str },
}

use ContractError as E;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GateContract {
    pub schema: String,
    pub id: String,
    pub asks: String,
    #[serde(default)]
    pub params: Vec<Param>,
    pub measure: Vec<Step>,
    pub extract: Vec<Extract>,
    pub predicate: Comparison,
    pub unmeasured: Vec<Unmeasured>,
    pub falsifier: Falsifier,
    #[serde(default)]
    pub composes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ParamType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ParamType {
    String,
    Integer,
    Path,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub bin: String,
    pub args: Vec<Arg>,
    pub timeout_s: i64,
}

/// An argv entry: a literal string, or exactly `{param: name}`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Arg {
    Literal(String),
    Param { param: String },
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Extract {
    pub id: String,
    pub from: String,
    pub source: Source,
    #[serde(rename = "as")]
    pub as_type: ValueType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Stdout,
    ExitCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ValueType {
    Integer,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub id: String,
    pub left: String,
    pub op: Op,
    pub right: Right,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Right {
    Int(i64),
    Str(String),
    Extract { extract: String },
    Param { param: String },
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Unmeasured {
    When { when: Builtin },
    Compare(Comparison),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Builtin {
    StepCannotStart,
    StepTimeout,
    StepNonzeroExit,
    ExtractUnreadable,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Falsifier {
    pub target: String,
    pub patch: String,
}

const TOP: &[&str] = &[
    "schema",
    "id",
    "asks",
    "params",
    "measure",
    "extract",
    "predicate",
    "unmeasured",
    "falsifier",
    "composes",
];
const CMP: &[&str] = &["id", "left", "op", "right"];

fn check_keys(path: &str, v: &Value, allowed: &[&str]) -> Result<(), E> {
    if v.is_array() {
        return Err(E::Shape(format!("{path}: a sequence is not allowed here")));
    }
    if let Value::Object(m) = v {
        if let Some(k) = m.keys().find(|k| !allowed.contains(&k.as_str())) {
            return Err(E::UnknownKey {
                path: path.into(),
                key: k.clone(),
            });
        }
    }
    Ok(())
}

/// Unknown-key scan over the generic tree, so the error names the path.
fn check_list(root: &Value, field: &str, allowed: &[&str]) -> Result<(), E> {
    let items = root
        .get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for (i, it) in items.enumerate() {
        check_keys(&format!("{field}[{i}]"), it, allowed)?;
        for key in ["type", "source", "as", "op", "when"] {
            if it.get(key).is_some_and(|v| v.is_array() || v.is_object()) {
                return Err(E::Shape(format!("{field}[{i}].{key}: must be a string")));
            }
        }
        if let Some(r) = it.get("right") {
            check_keys(&format!("{field}[{i}].right"), r, &["extract", "param"])?;
        }
        let args = it
            .get("args")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for (j, a) in args.enumerate() {
            check_keys(&format!("{field}[{i}].args[{j}]"), a, &["param"])?;
        }
    }
    Ok(())
}

fn precheck(root: &Value) -> Result<(), E> {
    check_keys("$", root, TOP)?;
    check_list(root, "params", &["name", "type"])?;
    check_list(root, "measure", &["id", "bin", "args", "timeout_s"])?;
    check_list(root, "extract", &["id", "from", "source", "as"])?;
    check_list(root, "unmeasured", &["when", "id", "left", "op", "right"])?;
    let entries = root
        .get("unmeasured")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for (i, u) in entries.enumerate().filter(|(_, u)| u.get("when").is_some()) {
        check_keys(&format!("unmeasured[{i}]"), u, &["when"])?;
    }
    if root
        .pointer("/predicate/op")
        .is_some_and(|v| v.is_array() || v.is_object())
    {
        return Err(E::Shape("predicate.op: must be a string".into()));
    }
    for (path, allowed) in [("predicate", CMP), ("falsifier", &["target", "patch"][..])] {
        if let Some(v) = root.get(path) {
            check_keys(path, v, allowed)?;
        }
    }
    let right = root.pointer("/predicate/right");
    right.map_or(Ok(()), |r| {
        check_keys("predicate.right", r, &["extract", "param"])
    })
}

/// Parse YAML text into a contract. Shape only; call [`GateContract::validate`] next.
pub fn parse(text: &str) -> Result<GateContract, ContractError> {
    // Duplicate keys, merge keys and aliases are refused; one document only.
    let options = serde_saphyr::options! {
        duplicate_keys: serde_saphyr::options::DuplicateKeyPolicy::Error,
        merge_keys: serde_saphyr::options::MergeKeyPolicy::Error,
        alias_limits: serde_saphyr::alias_limits! { max_total_replayed_events: 0 },
        budget: serde_saphyr::budget! { max_documents: 1 },
    };
    let tree: Value =
        serde_saphyr::from_str_with_options(text, options).map_err(|e| E::Syntax(e.to_string()))?;
    precheck(&tree)?;
    serde_json::from_value(tree).map_err(|e| E::Shape(e.to_string()))
}

pub(crate) fn valid_id(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=63).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn ty_of(p: ParamType) -> ValueType {
    match p {
        ParamType::Integer => ValueType::Integer,
        ParamType::String | ParamType::Path => ValueType::String,
    }
}

impl GateContract {
    /// Cross-field rules. `stem` is the contract file name without extension.
    pub fn validate(&self, stem: &str) -> Result<(), ContractError> {
        self.check_head(stem)?;
        self.check_steps()?;
        self.check_ids()?;
        self.check_refs()?;
        let t = &self.falsifier.target;
        let bad = t.is_empty() || t.starts_with('/') || t.split('/').any(|p| p == "..");
        if bad || t.contains('\0') {
            return Err(E::TargetPath {
                path: "falsifier.target".into(),
            });
        }
        if self.falsifier.patch.contains('\0') {
            return Err(E::NulByte {
                path: "falsifier.patch".into(),
            });
        }
        for (i, c) in self.composes.iter().enumerate() {
            id_ok(&format!("composes[{i}]"), c)?;
        }
        Ok(())
    }

    fn check_head(&self, stem: &str) -> Result<(), E> {
        if self.schema != "gate-contract/v1" {
            return Err(E::Schema {
                path: "schema".into(),
            });
        }
        id_ok("id", &self.id)?;
        if self.id != stem {
            let (id, stem) = (self.id.clone(), stem.to_string());
            return Err(E::IdStemMismatch {
                path: "id".into(),
                id,
                stem,
            });
        }
        let a = &self.asks;
        if a.trim().is_empty() || a.contains(['\n', '\r', '\0']) {
            return Err(E::Asks {
                path: "asks".into(),
            });
        }
        count("measure", self.measure.len(), 1, 8)?;
        count("extract", self.extract.len(), 1, usize::MAX)?;
        count("unmeasured", self.unmeasured.len(), 1, usize::MAX)
    }

    fn check_steps(&self) -> Result<(), E> {
        for (i, s) in self.measure.iter().enumerate() {
            let p = format!("measure[{i}]");
            if !(1..=600).contains(&s.timeout_s) {
                return Err(E::Timeout {
                    path: format!("{p}.timeout_s"),
                    value: s.timeout_s,
                });
            }
            if s.bin.is_empty() || s.bin == "." || s.bin == ".." || s.bin.contains(['/', '\0']) {
                return Err(E::BinName {
                    path: format!("{p}.bin"),
                });
            }
            self.check_args(&p, &s.args)?;
        }
        Ok(())
    }

    fn check_args(&self, p: &str, args: &[Arg]) -> Result<(), E> {
        for (j, a) in args.iter().enumerate() {
            let path = format!("{p}.args[{j}]");
            match a {
                Arg::Literal(l) if l.contains('\0') => return Err(E::NulByte { path }),
                Arg::Literal(l) => {
                    if let Some(kind) = shell_control(l) {
                        return Err(E::ShellControl { path, kind });
                    }
                }
                Arg::Param { param } if !self.params.iter().any(|q| &q.name == param) => {
                    return Err(E::UnresolvedRef {
                        path,
                        name: param.clone(),
                    })
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Every id in one namespace, in document order, each in id format.
    fn check_ids(&self) -> Result<(), E> {
        let mut seen = HashSet::new();
        let mut add = |path: String, id: &str| -> Result<(), E> {
            id_ok(&path, id)?;
            if seen.insert(id.to_string()) {
                return Ok(());
            }
            Err(E::DuplicateId {
                path,
                id: id.into(),
            })
        };
        for (i, p) in self.params.iter().enumerate() {
            add(format!("params[{i}].name"), &p.name)?;
        }
        for (i, s) in self.measure.iter().enumerate() {
            add(format!("measure[{i}].id"), &s.id)?;
        }
        for (i, x) in self.extract.iter().enumerate() {
            add(format!("extract[{i}].id"), &x.id)?;
        }
        add("predicate.id".into(), &self.predicate.id)?;
        for (i, u) in self.unmeasured.iter().enumerate() {
            if let Unmeasured::Compare(c) = u {
                add(format!("unmeasured[{i}].id"), &c.id)?;
            }
        }
        Ok(())
    }

    fn check_refs(&self) -> Result<(), E> {
        let mut used = HashSet::new();
        for (i, x) in self.extract.iter().enumerate() {
            if !self.measure.iter().any(|s| s.id == x.from) {
                let path = format!("extract[{i}].from");
                return Err(E::UnresolvedRef {
                    path,
                    name: x.from.clone(),
                });
            }
        }
        self.check_cmp("predicate", &self.predicate, &mut used)?;
        for (i, u) in self.unmeasured.iter().enumerate() {
            if let Unmeasured::Compare(c) = u {
                self.check_cmp(&format!("unmeasured[{i}]"), c, &mut used)?;
            }
        }
        for (i, x) in self.extract.iter().enumerate() {
            if !used.contains(&x.id) {
                let path = format!("extract[{i}]");
                return Err(E::UnusedExtract {
                    path,
                    id: x.id.clone(),
                });
            }
        }
        Ok(())
    }

    fn extract_ty(&self, name: &str) -> Option<ValueType> {
        self.extract
            .iter()
            .find(|x| x.id == name)
            .map(|x| x.as_type)
    }

    fn param_ty(&self, name: &str) -> Option<ValueType> {
        self.params
            .iter()
            .find(|p| p.name == name)
            .map(|p| ty_of(p.ty))
    }

    fn check_cmp(&self, p: &str, c: &Comparison, used: &mut HashSet<String>) -> Result<(), E> {
        let unresolved = |f: &str, n: &str| E::UnresolvedRef {
            path: format!("{p}.{f}"),
            name: n.into(),
        };
        let lt = self.extract_ty(&c.left).or_else(|| self.param_ty(&c.left));
        let lt = lt.ok_or_else(|| unresolved("left", &c.left))?;
        used.insert(c.left.clone());
        if lt == ValueType::String && !matches!(c.op, Op::Eq | Op::Ne) {
            return Err(E::OpNotAllowed {
                path: format!("{p}.op"),
            });
        }
        let path = format!("{p}.right");
        let rt = match &c.right {
            Right::Str(l) if l.contains('\0') => return Err(E::NulByte { path }),
            Right::Int(_) | Right::Str(_) => {
                let is_int = matches!(c.right, Right::Int(_));
                if is_int != (lt == ValueType::Integer) {
                    return Err(E::LiteralType { path });
                }
                return Ok(());
            }
            Right::Extract { extract } => {
                used.insert(extract.clone());
                self.extract_ty(extract)
                    .ok_or_else(|| unresolved("right", extract))?
            }
            Right::Param { param } => self
                .param_ty(param)
                .ok_or_else(|| unresolved("right", param))?,
        };
        if rt == lt {
            Ok(())
        } else {
            Err(E::TypeMismatch { path })
        }
    }
}

fn id_ok(path: &str, id: &str) -> Result<(), E> {
    if valid_id(id) {
        return Ok(());
    }
    Err(E::InvalidId {
        path: path.into(),
        id: id.into(),
    })
}

fn count(path: &str, count: usize, min: usize, max: usize) -> Result<(), E> {
    if (min..=max).contains(&count) {
        return Ok(());
    }
    Err(E::Count {
        path: path.into(),
        count,
        min,
        max,
    })
}

/// Names the shell construct an argv entry would carry into a shell, if any.
/// Refused: a command substitution (`$(` or a backtick anywhere in the text),
/// an entry whose first whitespace-separated word is `eval`, and an entry with
/// a whitespace-separated word that is exactly `|`. Anything else is data: the
/// generator quotes it, and `a|b`, `evaluate` or `$HOME` pass through.
fn shell_control(text: &str) -> Option<&'static str> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if text.contains("$(") || text.contains('`') {
        Some("command substitution")
    } else if words.first() == Some(&"eval") {
        Some("eval")
    } else if words.contains(&"|") {
        Some("pipe")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"schema: gate-contract/v1
id: file-length
asks: Is NOTES.md at most 8000 bytes?
params: []
measure:
  - id: size
    bin: jq
    args: ["-R", "-s", "utf8bytelength", "NOTES.md"]
    timeout_s: 10
extract:
  - id: bytes
    from: size
    source: stdout
    as: integer
predicate:
  id: within-limit
  left: bytes
  op: le
  right: 8000
unmeasured:
  - when: step-nonzero-exit
  - {id: empty-file, left: bytes, op: eq, right: 0}
falsifier:
  target: NOTES.md
  patch: |
    --- a/NOTES.md
    +++ b/NOTES.md
    @@ -1 +1 @@
    -short
    +a much longer line
composes: []
"#;

    fn with(from: &str, to: &str) -> String {
        assert!(BASE.contains(from), "fixture anchor missing: {from}");
        BASE.replacen(from, to, 1)
    }

    fn err_for(yaml: &str, stem: &str) -> ContractError {
        match parse(yaml) {
            Err(e) => e,
            Ok(c) => c.validate(stem).expect_err("contract should be refused"),
        }
    }

    fn err(from: &str, to: &str) -> ContractError {
        err_for(&with(from, to), "file-length")
    }

    fn ok(yaml: &str) {
        parse(yaml).unwrap().validate("file-length").unwrap();
    }

    const PARAMS: &str =
        "params: [{name: lim, type: integer}, {name: p, type: path}, {name: s, type: string}]";
    const NAME_X: &str = "  - {id: name, from: size, source: stdout, as: string}\npredicate";

    #[test]
    fn valid_contract_parses_and_validates() {
        let c = parse(BASE).unwrap();
        c.validate("file-length").unwrap();
        assert_eq!(c.measure[0].args.len(), 4);
        assert!(c.falsifier.patch.contains("+++ b/NOTES.md"));
    }

    #[test]
    fn valid_with_params_and_reference_forms() {
        let y = with("params: []", PARAMS)
            .replace("\"NOTES.md\"]", "\"NOTES.md\", {param: p}]")
            .replace("op: le\n  right: 8000", "op: le\n  right: {param: lim}");
        ok(&y);
        ok(&with("right: 8000", "right: {extract: bytes}"));
        let y = with("params: []", PARAMS).replace("left: bytes\n  op: le", "left: p\n  op: ne");
        ok(&y.replace("right: 8000", "right: {param: s}"));
        ok(&with("right: 8000", "right: 8000")
            .replace("left: bytes\n  op: le", "left: bytes\n  op: ge"));
    }

    #[test]
    fn hostile_arguments_round_trip_byte_exact() {
        let hostile = ["a b", "it's \"q\"", "*.rs", "-rf", "l1\nl2", "--", ""];
        // A pipe, eval or command substitution is refused, not round-tripped.
        let refused = "$(id) | cat > /x";
        assert!(matches!(
            err(r#""NOTES.md""#, &format!("{refused:?}")),
            ContractError::ShellControl { path, .. } if path == "measure[0].args[3]"
        ));
        let list = hostile
            .iter()
            .map(|h| format!("{h:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let c = parse(&with(r#""-R", "-s", "utf8bytelength", "NOTES.md""#, &list)).unwrap();
        let got: Vec<&str> = c.measure[0]
            .args
            .iter()
            .map(|a| match a {
                Arg::Literal(s) => s.as_str(),
                Arg::Param { .. } => "<param>",
            })
            .collect();
        assert_eq!(got, hostile);
        c.validate("file-length").unwrap();
    }

    #[test]
    fn unknown_keys_refused_at_every_level() {
        let cases = [
            ("composes: []", "composes: []\nbogus: 1", "$"),
            ("timeout_s: 10", "timeout_s: 10\n    bogus: 1", "measure[0]"),
            ("as: integer", "as: integer\n    bogus: 1", "extract[0]"),
            ("op: le", "op: le\n  bogus: 1", "predicate"),
            (
                "right: 8000",
                "right: {extract: bytes, bogus: 1}",
                "predicate.right",
            ),
            (
                "target: NOTES.md",
                "target: NOTES.md\n  bogus: 1",
                "falsifier",
            ),
            (
                "params: []",
                "params: [{name: a, type: path, bogus: 1}]",
                "params[0]",
            ),
            (
                "\"NOTES.md\"]",
                "{param: a, bogus: 1}]",
                "measure[0].args[3]",
            ),
            (
                "op: eq, right: 0}",
                "op: eq, right: 0, bogus: 1}",
                "unmeasured[1]",
            ),
            (
                "op: eq, right: 0}",
                "op: eq, right: {param: a, bogus: 1}}",
                "unmeasured[1].right",
            ),
            (
                "- when: step-nonzero-exit",
                "- when: step-nonzero-exit\n    id: x",
                "unmeasured[0]",
            ),
        ];
        for (from, to, want) in cases {
            match err(from, to) {
                ContractError::UnknownKey { path, key } => {
                    assert_eq!(
                        (path.as_str(), key.as_str()),
                        (
                            want,
                            if want == "unmeasured[0]" {
                                "id"
                            } else {
                                "bogus"
                            }
                        ),
                        "{from}"
                    )
                }
                other => panic!("{want}: {other:?}"),
            }
        }
    }

    #[test]
    fn syntax_and_shape_errors() {
        assert!(matches!(err_for("a: [", "x"), ContractError::Syntax(_)));
        for y in [
            "- a\n- b".to_string(),
            with("measure:\n  - id: size\n    bin: jq\n    args: [\"-R\", \"-s\", \"utf8bytelength\", \"NOTES.md\"]\n    timeout_s: 10\n", "measure: 5\n"),
            with("timeout_s: 10", "timeout_s: x"),
            with("    timeout_s: 10\n", ""),
            with("\"-R\"", "10"),
            with("\"-R\"", "null"),
            with("when: step-nonzero-exit", "when: not-a-builtin"),
            with("source: stdout", "source: file"),
            with("op: le", "op: lt2"),
        ] {
            let e = err_for(&y, "file-length");
            assert!(matches!(e, ContractError::Shape(_)), "{e:?} for {y}");
        }
    }

    #[test]
    fn schema_id_and_stem() {
        assert!(matches!(
            err("gate-contract/v1", "gate-contract/v2"),
            ContractError::Schema { .. }
        ));
        let bad = |id: &str| matches!(err("id: file-length", &format!("id: {id}")), ContractError::InvalidId { path, .. } if path == "id");
        for id in ["File", "1a", "-a", "a_b", "\"\"", &"a".repeat(64)] {
            assert!(bad(id), "{id}");
        }
        let long = "a".repeat(63);
        parse(&with("id: file-length", &format!("id: {long}")))
            .unwrap()
            .validate(&long)
            .unwrap();
        assert!(
            matches!(err_for(BASE, "other"), ContractError::IdStemMismatch { stem, .. } if stem == "other")
        );
        let one = with("id: file-length", "id: a");
        parse(&one).unwrap().validate("a").unwrap();
        let digits = with("id: file-length", "id: a0-9z");
        parse(&digits).unwrap().validate("a0-9z").unwrap();
    }

    #[test]
    fn asks_must_be_one_non_empty_line() {
        for a in ["\"\"", "\"  \"", "\"a\\nb\"", "\"a\\rb\"", "\"a\\n\""] {
            assert!(
                matches!(
                    err(
                        "asks: Is NOTES.md at most 8000 bytes?",
                        &format!("asks: {a}")
                    ),
                    ContractError::Asks { .. }
                ),
                "{a}"
            );
        }
        ok(&with("asks: Is NOTES.md at most 8000 bytes?", "asks: x"));
    }

    #[test]
    fn counts() {
        let step = "  - {id: s2, bin: jq, args: [], timeout_s: 1}\n";
        let n = |k: usize| {
            let extra: String = (0..k)
                .map(|i| step.replace("s2", &format!("t{i}")))
                .collect();
            with("extract:\n", &format!("{extra}extract:\n"))
        };
        assert!(
            matches!(err_for(&n(8), "file-length"), ContractError::Count { path, count: 9, min: 1, max: 8 } if path == "measure")
        );
        ok(&n(7));
        let none = with("measure:\n  - id: size\n    bin: jq\n    args: [\"-R\", \"-s\", \"utf8bytelength\", \"NOTES.md\"]\n    timeout_s: 10\n", "measure: []\n");
        assert!(
            matches!(err_for(&none, "file-length"), ContractError::Count { path, count: 0, .. } if path == "measure")
        );
        let no_x = with(
            "extract:\n  - id: bytes\n    from: size\n    source: stdout\n    as: integer\n",
            "extract: []\n",
        );
        assert!(
            matches!(err_for(&no_x, "file-length"), ContractError::Count { path, count: 0, .. } if path == "extract")
        );
        let no_u = with("unmeasured:\n  - when: step-nonzero-exit\n  - {id: empty-file, left: bytes, op: eq, right: 0}\n", "unmeasured: []\n");
        assert!(
            matches!(err_for(&no_u, "file-length"), ContractError::Count { path, count: 0, .. } if path == "unmeasured")
        );
    }

    #[test]
    fn timeout_bounds() {
        for (t, bad) in [
            ("0", true),
            ("1", false),
            ("600", false),
            ("601", true),
            ("-5", true),
        ] {
            let y = with("timeout_s: 10", &format!("timeout_s: {t}"));
            if bad {
                assert!(
                    matches!(err_for(&y, "file-length"), ContractError::Timeout { path, value } if path == "measure[0].timeout_s" && value == t.parse::<i64>().unwrap()),
                    "{t}"
                );
            } else {
                ok(&y);
            }
        }
    }

    #[test]
    fn bin_must_be_a_bare_name() {
        for b in ["/usr/bin/jq", "./jq", "bin/jq", "\"\"", "\"j\\0q\""] {
            assert!(
                matches!(err("bin: jq", &format!("bin: {b}")), ContractError::BinName { path } if path == "measure[0].bin"),
                "{b}"
            );
        }
    }

    #[test]
    fn nul_refused_in_arguments() {
        assert!(
            matches!(err("\"NOTES.md\"", "\"a\\0b\""), ContractError::NulByte { path } if path == "measure[0].args[3]")
        );
    }

    #[test]
    fn refuses_pipe_in_argument() {
        for arg in ["|", "a | b", "$(id) | cat > /x"] {
            let want = if arg.contains("$(") {
                "command substitution"
            } else {
                "pipe"
            };
            assert!(
                matches!(err("\"NOTES.md\"", &format!("{arg:?}")), ContractError::ShellControl { path, kind } if path == "measure[0].args[3]" && kind == want),
                "{arg}"
            );
        }
    }

    #[test]
    fn refuses_eval_and_command_substitution() {
        for (arg, want) in [
            ("eval", "eval"),
            ("eval rm -rf x", "eval"),
            ("$(id)", "command substitution"),
            ("`id`", "command substitution"),
            ("x $(id) y", "command substitution"),
        ] {
            assert!(
                matches!(err("\"NOTES.md\"", &format!("{arg:?}")), ContractError::ShellControl { path, kind } if path == "measure[0].args[3]" && kind == want),
                "{arg}"
            );
        }
    }

    #[test]
    fn ordinary_arguments_still_accepted() {
        ok(&with(
            "\"NOTES.md\"",
            r#""evaluate", "retrieval", "echo eval", "a|b", "--|", "$HOME", "-|", "NOTES.md""#,
        ));
    }

    #[test]
    fn duplicate_and_malformed_ids() {
        let dup = |from: &str, to: &str, want: &str| match err(from, to) {
            ContractError::DuplicateId { path, id } => {
                assert_eq!((path.as_str(), id.as_str()), (want, "size"))
            }
            other => panic!("{other:?}"),
        };
        dup("- id: bytes", "- id: size", "extract[0].id");
        dup("id: within-limit", "id: size", "predicate.id");
        dup("{id: empty-file", "{id: size", "unmeasured[1].id");
        let p = with(
            "params: []",
            "params: [{name: a, type: path}, {name: a, type: path}]",
        );
        assert!(
            matches!(err_for(&p, "file-length"), ContractError::DuplicateId { path, .. } if path == "params[1].name")
        );
        assert!(
            matches!(err("- id: size", "- id: Size"), ContractError::InvalidId { path, .. } if path == "measure[0].id")
        );
        assert!(
            matches!(err("{id: empty-file", "{id: Bad"), ContractError::InvalidId { path, .. } if path == "unmeasured[1].id")
        );
    }

    #[test]
    fn references_must_resolve() {
        let unresolved = |e: ContractError, want: &str| match e {
            ContractError::UnresolvedRef { path, .. } => assert_eq!(path, want),
            other => panic!("{want}: {other:?}"),
        };
        unresolved(err("from: size", "from: nope"), "extract[0].from");
        unresolved(err("left: bytes", "left: nope"), "predicate.left");
        unresolved(
            err("right: 8000", "right: {extract: nope}"),
            "predicate.right",
        );
        unresolved(
            err("right: 8000", "right: {param: nope}"),
            "predicate.right",
        );
        unresolved(
            err("left: bytes, op: eq", "left: nope, op: eq"),
            "unmeasured[1].left",
        );
        unresolved(err("\"NOTES.md\"", "{param: nope}"), "measure[0].args[3]");
    }

    #[test]
    fn unused_extract_refused() {
        let y = with(
            "predicate",
            "  - {id: other, from: size, source: exit_code, as: integer}\npredicate",
        );
        assert!(
            matches!(err_for(&y, "file-length"), ContractError::UnusedExtract { path, id } if path == "extract[1]" && id == "other")
        );
        let used_right = y.replace("right: 8000", "right: {extract: other}");
        ok(&used_right);
    }

    #[test]
    fn operator_and_literal_types() {
        let s = with("predicate", NAME_X);
        let strcmp = |op: &str, right: &str| {
            s.replace(
                "left: bytes\n  op: le\n  right: 8000",
                &format!("left: name\n  op: {op}\n  right: {right}"),
            )
        };
        for op in ["lt", "le", "gt", "ge"] {
            assert!(
                matches!(err_for(&strcmp(op, "x"), "file-length"), ContractError::OpNotAllowed { path } if path == "predicate.op"),
                "{op}"
            );
        }
        for op in ["eq", "ne"] {
            ok(&strcmp(op, "x"));
        }
        assert!(
            matches!(err("right: 8000", "right: \"8000\""), ContractError::LiteralType { path } if path == "predicate.right")
        );
        assert!(matches!(
            err_for(&strcmp("eq", "5"), "file-length"),
            ContractError::LiteralType { .. }
        ));
        let un = with(
            "{id: empty-file, left: bytes, op: eq",
            "{id: empty-file, left: bytes, op: eq",
        )
        .replace("right: 0}", "right: zero}");
        assert!(
            matches!(err_for(&un, "file-length"), ContractError::LiteralType { path } if path == "unmeasured[1].right")
        );
        let un_op = s.replace(
            "left: bytes, op: eq, right: 0",
            "left: name, op: gt, right: a",
        );
        assert!(
            matches!(err_for(&un_op, "file-length"), ContractError::OpNotAllowed { path } if path == "unmeasured[1].op")
        );
        let mismatch = with("params: []", PARAMS).replace("right: 8000", "right: {param: s}");
        assert!(
            matches!(err_for(&mismatch, "file-length"), ContractError::TypeMismatch { path } if path == "predicate.right")
        );
        let mismatch = with("predicate", NAME_X).replace("right: 8000", "right: {extract: name}");
        assert!(matches!(
            err_for(&mismatch, "file-length"),
            ContractError::TypeMismatch { .. }
        ));
    }

    #[test]
    fn falsifier_target_must_be_relative() {
        for t in ["/etc/passwd", "../x", "a/../b", "a/..", "\"\"", "\"a\\0b\""] {
            assert!(
                matches!(err("target: NOTES.md", &format!("target: {t}")), ContractError::TargetPath { path } if path == "falsifier.target"),
                "{t}"
            );
        }
        ok(&with("target: NOTES.md", "target: dir/..x/NOTES.md"));
    }

    #[test]
    fn composes_ids_checked_and_errors_display() {
        ok(&with("composes: []", "composes: [other-gate]"));
        let e = err("composes: []", "composes: [Bad]");
        assert!(matches!(&e, ContractError::InvalidId { path, .. } if path == "composes[0]"));
        assert_eq!(e.to_string(), "composes[0]: invalid id `Bad`");
        assert_eq!(
            err("gate-contract/v1", "x").to_string(),
            "schema: schema must be gate-contract/v1"
        );
    }

    #[test]
    fn nul_in_asks_and_string_right_refused() {
        let e = err("asks: Is NOTES.md at most 8000 bytes?", "asks: \"a\\0b\"");
        assert!(matches!(e, ContractError::Asks { path } if path == "asks"));
        let y = with("predicate", NAME_X).replace(
            "left: bytes\n  op: le\n  right: 8000",
            "left: name\n  op: eq\n  right: \"a\\0b\"",
        );
        assert!(
            matches!(err_for(&y, "file-length"), ContractError::NulByte { path } if path == "predicate.right")
        );
    }

    /// One row per string field of the contract: it is refused with NUL, or a
    /// format rule (id format, equality, resolution, enum) already covers it.
    #[test]
    fn every_string_field_is_nul_checked_or_format_covered() {
        let nul = "\"a\\0b\"";
        let y = with("params: []", "params: [{name: p, type: string}]");
        let rows: Vec<(&str, String)> = vec![
            ("schema", with("gate-contract/v1", nul)),
            ("id", with("id: file-length", &format!("id: {nul}"))),
            (
                "asks",
                with(
                    "asks: Is NOTES.md at most 8000 bytes?",
                    &format!("asks: {nul}"),
                ),
            ),
            (
                "params.name",
                with(
                    "params: []",
                    &format!("params: [{{name: {nul}, type: string}}]"),
                ),
            ),
            ("measure.id", with("id: size", &format!("id: {nul}"))),
            ("measure.bin", with("bin: jq", &format!("bin: {nul}"))),
            ("measure.args", with("\"-R\"", nul)),
            ("extract.id", with("id: bytes", &format!("id: {nul}"))),
            ("extract.from", with("from: size", &format!("from: {nul}"))),
            (
                "predicate.id",
                with("id: within-limit", &format!("id: {nul}")),
            ),
            (
                "predicate.left",
                with("left: bytes\n  op: le", &format!("left: {nul}\n  op: le")),
            ),
            (
                "predicate.right.extract",
                with("right: 8000", &format!("right: {{extract: {nul}}}")),
            ),
            (
                "predicate.right.param",
                with("right: 8000", &format!("right: {{param: {nul}}}")),
            ),
            (
                "predicate.right.str",
                with("predicate", NAME_X).replace(
                    "left: bytes\n  op: le\n  right: 8000",
                    &format!("left: name\n  op: eq\n  right: {nul}"),
                ),
            ),
            (
                "unmeasured.id",
                with("id: empty-file", &format!("id: {nul}")),
            ),
            (
                "unmeasured.left",
                with("left: bytes, op: eq", &format!("left: {nul}, op: eq")),
            ),
            (
                "unmeasured.right",
                with("predicate", NAME_X).replace(
                    "{id: empty-file, left: bytes, op: eq, right: 0}",
                    &format!("{{id: empty-file, left: name, op: eq, right: {nul}}}"),
                ),
            ),
            (
                "falsifier.target",
                with("target: NOTES.md", &format!("target: {nul}")),
            ),
            (
                "falsifier.patch",
                format!(
                    "{}  patch: {nul}\ncomposes: []\n",
                    BASE.split("  patch: |").next().unwrap()
                ),
            ),
            (
                "composes",
                with("composes: []", &format!("composes: [{nul}]")),
            ),
            (
                "args.param",
                y.replace("\"NOTES.md\"]", &format!("\"NOTES.md\", {{param: {nul}}}]")),
            ),
        ];
        for (name, yaml) in rows {
            assert!(
                parse(&yaml).is_err() || parse(&yaml).unwrap().validate("file-length").is_err(),
                "accepted: {name}"
            );
        }
        let head = BASE.split("  patch: |").next().unwrap();
        let e = err_for(
            &format!("{head}  patch: \"a\\0b\"\ncomposes: []\n"),
            "file-length",
        );
        assert!(matches!(e, ContractError::NulByte { path } if path == "falsifier.patch"));
    }

    #[test]
    fn duplicate_keys_refused() {
        let dup_op = with("  op: le\n", "  op: le\n  op: ge\n");
        let dup_top = format!("{BASE}unmeasured:\n  - when: step-timeout\n");
        let dup_param = with(
            "params: []",
            "params: [{name: p, type: string}, {name: p, type: string}]",
        );
        let dup_nested = with("timeout_s: 10", "timeout_s: 10\n    timeout_s: 11");
        let dup_flow = with("{id: empty-file,", "{id: empty-file, id: other,");
        for (n, y) in [
            ("op", dup_op),
            ("top", dup_top),
            ("nested", dup_nested),
            ("flow", dup_flow),
        ] {
            assert!(parse(&y).is_err(), "accepted duplicate key: {n}");
        }
        assert!(matches!(
            err_for(&dup_param, "file-length"),
            ContractError::DuplicateId { .. }
        ));
    }

    #[test]
    fn yaml_envelope_refused() {
        let rows = [
            ("two documents", format!("{BASE}---\n{BASE}")),
            ("trailing document", format!("{BASE}---\nfoo: bar\n")),
            ("trailing content", format!("{BASE}...\nfoo")),
            ("empty", String::new()),
            ("null", "~".to_string()),
            (
                "anchor and alias",
                with("params: []", "params: &a []").replace("composes: []", "composes: *a"),
            ),
            (
                "merge key",
                with(
                    "predicate:\n  id: within-limit",
                    "x-base: &b {id: within-limit}\npredicate:\n  <<: *b",
                ),
            ),
            (
                "merge key in step",
                with("    bin: jq", "    <<: {bin: jq}"),
            ),
            ("unknown top key", format!("{BASE}extra: 1\n")),
            ("non-string key", format!("{BASE}1: x\n")),
            ("null key", format!("{BASE}~: x\n")),
            ("seq key", format!("{BASE}? [a]\n: x\n")),
            ("float timeout", with("timeout_s: 10", "timeout_s: 10.5")),
            ("string timeout", with("timeout_s: 10", "timeout_s: \"10\"")),
            ("bool id", with("id: file-length", "id: true")),
            ("null params", with("params: []", "params: ~")),
            ("null composes", with("composes: []", "composes:")),
        ];
        for (n, y) in rows {
            let r = parse(&y).map(|c| c.validate("file-length"));
            assert!(!matches!(r, Ok(Ok(()))), "accepted: {n}");
        }
    }

    #[test]
    fn bin_dot_names_refused() {
        for b in [".", ".."] {
            let e = err("bin: jq", &format!("bin: \"{b}\""));
            assert!(
                matches!(e, ContractError::BinName { path } if path == "measure[0].bin"),
                "{b}"
            );
        }
    }

    #[test]
    fn wrong_shapes_refused() {
        let pred = "predicate:\n  id: within-limit\n  left: bytes\n  op: le\n  right: 8000\n";
        let fals = "falsifier:\n  target: NOTES.md\n  patch: |";
        let step = "  - id: size\n    bin: jq\n    args: [\"-R\", \"-s\", \"utf8bytelength\", \"NOTES.md\"]\n    timeout_s: 10\n";
        let ext = "  - id: bytes\n    from: size\n    source: stdout\n    as: integer\n";
        let cases = [
            (pred, "predicate: [within-limit, bytes, le, 8000]\n"),
            (fals, "falsifier:\n  - NOTES.md\n  - |"),
            (step, "  - [size, jq, [], 10]\n"),
            (ext, "  - [bytes, size, stdout, integer]\n"),
            ("params: []", "params: [[lim, integer]]"),
            ("op: le", "op: {le: null}"),
            ("source: stdout", "source: {stdout: null}"),
            ("as: integer", "as: [integer]"),
            ("when: step-nonzero-exit", "when: {step-nonzero-exit: null}"),
            ("right: 8000", "right: [extract, bytes]"),
            (
                "{id: empty-file, left: bytes, op: eq, right: 0}",
                "[empty-file, bytes, eq, 0]",
            ),
        ];
        for (from, to) in cases {
            let r = parse(&with(from, to));
            assert!(matches!(r, Err(ContractError::Shape(_))), "{from}: {r:?}");
        }
        let r = parse("[a, b]");
        assert!(matches!(r, Err(ContractError::Shape(_))), "{r:?}");
        let p = with("params: []", "params: [{name: lim, type: [integer]}]");
        assert!(matches!(parse(&p), Err(ContractError::Shape(_))));
        ok(BASE);
    }
}
