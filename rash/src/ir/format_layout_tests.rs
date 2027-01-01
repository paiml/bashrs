use super::*;
use Kind::{Bool, Num, Str, Unknown};

#[test]
fn test_1464_directive_of_each_layout_and_kind() {
    let ok = |layout, kind| printf_directive(layout, kind).expect("supported");
    for kind in [Num, Bool, Str, Unknown] {
        assert_eq!(ok(Layout::Plain, kind), None);
        assert_eq!(ok(Layout::Right(4), kind).as_deref(), Some("%4s"));
        assert_eq!(ok(Layout::Left(4), kind).as_deref(), Some("%-4s"));
    }
    assert_eq!(ok(Layout::Debug, Num), None);
    assert_eq!(ok(Layout::Debug, Bool), None);
    assert_eq!(ok(Layout::Auto(5), Num).as_deref(), Some("%5s"));
    assert_eq!(ok(Layout::Auto(5), Bool).as_deref(), Some("%-5s"));
    assert_eq!(ok(Layout::Auto(5), Str).as_deref(), Some("%-5s"));
    assert_eq!(ok(Layout::Zero(3), Num).as_deref(), Some("%03d"));
}

#[test]
fn test_1464_unknown_kinds_are_refused_with_the_placeholder() {
    for (layout, kind, shown) in [
        (Layout::Debug, Str, "`{:?}`"),
        (Layout::Debug, Unknown, "`{:?}`"),
        (Layout::Auto(7), Unknown, "`{:>7}` or `{:<7}`"),
        (Layout::Zero(3), Str, "`{:03}`"),
        (Layout::Zero(3), Bool, "`{:03}`"),
        (Layout::Zero(3), Unknown, "`{:03}`"),
    ] {
        let error = printf_directive(layout, kind).expect_err(shown);
        assert!(error.contains(shown), "{error}");
    }
}
