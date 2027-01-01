use super::*;
use crate::services::parse;

/// The kind of each of `names` in the function `main` of `source`.
fn kinds(source: &str, names: &[&str]) -> Vec<Kind> {
    let ast = parse(source).expect("parses");
    let mut kinds = Kinds::of_functions(&ast);
    let main = ast.functions.iter().find(|f| f.name == "main");
    kinds.enter(main.expect("main"));
    names
        .iter()
        .map(|name| kinds.of(&Expr::Variable((*name).to_string())))
        .collect()
}

fn in_main(body: &str, names: &[&str]) -> Vec<Kind> {
    kinds(&format!("fn main() {{ {body} }}"), names)
}

use Kind::{Bool, Num, Str, Unknown};

#[test]
fn test_1464_kinds_of_literals_and_operators() {
    assert_eq!(
        in_main(
            r#"let a = 1; let b = "x"; let c = true; let d = a + 2; let e = -a; let f = !c;
               let g = a < 2; let h = a & 3; let i = c && g; let j = -5;"#,
            &["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]
        ),
        [Num, Str, Bool, Num, Num, Bool, Bool, Num, Bool, Num]
    );
}

#[test]
fn test_1464_kinds_of_calls() {
    assert_eq!(
        kinds(
            r#"fn n() -> u64 { 1 } fn b() -> bool { true } fn s() -> String { String::new() }
               fn main() {
                   let a = n(); let c = b(); let d = s(); let e = format!("{}{}", a, a);
                   let f = "ab".len(); let g = a.to_string(); let h = env("X"); let i = other();
                   let j = if c { 1 } else { 2 }; let k = if c { 1 } else { "x" };
                   let l = format!("{:>4}", a); let m = fs_exists("x");
               }"#,
            &["a", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m"]
        ),
        [Num, Bool, Unknown, Str, Num, Str, Str, Unknown, Num, Unknown, Str, Bool]
    );
}

#[test]
fn test_1464_every_assignment_counts_in_any_order() {
    assert_eq!(in_main(r#"let a = 1; a = "x";"#, &["a"]), [Unknown]);
    assert_eq!(
        in_main(r#"if q { let a = 1; } else { let a = "x"; }"#, &["a"]),
        [Unknown]
    );
    assert_eq!(
        in_main(
            r#"while q { let a = 1; let b = a; } let a = "";"#,
            &["a", "b"]
        ),
        [Unknown, Unknown]
    );
    assert_eq!(
        in_main("let b = 0; while q { b = a; a = 1; }", &["a", "b"]),
        [Num, Num]
    );
    assert_eq!(in_main("", &["a"]), [Unknown]);
}

#[test]
fn test_1464_kinds_of_loops_arrays_and_arms() {
    assert_eq!(
        in_main(
            r#"let xs = [1, 2]; let ys = ["a", "b"]; let zs = [1, "b"];
               for i in 0..3 { let a = xs[i]; let b = ys[i]; let c = zs[i]; let d = other[i]; }
               for x in xs { } for y in ys { } for w in ["q"] { } for v in f() { }
               match 3 { n => { let m = 1; } }"#,
            &["i", "a", "b", "c", "d", "x", "y", "w", "v", "n", "m"]
        ),
        [Num, Num, Str, Unknown, Unknown, Num, Str, Str, Unknown, Unknown, Num]
    );
}

#[test]
fn test_1464_parameters_have_their_declared_type() {
    let ast = parse(
        "type Id = u32; fn f<T>(a: u32, b: bool, c: &str, d: i64, e: T, g: Id, h: usize) {} fn main() {}",
    )
    .expect("parses");
    let mut kinds = Kinds::of_functions(&ast);
    kinds.enter(&ast.functions[0]);
    let of = |name: &str| kinds.of(&Expr::Variable(name.to_string()));
    assert_eq!(
        ["a", "b", "c", "d", "e", "g", "h"].map(of),
        [Num, Bool, Str, Num, Unknown, Unknown, Num]
    );
    kinds.enter(&ast.functions[1]);
    assert_eq!(kinds.of(&Expr::Variable("a".to_string())), Unknown);
}

#[test]
fn test_1503_text_operands() {
    let sum = |left: Expr, right: Expr| Expr::Binary {
        op: BinaryOp::Add,
        left: Box::new(left),
        right: Box::new(right),
    };
    let text = || Expr::Literal(Literal::Str("x".to_string()));
    let number = || Expr::Literal(Literal::U32(1));
    let free = || Expr::Variable("free".to_string());
    let kinds = Kinds::default();
    assert_eq!(kinds.of(&sum(free(), text())), Str);
    assert_eq!(kinds.of(&sum(text(), free())), Str);
    assert_eq!(kinds.of(&sum(number(), free())), Num);
    assert_eq!(kinds.of(&sum(free(), free())), Unknown);
    assert_eq!(kinds.of(&sum(number(), text())), Unknown);
}

/// Each of these had a mutant that no other test found.
#[test]
fn test_1464_kinds_of_blocks_and_of_library_calls() {
    assert_eq!(
        kinds(
            r#"fn arg_count() -> bool { a(); true } fn nothing() {}
               fn main() {
                   let a = match 3 { 1 => { if q { 1 } else { 2 } } n => { 3 } };
                   let b = match 3 { n => { if q { 1 } else { "x" } } };
                   let c = arg_count(); let d = exit_code();
                   let e = "ab".len() as u32; let f = arg(1); let g = f; g = 1;
                   let h = { let z = 1; if q { 1 } else { 2 } };
               }"#,
            &["a", "b", "c", "d", "e", "f", "g", "h"]
        ),
        [Num, Unknown, Bool, Num, Num, Unknown, Num, Num]
    );
    let ast = parse("fn deploy(to: &str) {} fn own() { a(); } fn main() {}").expect("parses");
    let kinds = Kinds::of_functions(&ast);
    assert_eq!(
        ["deploy", "own"].map(|name| kinds.is_function(name)),
        [false, true]
    );
}
