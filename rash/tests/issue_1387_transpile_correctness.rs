//! Integration tests for #1387:
//! 1. Tenth and later positional parameters emit `"${10}"`, not `"$10"`.
//! 2. Unsupported expressions (e.g. `d[i][j]`, `..`, `?`, `{ ... }` in value
//!    position) return an error naming the expression instead of `"unknown"`.
//! 3. Tests/comparisons in value position (`x > 0 && x < 100`, `x > 0`,
//!    `!(x > 0 && x < 100)`, `a > 0 || (b > 0 && c > 0)`, `b == true`) emit
//!    valid POSIX `sh` matching `rustc` output.

#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use bashrs::ast::restricted::{Function, Literal, Type};
use bashrs::ast::{Expr, RestrictedAst, Stmt};
use bashrs::corpus::registry::{CorpusFormat, CorpusRegistry};
use bashrs::ir::from_ast;
use bashrs::models::Config;
use std::process::Command;

/// Compile `rust_src` with `rustc`, run it, transpile with `bashrs::transpile`,
/// run the script under `dash`, and assert both exit 0 with identical stdout.
fn assert_dash_matches_rustc(name: &str, rust_src: &str, args: &[&str]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let rs_path = dir.path().join(format!("{name}.rs"));
    let bin_path = dir.path().join(format!("{name}_bin"));
    let sh_path = dir.path().join(format!("{name}.sh"));

    std::fs::write(&rs_path, rust_src).expect("write rs");

    let compile = Command::new("rustc")
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("invoke rustc");
    assert!(
        compile.status.success(),
        "rustc failed for {name}:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let rust_out = Command::new(&bin_path)
        .args(args)
        .output()
        .expect("run compiled rust binary");
    assert!(
        rust_out.status.success(),
        "rust binary failed for {name}:\n{}",
        String::from_utf8_lossy(&rust_out.stderr)
    );
    let rust_stdout = String::from_utf8_lossy(&rust_out.stdout).into_owned();

    let script = bashrs::transpile(rust_src, &Config::default())
        .unwrap_or_else(|e| panic!("transpile failed for {name}: {e}"));
    std::fs::write(&sh_path, &script).expect("write sh");

    let dash_out = Command::new("dash")
        .arg(&sh_path)
        .args(args)
        .output()
        .expect("run dash");
    assert!(
        dash_out.status.success(),
        "dash failed for {name} (status {:?}):\nstderr:\n{}\nscript:\n{}",
        dash_out.status.code(),
        String::from_utf8_lossy(&dash_out.stderr),
        script
    );
    assert!(
        dash_out.stderr.is_empty(),
        "dash wrote to stderr for {name}:\n{}\nscript:\n{}",
        String::from_utf8_lossy(&dash_out.stderr),
        script
    );
    let dash_stdout = String::from_utf8_lossy(&dash_out.stdout).into_owned();
    assert_eq!(
        dash_stdout, rust_stdout,
        "stdout mismatch for {name}\nscript:\n{script}"
    );
    script
}

#[test]
fn test_1387_tenth_and_later_function_params_match_rustc() {
    let rust_src = r#"
fn sparse_dot(
    i0: i64, v0: i64, i1: i64, v1: i64, i2: i64, v2: i64,
    j0: i64, w0: i64, j1: i64, w1: i64, j2: i64, w2: i64,
) -> i64 {
    let mut sum = 0;
    if i0 == j0 { sum = sum + v0 * w0; }
    if i0 == j1 { sum = sum + v0 * w1; }
    if i0 == j2 { sum = sum + v0 * w2; }
    if i1 == j0 { sum = sum + v1 * w0; }
    if i1 == j1 { sum = sum + v1 * w1; }
    if i1 == j2 { sum = sum + v1 * w2; }
    if i2 == j0 { sum = sum + v2 * w0; }
    if i2 == j1 { sum = sum + v2 * w1; }
    if i2 == j2 { sum = sum + v2 * w2; }
    sum
}

fn main() {
    println!("{}", sparse_dot(0, 1, 2, 3, 5, 7, 0, 2, 2, 4, 5, 6));
    println!("{}", sparse_dot(1, 10, 3, 20, 5, 30, 2, 10, 4, 20, 6, 30));
}
"#;
    let script = assert_dash_matches_rustc("sparse_dot", rust_src, &[]);
    assert!(
        script.contains("\"${10}\""),
        "expected \"${{10}}\":\n{script}"
    );
    assert!(
        script.contains("\"${11}\""),
        "expected \"${{11}}\":\n{script}"
    );
    assert!(
        script.contains("\"${12}\""),
        "expected \"${{12}}\":\n{script}"
    );
    assert!(
        !script.contains("\"$10\""),
        "must not emit \"$10\":\n{script}"
    );
}

#[test]
fn test_1387_arg_ten_and_twelve_use_braces_and_run_in_dash() {
    let rust_src = r#"
fn main() {
    let first = arg(1);
    let tenth = arg(10);
    let twelfth = arg(12);
    let joined = format!("v={}:{}0", arg(10), arg(1));
    println!("{} {} {} {}", first, tenth, twelfth, joined);
}
"#;
    let script = bashrs::transpile(rust_src, &Config::default()).expect("transpile arg(10)");
    assert!(script.contains("${10}"), "expected ${{10}}:\n{script}");
    assert!(script.contains("${12}"), "expected ${{12}}:\n{script}");
    assert!(script.contains("${1}0"), "expected ${{1}}0:\n{script}");
    assert!(
        !script.contains("\"$10\""),
        "must not emit \"$10\":\n{script}"
    );

    let dir = tempfile::tempdir().expect("tempdir");
    let sh_path = dir.path().join("arg10.sh");
    std::fs::write(&sh_path, &script).expect("write sh");
    let out = Command::new("dash")
        .arg(&sh_path)
        .args([
            "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9", "p10", "p11", "p12",
        ])
        .output()
        .expect("run dash");
    assert!(out.status.success(), "dash failed: {:?}", out.stderr);
    assert!(
        out.stderr.is_empty(),
        "dash stderr non-empty: {:?}",
        out.stderr
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "p1 p10 p12 v=p10:p10"
    );
}

#[test]
fn test_1387_unknown_expressions_refused_and_1d_index_matches_rustc() {
    // B-15284 (floyd-warshall with 2D indexing d[i][j]) must error, not emit "unknown".
    let floyd = r#"
fn floyd_3x3(d01: i64, d02: i64, d10: i64, d12: i64, d20: i64, d21: i64) -> i64 {
    let mut d = [[0, d01, d02], [d10, 0, d12], [d20, d21, 0]];
    let mut k = 0;
    while k < 3 {
        let mut i = 0;
        while i < 3 {
            let mut j = 0;
            while j < 3 {
                let via = d[i][k] + d[k][j];
                if via < d[i][j] {
                    d[i][j] = via;
                }
                j = j + 1;
            }
            i = i + 1;
        }
        k = k + 1;
    }
    d[0][1] * 10000 + d[0][2] * 100 + d[1][2]
}
fn main() {
    println!("{}", floyd_3x3(4, 99, 99, 3, 2, 99));
}
"#;
    let err = bashrs::transpile(floyd, &Config::default())
        .expect_err("2D indexing d[i][j] must be refused")
        .to_string();
    assert!(
        err.to_lowercase().contains("index"),
        "error should name index expression, got: {err}"
    );
    assert!(
        !err.contains("unknown"),
        "error should not say unknown: {err}"
    );

    // AST-level unsupported value expressions: Try, Block (nested), Range.
    for (label, expr, expected_word) in [
        (
            "try",
            Expr::Try {
                expr: Box::new(Expr::Variable("x".into())),
            },
            "try",
        ),
        (
            "range",
            Expr::Range {
                start: Box::new(Expr::Literal(Literal::U32(0))),
                end: Box::new(Expr::Literal(Literal::U32(5))),
                inclusive: false,
            },
            "range",
        ),
        (
            "nested_block",
            Expr::FunctionCall {
                name: "echo".into(),
                args: vec![Expr::Block(vec![Stmt::Expr(Expr::Literal(Literal::U32(
                    1,
                )))])],
            },
            "block",
        ),
    ] {
        let ast = RestrictedAst {
            functions: vec![Function {
                name: "main".into(),
                params: vec![],
                return_type: Type::Void,
                body: vec![Stmt::Let {
                    name: "v".into(),
                    value: expr,
                    declaration: true,
                }],
            }],
            entry_point: "main".into(),
        };
        let msg = from_ast(&ast)
            .expect_err(&format!("{label} in value position must error"))
            .to_string();
        assert!(
            msg.to_lowercase().contains(expected_word),
            "{label}: expected `{expected_word}` in error, got: {msg}"
        );
    }

    // 1D array indexing still transpiles and matches rustc output.
    let one_d = r#"
fn main() {
    let arr = [10, 20, 30];
    let i = 1;
    let v = arr[i] + arr[2];
    println!("{}", v);
}
"#;
    assert_dash_matches_rustc("one_d_index", one_d, &[]);
}

#[test]
fn test_1387_test_as_value_and_bool_eq_match_rustc() {
    let rust_src = r#"
fn validate(x: i32) -> bool {
    x > 0 && x < 100
}

fn is_pos(x: i32) -> bool {
    x > 0
}

fn outside(x: i32) -> bool {
    !(x > 0 && x < 100)
}

fn precedence_or_and(a: i32, b: i32, c: i32) -> bool {
    a > 0 || (b > 0 && c > 0)
}

fn precedence_nested_or_and_or(a: i32, b: i32, c: i32, d: i32) -> bool {
    a > 0 || (b > 0 && c > 0 || d > 0)
}

fn double_not(x: i32) -> bool {
    !!(x > 0)
}

fn valid_len(n: i32) -> bool {
    n > 0 && n < 256
}

fn valid_range(n: i32) -> bool {
    n >= 1 && n <= 65535
}

fn valid_all(n: i32) -> bool {
    valid_len(n) && valid_range(n)
}

fn negate(b: bool) -> bool {
    !b
}

fn main() {
    println!("{}", validate(-1));
    println!("{}", validate(0));
    println!("{}", validate(42));
    println!("{}", validate(100));
    println!("{}", is_pos(-5));
    println!("{}", is_pos(5));
    println!("{}", outside(42));
    println!("{}", outside(150));
    println!("{}", precedence_or_and(1, 0, 0));
    println!("{}", precedence_or_and(0, 1, 1));
    println!("{}", precedence_or_and(0, 1, 0));
    println!("{}", precedence_nested_or_and_or(1, 0, 0, 0));
    println!("{}", precedence_nested_or_and_or(0, 1, 0, 0));
    println!("{}", double_not(5));
    println!("{}", double_not(-5));
    println!("{}", (5 > 0) == (3 > 0));
    println!("{}", (5 > 0) == (-3 > 0));
    println!("{}", (5 > 0) != (-3 > 0));

    let ok = validate(42);
    if ok == true {
        println!("ok_true");
    }
    if ok {
        println!("if_ok_true");
    }
    let bad = validate(0);
    if bad == false {
        println!("bad_false");
    }
    if bad {
        println!("WRONG_if_bad");
    } else {
        println!("if_bad_else");
    }
    if validate(0) {
        println!("WRONG_if_validate0");
    } else {
        println!("if_validate0_else");
    }
    if validate(42) {
        println!("if_validate42_then");
    }

    println!("{}", valid_all(100));
    println!("{}", valid_all(0));
    println!("{}", valid_all(300));

    let b = 5 > 0;
    let c = -1 > 0;
    println!("{}", b && 3 > 0);
    println!("{}", c && 3 > 0);
    println!("{}", !b);
    println!("{}", !c);
    println!("{}", b == c);
    println!("{}", negate(b));
    println!("{}", negate(c));

    let mut w = 0;
    while !(w > 1 && w < 5) {
        w = w + 1;
        if w > 3 {
            break;
        }
    }
    println!("w={}", w);

    let s = String::from("hello");
    println!("{}", s);
}
"#;
    let script = assert_dash_matches_rustc("test_as_value", rust_src, &[]);
    assert!(
        !script.contains("$((["),
        "must not put `[ ... ]` inside `$((...))`:\n{script}"
    );
    assert!(
        !script.contains("-eq true") && !script.contains("-eq false"),
        "must not compare bools with -eq:\n{script}"
    );
}

#[test]
fn test_1387_bool_conditions_guards_shadowing_and_scoping_match_rustc() {
    let rust_src = r#"
fn validate(x: i32) -> bool {
    x > 0
}

fn check_match_in_fn(ok: bool, n: i32) -> i32 {
    match n {
        1 if ok => 10,
        2 if validate(0) => 20,
        3 if validate(5) => 30,
        _ => 40,
    }
}

fn count_true_in_fn() -> i32 {
    let mut n = 0;
    for b in [false, true, false] {
        if b {
            n = n + 1;
        }
    }
    n
}

fn block_shadow_in_fn(x: bool) -> i32 {
    let y = {
        let x = [10, 20];
        x[0]
    };
    if x {
        return y + 100;
    }
    y
}

fn main() {
    // Multi-statement let-if and match guards with bool variable and -> bool function
    let ok = validate(0);
    let r = if ok {
        let a = 1;
        a + 1
    } else {
        99
    };
    println!("let_if={}", r);

    match 1 {
        1 if ok => println!("WRONG_GUARD"),
        _ => {}
    }
    match 2 {
        2 if validate(0) => println!("WRONG_FN"),
        _ => {}
    }
    match 3 {
        3 if !ok => println!("match_guard=ok"),
        _ => println!("WRONG_FALLBACK"),
    }

    let lm1 = match 1 {
        1 if validate(5) => 11,
        _ => 44,
    };
    let lm2 = match 2 {
        2 if !ok => 22,
        _ => 55,
    };
    println!("let_match={},{}", lm1, lm2);
    println!("fn_match={}", check_match_in_fn(ok, 3));

    // Self-shadowing in if-expr and array, plus nested if-expr and block bools
    let x = 5 < 0;
    let x = if x { 1 } else { 2 };
    println!("self_if={}", x);

    let y = 5 < 0;
    let y = [!y, false];
    println!("self_arr={}", y[0]);

    let nested = if 1 < 0 {
        if 2 > 0 { true } else { false }
    } else if 3 < 0 {
        true
    } else {
        false
    };
    if nested {
        println!("WRONG_NESTED");
    } else {
        println!("nested_if=ok");
    }

    let mb = match 2 {
        1 => true,
        _ => false,
    };
    if mb {
        println!("WRONG_MATCH_BOOL");
    } else {
        let neg_mb = !mb;
        println!("match_bool={}", neg_mb);
    }

    let block_b = if 1 > 0 {
        let tmp = 5 < 0;
        tmp
    } else {
        true
    };
    if block_b {
        println!("WRONG_BLOCK_BOOL");
    } else {
        let neg_block = !block_b;
        println!("block_bool={}", neg_block);
    }

    // Untaken branch shadowing must not clobber outer bool tracking
    let z = 5 < 0;
    if 1 == 2 {
        let z = 42;
        println!("unreachable={}", z);
    } else {
        if z {
            println!("WRONG_ELSE");
        } else {
            println!("branch_else=ok");
        }
    }
    if z {
        println!("WRONG_AFTER");
    } else {
        let neg_z = !z;
        println!("branch_after={}", neg_z);
    }

    // Loop shadowing outer int with bool must track bool inside loop and restore after
    let b = 10;
    let mut i = 0;
    while i < 1 {
        let b = 5 < 0;
        if b {
            println!("WRONG_LOOP");
        } else {
            println!("loop_shadow=ok");
        }
        i = i + 1;
    }
    println!("outer_val={}", b);

    // Bool array iteration (literal, named array, and inside helper function)
    for elem in [false, true] {
        let inv = !elem;
        if elem {
            println!("for_lit=T,{}", inv);
        } else {
            println!("for_lit=F,{}", inv);
        }
    }
    let flags = [false, true];
    for elem in flags {
        if elem {
            println!("for_arr=T");
        } else {
            println!("for_arr=F");
        }
    }
    println!("for_fn={}", count_true_in_fn());

    // Bool array static and dynamic indexing
    let idx = 0;
    if flags[0] {
        println!("WRONG_STATIC_IDX");
    }
    if flags[idx] {
        println!("WRONG_DYN_IDX");
    }
    let first_flag = flags[0];
    if first_flag {
        println!("WRONG_FIRST_FLAG");
    } else {
        let inv_first = !first_flag;
        println!("idx_flag={}", inv_first);
    }

    // Mutable reassignment preserves bool tracking
    let mut mut_ok = true;
    mut_ok = flags[0];
    if mut_ok {
        println!("WRONG_REASSIGN");
    } else {
        let inv_ok = !mut_ok;
        println!("reassign_bool={}", inv_ok);
    }

    // while false must never execute
    let mut never = 0;
    while false {
        never = 1;
        break;
    }
    println!("while_false={}", never);

    // Multi-statement let-block shadowing must not clobber outer bool array or bool var
    let block_arr_res = {
        let flags = 42;
        flags + 1
    };
    if flags[0] {
        println!("WRONG_BLOCK_ARR_STATIC");
    }
    if flags[idx] {
        println!("WRONG_BLOCK_ARR_DYN");
    }
    let inv_after_block = !flags[0];
    println!("block_arr={},{}", block_arr_res, inv_after_block);

    let bx = false;
    let block_var_res = {
        let bx = [10, 20];
        bx[0]
    };
    if bx {
        println!("WRONG_BLOCK_VAR");
    }
    let inv_bx = !bx;
    println!("block_var={},{}", block_var_res, inv_bx);
    println!("block_fn={}", block_shadow_in_fn(false));
}
"#;
    assert_dash_matches_rustc("bool_guards_shadowing_scoping", rust_src, &[]);
}

#[test]
fn test_1387_std_process_exit_status_codes() {
    for code in [0i32, 7] {
        let rust_src = format!("fn main() {{ std::process::exit({code}); }}");
        let script =
            bashrs::transpile(&rust_src, &Config::default()).expect("transpile std::process::exit");
        let dir = tempfile::tempdir().expect("tempdir");
        let sh_path = dir.path().join("exit_test.sh");
        std::fs::write(&sh_path, &script).expect("write sh");
        let out = Command::new("dash")
            .arg(&sh_path)
            .output()
            .expect("run dash");
        assert_eq!(
            out.status.code(),
            Some(code),
            "expected exit code {code}, got {:?}\nstderr: {}\nscript:\n{script}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty(), "stderr non-empty: {:?}", out.stderr);
    }
}

#[test]
fn test_1387_no_corpus_script_contains_spurious_unknown() {
    let registry = CorpusRegistry::load_full();
    let config = Config::default();
    let mut checked = 0usize;
    let mut bad = Vec::new();
    for entry in &registry.entries {
        if entry.format != CorpusFormat::Bash {
            continue;
        }
        if entry.input.contains("unknown") {
            continue;
        }
        checked += 1;
        if let Ok(script) = bashrs::transpile(&entry.input, &config) {
            if script.contains("unknown") {
                bad.push(entry.id.clone());
            }
        }
    }
    assert!(
        checked > 10_000,
        "anti-vacuity: expected >10,000 Bash corpus entries checked, got {checked}"
    );
    assert!(
        bad.is_empty(),
        "corpus scripts emitted spurious `unknown`: {:?}",
        &bad[..bad.len().min(20)]
    );
}

/// The caller tests `[ "$(build)" = true ]`, and `$(build)` holds all that `build` prints. A bool
/// function that also prints would make that condition false for ever, without a word.
#[test]
fn test_1387_bool_function_that_prints_is_refused() {
    for (label, helpers) in [
        ("direct", "fn build() -> bool { println!(\"building\"); true }"),
        (
            "in a branch",
            "fn build() -> bool { let n = 1; if n > 0 { println!(\"building\"); } true }",
        ),
        (
            "in a loop",
            "fn build() -> bool { for i in 0..2 { println!(\"{}\", i); } true }",
        ),
        (
            "through a function that prints",
            "fn log(m: &str) { println!(\"{}\", m); } fn build() -> bool { log(\"building\"); true }",
        ),
        (
            "through a function whose value is dropped",
            "fn count() -> i32 { 3 } fn build() -> bool { count(); true }",
        ),
    ] {
        let src = format!("{helpers} fn main() {{ if build() {{ println!(\"deploy\"); }} }}");
        let err = bashrs::transpile(&src, &Config::default())
            .expect_err(label)
            .to_string();
        assert!(
            err.contains("`build`") && err.contains("stdout"),
            "{label}: the error must name the function and the reason, got: {err}"
        );
    }
}

/// The neighbours of the refused form still work: output to stderr, and a call as the value.
#[test]
fn test_1387_bool_function_that_does_not_print_to_stdout_matches_rustc() {
    let rust_src = r#"
fn inner(n: i32) -> bool { n > 2 }
fn outer(n: i32) -> bool { inner(n) }
fn show(n: i32) { println!("show {}", n); }
fn main() {
    if outer(3) { show(3); }
    if outer(1) { show(1); } else { println!("no"); }
}
"#;
    assert_dash_matches_rustc("quiet_bool", rust_src, &[]);

    let to_stderr = "fn build() -> bool { eprintln!(\"building\"); true } \
                     fn main() { if build() { println!(\"deploy\"); } }";
    let script = bashrs::transpile(to_stderr, &Config::default()).expect("stderr is not the value");
    assert!(script.contains("= true ]"), "got:\n{script}");
}
