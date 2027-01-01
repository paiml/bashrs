//! Regression tests for soundness & safety fixes in PR #1510.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

fn transpile(source: &str) -> bashrs::Result<String> {
    bashrs::transpile(source, &bashrs::Config::default())
}

fn run_sh(script: &str, args: &[&str]) -> std::process::Output {
    Command::new("sh")
        .arg("-c")
        .arg(script)
        .arg("test-script")
        .args(args)
        .output()
        .expect("sh must be available")
}

#[test]
fn test_set_element_uses_case_not_eval_and_blocks_injection() {
    let source = r#"
        fn main() {
            let mut a = [10, 20];
            let i = arg(1) as u32;
            a[i] = 99;
            println!("{} {}", a[0], a[1]);
        }
    "#;
    let script = transpile(source).unwrap();
    assert!(
        !script.contains("eval "),
        "element assignment must not emit eval:\n{script}"
    );
    assert!(
        script.contains("case "),
        "element assignment must emit case dispatch:\n{script}"
    );

    let ok = run_sh(&script, &["1"]);
    assert!(ok.status.success());
    assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "10 99");

    let inj = run_sh(&script, &["0; echo INJECTED #"]);
    assert!(inj.status.success());
    let inj_out = String::from_utf8_lossy(&inj.stdout);
    assert!(
        !inj_out.contains("INJECTED"),
        "injection occurred: {inj_out}"
    );
    assert_eq!(inj_out.trim(), "10 20");

    let neg = run_sh(&script, &["-1"]);
    assert!(neg.status.success());
    assert_eq!(String::from_utf8_lossy(&neg.stdout).trim(), "10 20");
}

#[test]
fn test_user_defined_mkdir_bool_function_takes_precedence() {
    let source = r#"
        fn mkdir() -> bool {
            let x = 1;
            x == 2
        }
        fn main() {
            if mkdir() {
                println!("WRONG");
            } else {
                println!("OK");
            }
        }
    "#;
    let script = transpile(source).unwrap();
    let out = run_sh(&script, &[]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "OK",
        "generated script:\n{script}"
    );
}

#[test]
fn test_recursive_call_inside_value_block_refuses_live_local() {
    let source = r#"
        fn f(n: u32) {
            let y = n + 1;
            let x = if n > 1 {
                f(n - 1);
                10
            } else {
                20
            };
            println!("{} {}", y, x);
        }
        fn main() {
            f(2);
        }
    "#;
    let err = transpile(source).unwrap_err().to_string();
    assert!(
        err.contains("calls itself and reads"),
        "expected recursive live-local refusal inside value block, got: {err}"
    );
}

#[test]
fn test_tuple_destructuring_with_hoisted_branch_stays_in_scope() {
    let source = r#"
        fn main() {
            let a = 100;
            let c = true;
            let (a, b) = (if c { 1 } else { 2 }, 3);
            println!("{} {}", a, b);
        }
    "#;
    let script = transpile(source).unwrap();
    let out = run_sh(&script, &[]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1 3");
}

#[test]
fn test_dropped_call_in_trailing_while_loop_does_not_leak_stdout() {
    let source = r#"
        fn helper() -> u32 {
            999
        }
        fn compute() -> u32 {
            let mut i = 0;
            while i < 2 {
                if i == 1 {
                    return 42;
                }
                i = i + 1;
                helper();
            }
            0
        }
        fn main() {
            println!("{}", compute());
        }
    "#;
    let script = transpile(source).unwrap();
    let out = run_sh(&script, &[]);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");
}

#[test]
fn test_match_literal_esac_is_quoted_for_posix_sh() {
    let source = r#"
        fn main() {
            let s = "esac";
            match s {
                "esac" => println!("matched"),
                _ => println!("other"),
            }
        }
    "#;
    let script = transpile(source).unwrap();
    assert!(
        script.contains("'esac')"),
        "esac case pattern must be quoted:\n{script}"
    );
    let out = run_sh(&script, &[]);
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "matched");
}

#[test]
fn test_user_function_named_test_is_refused() {
    let source = r#"
        fn test() {
            println!("hi");
        }
        fn main() {
            test();
        }
    "#;
    let err = transpile(source).unwrap_err().to_string();
    assert!(
        err.contains("test"),
        "expected refusal for fn test(), got: {err}"
    );
}
