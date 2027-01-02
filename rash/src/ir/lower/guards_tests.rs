#![allow(clippy::unwrap_used)]

use crate::corpus::{registry::corpus_entries, CorpusRunner};
use crate::models::Config;
use std::process::Command;

fn run_in_shell(shell: &str, script: &str) -> (i32, String, String) {
    let output = Command::new(shell)
        .args(["-c", script])
        .output()
        .unwrap_or_else(|e| panic!("failed to run {shell}: {e}"));
    (
        output.status.code().unwrap_or(128),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn transpile(source: &str) -> String {
    crate::transpile(source, &Config::default())
        .unwrap_or_else(|e| panic!("transpile failed: {e}\nsource:\n{source}"))
}

#[test]
fn test_1509_div_by_zero_dynamic_exits_101_cleanly() {
    let src = r#"
fn main() {
    let a = 10;
    let b = 0;
    let c = a / b;
    println!("{}", c);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} should exit 101:\n{script}");
        assert_eq!(stdout, "", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
}

#[test]
fn test_1509_mod_by_zero_dynamic_exits_101_cleanly() {
    let src = r#"
fn main() {
    let a = 10;
    let b = 0;
    let c = a % b;
    println!("{}", c);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} should exit 101:\n{script}");
        assert_eq!(stdout, "", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
}

#[test]
fn test_1509_literal_div_by_zero_exits_101_cleanly() {
    let src = r#"
fn main() {
    let a = 10;
    let c = a / 0;
    println!("{}", c);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} should exit 101:\n{script}");
        assert_eq!(stdout, "", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
}

#[test]
fn test_1509_nonzero_literal_divisor_emits_no_guard() {
    let src = r#"
fn hash_key(key: u32) -> u32 {
    return (key * 2654435761) % 1000;
}
fn main() {
    println!("{} {}", hash_key(1), hash_key(2));
}
"#;
    let script = transpile(src);
    assert!(
        !script.contains("exit 101"),
        "nonzero literal divisor should not emit panic guard:\n{script}"
    );
    assert!(
        script.contains("rash_println \"$(hash_key 1) $(hash_key 2)\""),
        "non-fallible call should stay inline:\n{script}"
    );
}

#[test]
fn test_1509_fallible_nested_calls_propagate_101_in_sh_and_bash() {
    let src = r#"
fn inner(x: i32, y: i32) -> i32 {
    x / y
}
fn outer(x: i32, y: i32) -> i32 {
    inner(x, y) + 1
}
fn main() {
    println!("{}", outer(10, 0));
    println!("should not reach");
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} must propagate nested 101:\n{script}");
        assert_eq!(stdout, "", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
}

#[test]
fn test_1509_corpus_b15736_and_b15747_behave_like_rust() {
    let runner = CorpusRunner::new(Config::default());
    for id in ["B-15736", "B-15747"] {
        let entry = &corpus_entries()
            .iter()
            .find(|s| s.entry.id == id)
            .unwrap_or_else(|| panic!("missing corpus entry {id}"))
            .entry;
        let script = transpile(&entry.input);
        assert!(
            runner.behaves(entry, &script),
            "{id} should now pass B3 behavioral check:\n{script}"
        );
        assert!(
            runner.check_lint(&script, entry.format),
            "{id} should pass bashrs lint:\n{script}"
        );
    }
}

#[test]
fn test_1509_array_read_oob_exits_101_cleanly() {
    let cases = [
        // Literal out of range
        r#"fn main() { let arr = [10, 20, 30]; println!("{}", arr[5]); }"#,
        // Dynamic negative index
        r#"fn main() { let arr = [10, 20, 30]; let i = 0 - 1; println!("{}", arr[i]); }"#,
        // Dynamic index == len
        r#"fn main() { let arr = [10, 20, 30]; let i = 3; println!("{}", arr[i]); }"#,
    ];
    for src in cases {
        let script = transpile(src);
        for shell in ["sh", "bash"] {
            let (code, stdout, stderr) = run_in_shell(shell, &script);
            assert_eq!(code, 101, "{shell} OOB read must exit 101:\n{script}");
            assert_eq!(stdout, "", "{shell} stdout");
            assert_eq!(stderr, "", "{shell} stderr");
        }
    }
}

#[test]
fn test_1509_array_write_oob_exits_101_cleanly() {
    let cases = [
        r#"fn main() { let mut arr = [10, 20, 30]; let i = 0 - 1; arr[i] = 99; println!("{}", arr[0]); }"#,
        r#"fn main() { let mut arr = [10, 20, 30]; let i = 3; arr[i] = 99; println!("{}", arr[0]); }"#,
    ];
    for src in cases {
        let script = transpile(src);
        for shell in ["sh", "bash"] {
            let (code, stdout, stderr) = run_in_shell(shell, &script);
            assert_eq!(code, 101, "{shell} OOB write must exit 101:\n{script}");
            assert_eq!(stdout, "", "{shell} stdout");
            assert_eq!(stderr, "", "{shell} stderr");
        }
    }
}

#[test]
fn test_1509_valid_div_and_array_ops_succeed_and_pass_lint() {
    let src = r#"
fn safe_div(a: i32, b: i32) -> i32 {
    a / b
}
fn main() {
    let mut arr = [10, 20, 30];
    let i = 1;
    arr[i] = safe_div(84, 2);
    println!("{} {}", arr[0], arr[i]);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} valid script failed:\n{script}\nstderr: {stderr}"
        );
        assert_eq!(stdout, "10 42\n", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
    let runner = CorpusRunner::new(Config::default());
    assert!(
        runner.check_lint(&script, crate::corpus::CorpusFormat::Bash),
        "generated script should pass bashrs lint:\n{script}"
    );
}

#[test]
fn test_1509_short_circuit_and_or_do_not_falsely_panic() {
    let src = r#"
fn main() {
    let a = 10;
    let b = 0;
    if b != 0 && a / b > 1 {
        println!("bad1");
    } else {
        println!("ok1");
    }
    let arr = [10, 20, 30];
    let i = 3;
    if i < 3 && arr[i] > 0 {
        println!("bad2");
    } else {
        println!("ok2");
    }
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} short-circuit must not panic:\n{script}\nstderr: {stderr}"
        );
        assert_eq!(stdout, "ok1\nok2\n", "{shell} stdout");
        assert_eq!(stderr, "", "{shell} stderr");
    }
}

#[test]
fn test_1509_array_shadowing_is_flow_and_scope_sensitive() {
    // Sequential shadow shorter: earlier read at index 3 must NOT falsely panic.
    let shorter = r#"
fn main() {
    let a = [10, 20, 30, 40];
    let x = a[3];
    let a = [1, 2];
    println!("{} {}", x, a[1]);
}
"#;
    let script = transpile(shorter);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} shorter shadow failed:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "40 2\n");
        assert_eq!(stderr, "");
    }

    // Sequential shadow longer: earlier OOB read at index 3 MUST panic with 101.
    let longer = r#"
fn main() {
    let a = [1, 2];
    let x = a[3];
    let a = [1, 2, 3, 4, 5];
    println!("{} {}", x, a[3]);
}
"#;
    let script = transpile(longer);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} longer shadow OOB must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }

    // Inner-scope shadow must not clobber outer array length.
    let inner_scope = r#"
fn main() {
    let a = [10, 20, 30, 40];
    if true {
        let a = [99];
        println!("{}", a[0]);
    }
    println!("{}", a[3]);
}
"#;
    let script = transpile(inner_scope);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 0, "{shell} inner scope failed:\n{script}\n{stderr}");
        assert_eq!(stdout, "99\n40\n");
        assert_eq!(stderr, "");
    }

    // Disjoint-branch shadowing must keep each branch's length.
    let disjoint = r#"
fn main() {
    let c = true;
    let v = if c {
        let a = [1, 2, 3];
        a[2]
    } else {
        let a = [7];
        a[0]
    };
    println!("{}", v);
}
"#;
    let script = transpile(disjoint);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} disjoint branches failed:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "3\n");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_else_if_skipped_condition_does_not_panic() {
    let safe = r#"
fn main() {
    let a = 10;
    let b = 0;
    let x = if b == 0 {
        0
    } else if a / b > 1 {
        1
    } else {
        2
    };
    println!("{}", x);
}
"#;
    let script = transpile(safe);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 0, "{shell} else-if safe failed:\n{script}\n{stderr}");
        assert_eq!(stdout, "0\n");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_else_if_taken_condition_panics() {
    let panicking = r#"
fn main() {
    let a = 10;
    let b = 0;
    let x = if b != 0 {
        0
    } else if a / b > 1 {
        1
    } else {
        2
    };
    println!("{}", x);
}
"#;
    let script = transpile(panicking);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} else-if taken panic must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_while_condition_guards_and_fallible_calls() {
    let div_while = r#"
fn main() {
    let mut x = 2;
    while 10 / x > 0 {
        x = x - 1;
    }
    println!("done");
}
"#;
    let script = transpile(div_while);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} while div-by-zero must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }

    let call_while = r#"
fn step(x: i32) -> i32 {
    10 / x
}
fn main() {
    let mut x = 2;
    while step(x) > 0 {
        x = x - 1;
    }
    println!("done");
}
"#;
    let script = transpile(call_while);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} while fallible call must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_short_circuit_rhs_panics_when_evaluated() {
    let cases = [
        r#"fn main() { let a = 10; let b = 0; if b == 0 && a / b > 0 { println!("bad"); } }"#,
        r#"fn main() { let a = 10; if false || a / 0 > 0 { println!("bad"); } }"#,
        r#"fn f(x: i32) -> i32 { 10 / x } fn main() { if true && f(0) > 0 { println!("bad"); } }"#,
        r#"fn main() { let arr = [1, 2]; let i = 2; if true && arr[i] > 0 { println!("bad"); } }"#,
    ];
    for src in cases {
        let script = transpile(src);
        for shell in ["sh", "bash"] {
            let (code, stdout, stderr) = run_in_shell(shell, &script);
            assert_eq!(code, 101, "{shell} evaluated RHS must exit 101:\n{script}");
            assert_eq!(stdout, "");
            assert_eq!(stderr, "");
        }
    }
}

#[test]
fn test_1509_method_call_arg_guarded_and_propagated() {
    use crate::ast::restricted::{BinaryOp, Function, Literal, Type};
    use crate::ast::{Expr, RestrictedAst, Stmt};

    // End-to-end receiver test with supported `.to_string()`.
    let src = r#"
fn f(x: i32) -> i32 {
    10 / x
}
fn main() {
    let r = f(0).to_string();
    println!("{}", r);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} method receiver fallible call must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }

    // Direct AST test verifying MethodCall arguments are both guarded and fallible-hoisted.
    let mut ast = RestrictedAst {
        entry_point: "main".to_string(),
        functions: vec![
            Function {
                name: "f".to_string(),
                params: vec![],
                return_type: Type::U32,
                body: vec![Stmt::Expr(Expr::Binary {
                    op: BinaryOp::Div,
                    left: Box::new(Expr::Literal(Literal::U32(10))),
                    right: Box::new(Expr::Literal(Literal::U32(0))),
                })],
            },
            Function {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Void,
                body: vec![Stmt::Expr(Expr::MethodCall {
                    receiver: Box::new(Expr::Literal(Literal::Str("x".to_string()))),
                    method: "custom".to_string(),
                    args: vec![
                        Expr::Binary {
                            op: BinaryOp::Div,
                            left: Box::new(Expr::Literal(Literal::U32(10))),
                            right: Box::new(Expr::Variable("b".to_string())),
                        },
                        Expr::FunctionCall {
                            name: "f".to_string(),
                            args: vec![],
                        },
                    ],
                })],
            },
        ],
    };
    let mut next = 0;
    super::rewrite(&mut ast, &mut next);
    let main_body = &ast.functions[1].body;
    assert!(
        main_body.len() >= 3,
        "expected divisor guard + hoisted __checked_call before MethodCall, got {main_body:?}"
    );
    let has_checked_call = main_body.iter().any(|stmt| {
        matches!(
            stmt,
            Stmt::Let {
                value: Expr::FunctionCall { name, .. },
                ..
            } if name == super::CHECKED_CALL
        )
    });
    assert!(
        has_checked_call,
        "MethodCall arg fallible call must be hoisted into __checked_call: {main_body:?}"
    );
}

#[test]
fn test_1509_empty_array_oob_read_clean() {
    let src = r#"
fn main() {
    let arr = [];
    println!("{}", arr[0]);
}
"#;
    let script = transpile(src);
    assert!(
        !script.contains("arr_0"),
        "dead code must not reference arr_0:\n{script}"
    );
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} empty array OOB must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_side_effect_order_preserved_before_panic() {
    let src = r#"
fn announce() -> i32 {
    eprintln!("before_panic");
    1
}
fn main() {
    let a = 10;
    let b = 0;
    let r = announce() + (a / b);
    println!("{}", r);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} must exit 101:\n{script}");
        assert_eq!(stdout, "");
        assert_eq!(
            stderr, "before_panic\n",
            "{shell} side effect must run before panic:\n{script}"
        );
    }
}

#[test]
fn test_1509_blocks_and_if_expr_hoisted_into_prefix_are_guarded() {
    use crate::ast::restricted::{BinaryOp, Function, Literal, Type};
    use crate::ast::{Expr, RestrictedAst, Stmt};

    // Divisor contains `__if_expr(c, 10 / b, 1)` moved into `_div_N` prefix,
    // and Pass 2 fallible call arg contains `__if_expr(c, g(), 1)` moved into `_call_N` prefix.
    let mut ast = RestrictedAst {
        entry_point: "main".to_string(),
        functions: vec![
            Function {
                name: "g".to_string(),
                params: vec![],
                return_type: Type::U32,
                body: vec![Stmt::Expr(Expr::Binary {
                    op: BinaryOp::Div,
                    left: Box::new(Expr::Literal(Literal::U32(1))),
                    right: Box::new(Expr::Literal(Literal::U32(0))),
                })],
            },
            Function {
                name: "f".to_string(),
                params: vec![],
                return_type: Type::U32,
                body: vec![Stmt::Expr(Expr::Binary {
                    op: BinaryOp::Div,
                    left: Box::new(Expr::Literal(Literal::U32(10))),
                    right: Box::new(Expr::Variable("b".to_string())),
                })],
            },
            Function {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Void,
                body: vec![
                    // Divisor with `__if_expr` containing `10 / b`
                    Stmt::Let {
                        name: "r".to_string(),
                        value: Expr::Binary {
                            op: BinaryOp::Div,
                            left: Box::new(Expr::Literal(Literal::U32(10))),
                            right: Box::new(Expr::FunctionCall {
                                name: "__if_expr".to_string(),
                                args: vec![
                                    Expr::Variable("c".to_string()),
                                    Expr::Binary {
                                        op: BinaryOp::Div,
                                        left: Box::new(Expr::Literal(Literal::U32(10))),
                                        right: Box::new(Expr::Variable("b".to_string())),
                                    },
                                    Expr::Literal(Literal::U32(1)),
                                ],
                            }),
                        },
                        declaration: true,
                    },
                    // Fallible call `f` whose argument contains `__if_expr(c, g(), 1)`
                    Stmt::Expr(Expr::FunctionCall {
                        name: "println".to_string(),
                        args: vec![Expr::FunctionCall {
                            name: "f".to_string(),
                            args: vec![Expr::FunctionCall {
                                name: "__if_expr".to_string(),
                                args: vec![
                                    Expr::Variable("c".to_string()),
                                    Expr::FunctionCall {
                                        name: "g".to_string(),
                                        args: vec![],
                                    },
                                    Expr::Literal(Literal::U32(1)),
                                ],
                            }],
                        }],
                    }),
                ],
            },
        ],
    };

    let mut next = 0;
    super::rewrite(&mut ast, &mut next);
    let debug = format!("{:?}", ast.functions[2].body);
    // Inside the `_div_N` binding's `__if_expr` arm, `b == 0 -> exit(101)` must be present.
    assert!(
        debug.contains("U32(101)"),
        "expected inner arm guard inside hoisted _div_N: {debug}"
    );
    // Both `f` and inner `g` must be wrapped in `__checked_call`.
    let checked_count = debug.matches(super::CHECKED_CALL).count();
    assert!(
        checked_count >= 2,
        "expected >= 2 __checked_call wrappers (for both f and inner g), got {checked_count}: {debug}"
    );
}

#[test]
fn test_1509_while_block_condition_and_unwrap_or_else_lazy_guard() {
    use crate::ast::restricted::{BinaryOp, Function, Literal, Type};
    use crate::ast::{Expr, RestrictedAst, Stmt};

    // `while { let a = [1, 2]; a[5] > 0 } {}` + `x.unwrap_or_else(10 / b)`
    let mut ast = RestrictedAst {
        entry_point: "main".to_string(),
        functions: vec![Function {
            name: "main".to_string(),
            params: vec![],
            return_type: Type::Void,
            body: vec![
                Stmt::While {
                    condition: Expr::Block(vec![
                        Stmt::Let {
                            name: "a".to_string(),
                            value: Expr::Array(vec![
                                Expr::Literal(Literal::U32(1)),
                                Expr::Literal(Literal::U32(2)),
                            ]),
                            declaration: true,
                        },
                        Stmt::Expr(Expr::Binary {
                            op: BinaryOp::Gt,
                            left: Box::new(Expr::Index {
                                object: Box::new(Expr::Variable("a".to_string())),
                                index: Box::new(Expr::Literal(Literal::U32(5))),
                            }),
                            right: Box::new(Expr::Literal(Literal::U32(0))),
                        }),
                    ]),
                    body: vec![],
                    max_iterations: None,
                },
                Stmt::Expr(Expr::MethodCall {
                    receiver: Box::new(Expr::Variable("opt".to_string())),
                    method: "unwrap_or_else".to_string(),
                    args: vec![Expr::Binary {
                        op: BinaryOp::Div,
                        left: Box::new(Expr::Literal(Literal::U32(10))),
                        right: Box::new(Expr::Variable("b".to_string())),
                    }],
                }),
            ],
        }],
    };

    let mut next = 0;
    super::rewrite(&mut ast, &mut next);
    let main_body = &ast.functions[0].body;
    // `while` block condition must contain `exit(101)` for `a[5]`.
    let while_dbg = format!("{:?}", main_body[0]);
    assert!(
        while_dbg.contains("U32(101)"),
        "while block condition must guard OOB a[5]: {while_dbg}"
    );
    // `unwrap_or_else` must NOT hoist guard before the MethodCall (still len == 2 statements),
    // and its arg must be wrapped lazily in an `Expr::Block` containing the `exit(101)` guard.
    assert_eq!(
        main_body.len(),
        2,
        "unwrap_or_else must not eagerly hoist fallback guard into outer prefix: {main_body:?}"
    );
    let method_dbg = format!("{:?}", main_body[1]);
    assert!(
        method_dbg.contains("Block(") && method_dbg.contains("U32(101)"),
        "unwrap_or_else fallback arg must be lazily guarded in a Block: {method_dbg}"
    );
}

#[test]
fn test_1509_fallible_bool_fn_returning_false_exits_zero() {
    let src = r#"
fn check(x: i32) -> bool {
    10 / x > 5
}
fn main() {
    let ok = check(10);
    println!("{}", ok);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} fallible bool fn returning false must exit 0:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "false\n");
        assert_eq!(stderr, "");
    }

    let panicking = r#"
fn check(x: i32) -> bool {
    10 / x > 5
}
fn main() {
    let ok = check(0);
    println!("{}", ok);
}
"#;
    let script = transpile(panicking);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} check(0) must exit 101:\n{script}");
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_empty_array_dynamic_index_clean() {
    let src = r#"
fn main() {
    let arr = [];
    let i = 0;
    println!("{}", arr[i]);
}
"#;
    let script = transpile(src);
    assert!(
        !script.contains("arr_"),
        "empty array dynamic index dead code must not reference arr_*: {script}"
    );
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} empty array dynamic OOB must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_short_circuit_rhs_block_local_and_shadowed_arrays() {
    use crate::ast::restricted::{BinaryOp, Function, Literal, Type};
    use crate::ast::{Expr, RestrictedAst, Stmt};

    // Direct AST pass test: `&&` RHS contains an `Expr::Block` declaring a local array or
    // shadowing an outer longer array, plus a fallible call in an `Expr::Block` on RHS.
    let mut ast = RestrictedAst {
        entry_point: "main".to_string(),
        functions: vec![
            Function {
                name: "boom".to_string(),
                params: vec![],
                return_type: Type::U32,
                body: vec![Stmt::Expr(Expr::Binary {
                    op: BinaryOp::Div,
                    left: Box::new(Expr::Literal(Literal::U32(10))),
                    right: Box::new(Expr::Literal(Literal::U32(0))),
                })],
            },
            Function {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Void,
                body: vec![
                    // Outer array of length 5
                    Stmt::Let {
                        name: "a".to_string(),
                        value: Expr::Array(vec![
                            Expr::Literal(Literal::U32(1)),
                            Expr::Literal(Literal::U32(2)),
                            Expr::Literal(Literal::U32(3)),
                            Expr::Literal(Literal::U32(4)),
                            Expr::Literal(Literal::U32(5)),
                        ]),
                        declaration: true,
                    },
                    // Case 1: local array `b` in `&&` RHS block with OOB `b[5]`
                    Stmt::Expr(Expr::Binary {
                        op: BinaryOp::And,
                        left: Box::new(Expr::Literal(Literal::Bool(true))),
                        right: Box::new(Expr::Block(vec![
                            Stmt::Let {
                                name: "b".to_string(),
                                value: Expr::Array(vec![
                                    Expr::Literal(Literal::U32(1)),
                                    Expr::Literal(Literal::U32(2)),
                                ]),
                                declaration: true,
                            },
                            Stmt::Expr(Expr::Index {
                                object: Box::new(Expr::Variable("b".to_string())),
                                index: Box::new(Expr::Literal(Literal::U32(5))),
                            }),
                        ])),
                    }),
                    // Case 2: shadowed shorter array `a` in `&&` RHS block with OOB `a[3]`
                    // (outer `a` has len 5, so outer `expr_needs_guard` sees 3 < 5)
                    Stmt::Expr(Expr::Binary {
                        op: BinaryOp::And,
                        left: Box::new(Expr::Literal(Literal::Bool(true))),
                        right: Box::new(Expr::Block(vec![
                            Stmt::Let {
                                name: "a".to_string(),
                                value: Expr::Array(vec![Expr::Literal(Literal::U32(1))]),
                                declaration: true,
                            },
                            Stmt::Expr(Expr::Index {
                                object: Box::new(Expr::Variable("a".to_string())),
                                index: Box::new(Expr::Literal(Literal::U32(3))),
                            }),
                        ])),
                    }),
                    // Case 3: fallible call inside `&&` RHS block
                    Stmt::Expr(Expr::Binary {
                        op: BinaryOp::And,
                        left: Box::new(Expr::Literal(Literal::Bool(true))),
                        right: Box::new(Expr::Block(vec![Stmt::Expr(Expr::FunctionCall {
                            name: "boom".to_string(),
                            args: vec![],
                        })])),
                    }),
                ],
            },
        ],
    };

    let mut next = 0;
    super::rewrite(&mut ast, &mut next);
    let main_body = &ast.functions[1].body;

    let case1_dbg = format!("{:?}", main_body[1]);
    assert!(
        case1_dbg.contains("U32(101)"),
        "local array OOB inside && RHS block must be guarded: {case1_dbg}"
    );
    let case2_dbg = format!("{:?}", main_body[2]);
    assert!(
        case2_dbg.contains("U32(101)"),
        "shadowed shorter array OOB inside && RHS block must be guarded: {case2_dbg}"
    );
    let case3_dbg = format!("{:?}", &main_body[3..]);
    assert!(
        case3_dbg.contains(super::CHECKED_CALL),
        "fallible call inside && RHS block must be hoisted into __checked_call: {case3_dbg}"
    );
}

#[test]
fn test_1509_reserved_temp_names_do_not_clobber_user_variables() {
    use crate::ast::restricted::{BinaryOp, Function, Literal, Type};
    use crate::ast::{Expr, RestrictedAst, Stmt};

    let div_src = r#"
fn main() {
    let _div_1 = 99;
    let y = _div_1 / (2 + 3);
    println!("{} {}", _div_1, y);
}
"#;
    let script = transpile(div_src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} user _div_1 must not be clobbered:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "99 19\n");
        assert_eq!(stderr, "");
    }

    let idx_src = r#"
fn main() {
    let _idx_1 = [10, 20, 30];
    let y = _idx_1[1 + 1];
    println!("{}", y);
}
"#;
    let script = transpile(idx_src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} user _idx_1 must not be clobbered:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "30\n");
        assert_eq!(stderr, "");
    }

    // Direct pass test: even without `scope::free_reserved_names`, `guards::rewrite`
    // advances `next` past existing `_div_1`.
    let mut ast = RestrictedAst {
        entry_point: "main".to_string(),
        functions: vec![Function {
            name: "main".to_string(),
            params: vec![],
            return_type: Type::Void,
            body: vec![
                Stmt::Let {
                    name: "_div_1".to_string(),
                    value: Expr::Literal(Literal::I32(99)),
                    declaration: true,
                },
                Stmt::Let {
                    name: "y".to_string(),
                    value: Expr::Binary {
                        op: BinaryOp::Div,
                        left: Box::new(Expr::Variable("_div_1".to_string())),
                        right: Box::new(Expr::Binary {
                            op: BinaryOp::Add,
                            left: Box::new(Expr::Literal(Literal::I32(2))),
                            right: Box::new(Expr::Literal(Literal::I32(3))),
                        }),
                    },
                    declaration: true,
                },
            ],
        }],
    };
    let mut next = 0;
    super::rewrite(&mut ast, &mut next);
    let injected_names: Vec<&str> = ast.functions[0]
        .body
        .iter()
        .skip(1)
        .filter_map(|s| match s {
            Stmt::Let { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !injected_names.contains(&"_div_1"),
        "guards::rewrite must not reuse existing _div_1: {injected_names:?}"
    );
    assert!(
        injected_names.contains(&"_div_2"),
        "guards::rewrite should advance to _div_2: {injected_names:?}"
    );
}

#[test]
fn test_1509_non_numeric_array_oob_preserves_type() {
    let bool_oob = r#"
fn main() {
    let flags = [true, false];
    if flags[5] {
        println!("bad");
    }
}
"#;
    let script = transpile(bool_oob);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} bool array OOB must exit 101:\n{script}");
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }

    let str_oob = r#"
fn main() {
    let names = ["a", "b"];
    println!("{}", names[5]);
}
"#;
    let script = transpile(str_oob);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(code, 101, "{shell} str array OOB must exit 101:\n{script}");
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_mut_reassignment_from_fallible_call() {
    let ok_src = r#"
fn fallible(x: i32) -> i32 {
    10 / x
}
fn main() {
    let mut x = 1;
    x = fallible(2);
    println!("{}", x);
}
"#;
    let script = transpile(ok_src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} mut reassignment from fallible call failed:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "5\n");
        assert_eq!(stderr, "");
    }

    let panic_src = r#"
fn fallible(x: i32) -> i32 {
    10 / x
}
fn main() {
    let mut x = 1;
    x = fallible(0);
    println!("{}", x);
}
"#;
    let script = transpile(panic_src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 101,
            "{shell} mut reassignment from panicking call must exit 101:\n{script}"
        );
        assert_eq!(stdout, "");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_env_var_unwrap_or_else_still_lowers_cleanly() {
    let src = r#"
fn main() {
    let v = std::env::var("UNSET_1509_TEST").unwrap_or_else(|_| "def".to_string());
    println!("{}", v);
}
"#;
    let script = transpile(src);
    for shell in ["sh", "bash"] {
        let (code, stdout, stderr) = run_in_shell(shell, &script);
        assert_eq!(
            code, 0,
            "{shell} unwrap_or_else failed:\n{script}\n{stderr}"
        );
        assert_eq!(stdout, "def\n");
        assert_eq!(stderr, "");
    }
}

#[test]
fn test_1509_hoisted_compound_indices_behave_like_rust() {
    let runner = CorpusRunner::new(Config::default());
    let ids = [
        "B-765", "B-803", "B-938", "B-1396", "B-1440", "B-1461", "B-1468", "B-1565", "B-1694",
        "B-15218", "B-15223", "B-16548",
    ];
    for id in ids {
        let entry = &corpus_entries()
            .iter()
            .find(|s| s.entry.id == id)
            .unwrap_or_else(|| panic!("missing corpus entry {id}"))
            .entry;
        let script = transpile(&entry.input);
        assert!(
            runner.behaves(entry, &script),
            "{id} should pass B3 behavioral check:\n{script}"
        );
        assert!(
            runner.check_lint(&script, entry.format),
            "{id} should pass bashrs lint:\n{script}"
        );
    }
}
