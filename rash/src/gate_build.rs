//! Gate script generator (`gate-contract/v1`, generator schema 1).
//!
//! A validated contract goes in, script text comes out. Contract strings are
//! only ever emitted inside single quotes, so they reach the script as data.
//! The text is a pure function of the contract: no clock, host or path.

use crate::gate_contract::{
    Arg, Comparison, ContractError, GateContract, Op, ParamType, Right, Source, Unmeasured,
    ValueType,
};
use std::fmt::Write;

/// Generator schema version written to the header (not the bashrs release).
pub const SCHEMA_VERSION: u32 = 1;

/// Static bash: verdict helpers, step runner, extractors. Reads `ID` and `scratch`.
const PRELUDE: &str = r#"set -euo pipefail
export LC_ALL=C
trap 'exit 2' ERR
unm() { printf 'GATE %s UNMEASURED reason=%s step=%s\n' "$ID" "$1" "$2"; exit 2; }
scratch=$(mktemp -d) || unm step-cannot-start -
trap 'rm -rf -- "${scratch:?}"' EXIT
h=
enc() {
  local s="$1" o= c i
  for ((i = 0; i < ${#s}; i++)); do
    c=${s:i:1}
    case "$c" in
      [A-Za-z0-9._:/@+-]) o+="$c" ;;
      *) printf -v h '%02X' "'$c"; o+="%$h" ;;
    esac
  done
  printf '%s' "$o"
}
run() {
  local sid=$1 t=$2 rc=0
  shift 2
  command -v -- "$1" >/dev/null 2>&1 || unm step-cannot-start "$sid"
  timeout -k 1 "$t" "$@" </dev/null >"$scratch/$sid.out" || rc=$?
  case "$rc" in
    0) ;;
    124 | 137) unm step-timeout "$sid" ;;
    126 | 127) unm step-cannot-start "$sid" ;;
    *) unm step-nonzero-exit "$sid" ;;
  esac
}
int() {
  local neg=
  [[ $1 =~ ^-?[0-9]{1,18}$ ]] || unm extract-unreadable "$2"
  case "$1" in -*) neg=- ;; esac
  RV="$neg$((10#${1#-}))"
}
rd() {
  local f=$scratch/$1.out v
  [ -s "$f" ] || unm extract-unreadable "$1"
  tr -d '\0' <"$f" | cmp -s - "$f" || unm extract-unreadable "$1"
  v=$(cat "$f"; printf x)
  v=${v%x}
  v=${v%$'\n'}
  case "$v" in *$'\n'*) unm extract-unreadable "$1" ;; esac
  RV="$v"
}
"#;

/// Single-quote a string; the only way contract text enters the script.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn is_int(c: &GateContract, name: &str) -> bool {
    let from_extract = c.extract.iter().find(|x| x.id == name);
    match (from_extract, c.params.iter().find(|p| p.name == name)) {
        (Some(x), _) => x.as_type == ValueType::Integer,
        (None, p) => p.is_some_and(|p| p.ty == ParamType::Integer),
    }
}

/// Shell variable holding an extract (`x<i>`) or a param (`p<i>`).
fn var(c: &GateContract, name: &str) -> String {
    match c.extract.iter().position(|x| x.id == name) {
        Some(i) => format!("\"$x{i}\""),
        None => format!(
            "\"$p{}\"",
            c.params.iter().position(|p| p.name == name).unwrap_or(0)
        ),
    }
}

fn op_word(o: Op) -> &'static str {
    match o {
        Op::Eq => "eq",
        Op::Ne => "ne",
        Op::Lt => "lt",
        Op::Le => "le",
        Op::Gt => "gt",
        Op::Ge => "ge",
    }
}

/// Assign `l` and `r`, then the test for one comparison.
fn cmp_test(c: &GateContract, k: &Comparison) -> Result<(String, String), ContractError> {
    let r = match &k.right {
        Right::Int(n) => n.to_string(),
        Right::Str(s) => q(s),
        Right::Extract { extract: n } | Right::Param { param: n } => var(c, n),
    };
    let w = op_word(k.op);
    let test = if is_int(c, &k.left) {
        format!("[ \"$l\" -{w} \"$r\" ]")
    } else {
        let sym = match k.op {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                return Err(ContractError::OpNotAllowed {
                    path: format!("{}.op", k.id),
                })
            }
        };
        format!("[[ \"$l\" {sym} \"$r\" ]]")
    };
    Ok((format!("l={}\nr={r}", var(c, &k.left)), test))
}

/// Generate the gate script for a contract. The contract is re-validated, so a
/// caller cannot hand the generator an unchecked one.
pub fn generate(c: &GateContract) -> Result<String, ContractError> {
    c.validate(&c.id)?;
    let json = serde_json::to_vec(c).map_err(|e| ContractError::Shape(e.to_string()))?;
    let hash = blake3::hash(&json).to_hex();
    let mut o = format!(
        "#!/usr/bin/env bash\n# gate-contract-blake3: {hash}\n# generator-schema: {SCHEMA_VERSION}\nID={}\n{PRELUDE}",
        q(&c.id)
    );
    if !c.params.is_empty() {
        let _ = writeln!(
            o,
            "[ \"$#\" -eq {} ] || unm step-cannot-start -",
            c.params.len()
        );
        for (i, p) in c.params.iter().enumerate() {
            let get = if p.ty == ParamType::Integer {
                format!("int \"${{{}}}\" -; p{i}=$RV", i + 1)
            } else {
                format!("p{i}=\"${{{}}}\"", i + 1)
            };
            let _ = writeln!(o, "{get}");
        }
    }
    for (i, s) in c.measure.iter().enumerate() {
        let argv: Vec<String> = std::iter::once(q(&s.bin))
            .chain(s.args.iter().map(|a| match a {
                Arg::Literal(l) => q(l),
                Arg::Param { param } => var(c, param),
            }))
            .collect();
        let _ = writeln!(o, "a{i}=({})", argv.join(" "));
        let _ = writeln!(o, "run {} {} \"${{a{i}[@]}}\"", q(&s.id), s.timeout_s);
    }
    for (i, x) in c.extract.iter().enumerate() {
        let sid = q(&x.from);
        let read = match (x.source, x.as_type) {
            // A nonzero exit is always UNMEASURED, so a measured exit code is 0.
            (Source::ExitCode, _) => "RV=0".to_string(),
            (Source::Stdout, ValueType::Integer) => format!("rd {sid}; int \"$RV\" {sid}"),
            (Source::Stdout, ValueType::String) => format!("rd {sid}"),
        };
        let _ = writeln!(o, "{read}; x{i}=\"$RV\"");
    }
    for k in c.unmeasured.iter().filter_map(|u| match u {
        Unmeasured::Compare(k) => Some(k),
        Unmeasured::When { .. } => None,
    }) {
        let (assign, test) = cmp_test(c, k)?;
        let _ = writeln!(o, "{assign}\nif {test}; then unm {} -; fi", q(&k.id));
    }
    let p = &c.predicate;
    let (assign, test) = cmp_test(c, p)?;
    let _ = writeln!(
        o,
        "{assign}\nif {test}; then v=PASS; rc=0; else v=FAIL; rc=1; fi"
    );
    let _ = writeln!(
        o,
        "printf 'GATE %s %s predicate=%s left=%s op=%s right=%s\\n' \"$ID\" \"$v\" {} \"$(enc \"$l\")\" {} \"$(enc \"$r\")\"\nexit \"$rc\"",
        q(&p.id),
        op_word(p.op)
    );
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate_contract::parse;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    const BASE: &str = r#"schema: gate-contract/v1
id: g
asks: Is it small?
params: []
measure:
  - {id: s, bin: m, args: ["a"], timeout_s: 1}
extract:
  - {id: v, from: s, source: stdout, as: integer}
predicate: {id: p, left: v, op: le, right: 10}
unmeasured:
  - when: step-nonzero-exit
  - {id: neg, left: v, op: lt, right: 0}
falsifier: {target: T, patch: x}
"#;

    fn gen(y: &str) -> String {
        generate(&parse(y).unwrap()).unwrap()
    }

    fn sub(from: &str, to: &str) -> String {
        assert!(BASE.contains(from), "anchor missing: {from}");
        BASE.replacen(from, to, 1)
    }

    /// Run the script for `y` in a temp dir with fake binary `m` (a sh body).
    fn exec(y: &str, m: Option<&str>, args: &[&str]) -> (String, i32, tempfile::TempDir) {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        if let Some(body) = m {
            let f = bin.join("m");
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let script = d.path().join("g.sh");
        std::fs::write(&script, gen(y)).unwrap();
        let syntax = Command::new("bash")
            .arg("-n")
            .arg(&script)
            .status()
            .unwrap();
        assert!(syntax.success(), "bash -n refused the generated script");
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let out = Command::new("bash")
            .arg(&script)
            .args(args)
            .current_dir(d.path())
            .env_clear()
            .env("PATH", path)
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        (stdout, out.status.code().unwrap(), d)
    }

    fn verdict(y: &str, m: Option<&str>) -> (String, i32) {
        let (o, c, _d) = exec(y, m, &[]);
        assert_eq!(o.matches('\n').count(), 1, "exactly one line: {o:?}");
        (o.trim_end().to_string(), c)
    }

    #[test]
    fn pass_and_fail_exit_codes() {
        let (l, c) = verdict(BASE, Some("echo 5"));
        assert_eq!(
            (l.as_str(), c),
            ("GATE g PASS predicate=p left=5 op=le right=10", 0)
        );
        let (l, c) = verdict(BASE, Some("echo 11"));
        assert_eq!(
            (l.as_str(), c),
            ("GATE g FAIL predicate=p left=11 op=le right=10", 1)
        );
    }

    #[test]
    fn every_op_both_ways() {
        for (op, right, pass_at) in [
            ("eq", 5, 5),
            ("ne", 5, 6),
            ("lt", 5, 4),
            ("le", 5, 5),
            ("gt", 5, 6),
            ("ge", 5, 5),
        ] {
            let y = sub("op: le, right: 10", &format!("op: {op}, right: {right}"));
            let yes = format!("echo {pass_at}");
            assert_eq!(verdict(&y, Some(&yes)).1, 0, "{op} pass");
            let no = format!(
                "echo {}",
                if op == "eq" || op == "le" || op == "ge" {
                    99
                } else {
                    5
                }
            );
            let no = if op == "ge" { "echo 4".to_string() } else { no };
            assert_eq!(verdict(&y, Some(&no)).1, 1, "{op} fail");
        }
    }

    #[test]
    fn unmeasured_cases() {
        let cases: [(Option<&str>, &str, &str); 11] = [
            (None, "step-cannot-start", "s"),
            (Some("sleep 5"), "step-timeout", "s"),
            (Some("echo 5; exit 3"), "step-nonzero-exit", "s"),
            (Some("echo 5; exit 1"), "step-nonzero-exit", "s"),
            (Some("exit 0"), "extract-unreadable", "s"),
            (Some("echo 1; echo 2"), "extract-unreadable", "s"),
            (Some("echo abc"), "extract-unreadable", "s"),
            (Some("echo ''"), "extract-unreadable", "s"),
            (Some("printf '5\\0'"), "extract-unreadable", "s"),
            (Some("echo 99999999999999999999"), "extract-unreadable", "s"),
            (Some("echo -3"), "neg", "-"),
        ];
        for (m, reason, step) in cases {
            let (l, c) = verdict(BASE, m);
            assert_eq!(
                l,
                format!("GATE g UNMEASURED reason={reason} step={step}"),
                "{m:?}"
            );
            assert_eq!(c, 2);
        }
    }

    #[test]
    fn tenth_and_eleventh_params_are_not_positional_prefixes() {
        let names: Vec<String> = (1..=11).map(|i| format!("q{i}")).collect();
        let params: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, n)| serde_json::json!({"name": n, "type": if i < 9 { "string" } else { "integer" }}))
            .collect();
        let args: Vec<_> = names
            .iter()
            .map(|n| serde_json::json!({ "param": n }))
            .collect();
        let y = serde_json::json!({
            "schema": "gate-contract/v1", "id": "g", "asks": "q?", "params": params,
            "measure": [{"id": "s", "bin": "m", "args": args, "timeout_s": 1}],
            "extract": [{"id": "v", "from": "s", "source": "stdout", "as": "string"}],
            "predicate": {"id": "p", "left": "v", "op": "eq", "right": "50 60"},
            "unmeasured": [{"when": "step-timeout"}],
            "falsifier": {"target": "T", "patch": "x"}
        })
        .to_string();
        let vals = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "50", "60"];
        let (o, c, _d) = exec(&y, Some("echo \"${10} ${11}\""), &vals);
        assert_eq!(
            (o.as_str(), c),
            (
                "GATE g PASS predicate=p left=50%2060 op=eq right=50%2060\n",
                0
            )
        );
    }

    #[test]
    fn generated_script_passes_bashrs_lint() {
        use crate::linter::Severity;
        let r = crate::linter::rules::lint_shell(&gen(BASE));
        // SC2317 is a false positive: it treats `unm` (which exits) as straight-line code.
        let bad: Vec<_> = r
            .diagnostics
            .iter()
            .filter(|d| d.severity >= Severity::Warning && d.code != "SC2317")
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn string_ordering_ops_are_refused() {
        for op in [Op::Lt, Op::Le, Op::Gt, Op::Ge] {
            let mut c = parse(&sub("as: integer", "as: string")).unwrap();
            c.predicate.op = op;
            c.predicate.right = Right::Str("x".into());
            c.unmeasured.truncate(1);
            assert!(
                matches!(generate(&c), Err(ContractError::OpNotAllowed { .. })),
                "{op:?}"
            );
            // The emitter itself refuses too, not only validation.
            assert!(matches!(
                cmp_test(&c, &c.predicate),
                Err(ContractError::OpNotAllowed { .. })
            ));
        }
    }

    #[test]
    fn string_extract_must_be_one_line() {
        let y = sub("as: integer", "as: string")
            .replace("op: le, right: 10", "op: eq, right: x")
            .replace("op: lt, right: 0", "op: eq, right: zz");
        assert_eq!(verdict(&y, Some("echo x")).1, 0);
        let (l, c) = verdict(&y, Some("echo x; echo x"));
        assert_eq!(
            (l.as_str(), c),
            ("GATE g UNMEASURED reason=extract-unreadable step=s", 2)
        );
    }

    #[test]
    fn step_output_never_reaches_stdout_and_octal_is_decimal() {
        let (o, c, _d) = exec(BASE, Some("echo 007; echo noise >&2"), &[]);
        assert_eq!(
            (o.as_str(), c),
            ("GATE g PASS predicate=p left=7 op=le right=10\n", 0)
        );
    }

    #[test]
    fn hostile_literals_reach_the_binary_as_data() {
        let hostile = [
            "a b",
            "it's \"q\"",
            "$(touch pwned)",
            "`touch pwned`",
            "l1\nl2",
            "-rf",
            "*",
            "; touch pwned #",
        ];
        let y = serde_json::json!({
            "schema": "gate-contract/v1", "id": "g", "asks": "q?",
            "measure": [{"id": "s", "bin": "m", "args": hostile, "timeout_s": 1}],
            "extract": [{"id": "v", "from": "s", "source": "stdout", "as": "string"}],
            "predicate": {"id": "p", "left": "v", "op": "eq", "right": "$(touch pwned) x"},
            "unmeasured": [{"when": "step-timeout"}],
            "falsifier": {"target": "T", "patch": "x"}
        })
        .to_string();
        let body =
            "for a in \"$@\"; do printf '%s\\0' \"$a\" >>argv.out; done; echo '$(touch pwned) x'";
        let (o, c, d) = exec(&y, Some(body), &[]);
        assert_eq!(c, 0);
        assert_eq!(o, "GATE g PASS predicate=p left=%24%28touch%20pwned%29%20x op=eq right=%24%28touch%20pwned%29%20x\n");
        let got = std::fs::read(d.path().join("argv.out")).unwrap();
        let want: Vec<u8> = hostile
            .iter()
            .flat_map(|h| [h.as_bytes(), b"\0"].concat())
            .collect();
        assert_eq!(got, want);
        assert!(!d.path().join("pwned").exists());
    }

    #[test]
    fn params_flow_to_args_and_compare() {
        let y = sub(
            "params: []",
            "params: [{name: lim, type: integer}, {name: w, type: string}]",
        )
        .replace(r#"args: ["a"]"#, "args: [{param: w}]")
        .replace("right: 10", "right: {param: lim}");
        let (o, c, _d) = exec(&y, Some("echo $1"), &["7", "9"]);
        assert_eq!(
            (o.as_str(), c),
            ("GATE g FAIL predicate=p left=9 op=le right=7\n", 1)
        );
        let (o, c, _d) = exec(&y, Some("echo $1"), &["7"]);
        assert_eq!(
            (o.as_str(), c),
            ("GATE g UNMEASURED reason=step-cannot-start step=-\n", 2)
        );
        let (o, c, _d) = exec(&y, Some("echo $1"), &["x", "9"]);
        assert_eq!(
            (o.as_str(), c),
            ("GATE g UNMEASURED reason=extract-unreadable step=-\n", 2)
        );
    }

    #[test]
    fn exit_code_extract_and_second_step() {
        let y = sub("source: stdout", "source: exit_code").replace(
            "measure:\n",
            "measure:\n  - {id: z, bin: nope, args: [], timeout_s: 1}\n",
        );
        assert_eq!(
            verdict(&y, Some("echo 5")).0,
            "GATE g UNMEASURED reason=step-cannot-start step=z"
        );
        let y = y.replace("  - {id: z, bin: nope, args: [], timeout_s: 1}\n", "");
        assert_eq!(
            verdict(&y, Some("exit 0")).0,
            "GATE g PASS predicate=p left=0 op=le right=10"
        );
    }

    #[test]
    fn header_hash_and_determinism() {
        let a = gen(BASE);
        assert_eq!(a, gen(BASE));
        assert!(a.starts_with("#!/usr/bin/env bash\n# gate-contract-blake3: "));
        assert!(a.contains("\n# generator-schema: 1\n"));
        let hash = |s: &str| s.lines().nth(1).unwrap().to_string();
        assert_ne!(hash(&a), hash(&gen(&sub("right: 10", "right: 11"))));
        assert_eq!(hash(&a).len(), "# gate-contract-blake3: ".len() + 64);
    }

    #[test]
    fn invalid_contract_is_refused() {
        let mut c = parse(BASE).unwrap();
        c.predicate.left = "missing".into();
        assert!(matches!(
            generate(&c),
            Err(ContractError::UnresolvedRef { .. })
        ));
    }
}
