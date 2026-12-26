use super::*;
use crate::make_parser::lost_lines_parse::SPLIT;
use crate::make_parser::lost_lines_recipe::joined_lines;

#[test]
fn test_update_cond_stack_preserves_rule_across_if_else_branches() {
    let mut after = false;
    let mut stack = Vec::new();
    update_cond_stack("ifdef A", &mut after, &mut stack);
    after = true; // rule in `ifdef` branch
    update_cond_stack("else", &mut after, &mut stack);
    assert!(!after);
    after = false; // non-rule in `else` branch
    update_cond_stack("endif", &mut after, &mut stack);
    assert!(after);
    assert!(stack.is_empty());

    // Rule open before `ifdef` survives when there is no `else`.
    let mut after2 = true;
    update_cond_stack("ifdef A", &mut after2, &mut stack);
    after2 = false;
    update_cond_stack("endif", &mut after2, &mut stack);
    assert!(after2);

    // Rule open before `ifdef` survives `else ifdef` (no bare `else`).
    let mut after3 = true;
    update_cond_stack("ifdef A", &mut after3, &mut stack);
    after3 = false;
    update_cond_stack("else ifdef B", &mut after3, &mut stack);
    after3 = false;
    update_cond_stack("endif", &mut after3, &mut stack);
    assert!(after3);

    // Rule open before `ifdef` is closed when both `if` and bare `else` end in non-rules.
    let mut after4 = true;
    update_cond_stack("ifdef A", &mut after4, &mut stack);
    after4 = false;
    update_cond_stack("else", &mut after4, &mut stack);
    after4 = false;
    update_cond_stack("endif", &mut after4, &mut stack);
    assert!(!after4);
}

#[test]
fn test_is_hoistable_phony_guards_tab_comments_empty_tabs_and_conditionals() {
    for src in [
        "\t# shell comment\n",
        "\t\n",
        "ifdef X\n\techo 2\nendif\n",
        "ifdef X\nV := 1\nelse\n\techo 2\nendif\n",
        "# note\n\n\techo 2\n",
        "ifdef#comment\nV := 1\nendif\n\techo hi\n",
        "ifdef\x0cX\nV := 1\nendif\n\techo hi\n",
    ] {
        let rest = joined_lines(src);
        assert!(
            !is_hoistable_phony(".PHONY:a", false, &[], &rest),
            "must not hoist before {src:?}"
        );
    }

    assert!(!is_hoistable_phony(".PHONY:a", true, &[], &[]));
    assert!(!is_hoistable_phony(
        ".PHONY:a",
        false,
        &[(false, false, false)],
        &[]
    ));
    assert!(!is_hoistable_phony(".PHONY:$(T)", false, &[], &[]));
    assert!(!is_hoistable_phony(".PHONY::a", false, &[], &[]));

    for src in [
        "ifdef X\nV := 1\nendif\nb:\n\techo hi\n",
        "ifdef X\nV := 1\nendif#comment\nb:\n\techo hi\n",
        "define M\n\techo hi\nendef\n",
        "# comment\n\nb:\n\techo hi\n",
        "",
    ] {
        let rest = joined_lines(src);
        assert!(
            is_hoistable_phony(".PHONY:a", false, &[], &rest),
            "should hoist before {src:?}"
        );
    }
    // Conditional `define` blocks (including continuations, nested defines, and non-alpha names)
    // conservatively refuse hoisting so `.PHONY` never changes recipe ownership.
    for src in [
        "ifdef X\ndefine M\nendif\nendef\nV := 1\nendif\n\techo hi\n",
        "ifdef X\nunexport define FOO\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine M\n\tdefine NOT_NESTED\nendef\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine M\n\tendef\nendif\nendef\nV := 1\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine M\nline1 \\\n\tendef\nendif\nendef\nV := 1\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine M\nline1 \\\n\tdefine INNER\nendef\nV := 1\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine M\ndefine INNER\nendef\nV := 1\nendif\n\t@echo OWNED\n",
        "ifdef X\ndefine +foo\nendif\nendef\nV := 1\nendif\n\t@echo OWNED\n",
    ] {
        let rest = joined_lines(src);
        assert!(
            !is_hoistable_phony(".PHONY:a", false, &[], &rest),
            "must not hoist before {src:?}"
        );
    }
}

#[test]
fn test_step_cond_shells_and_join_across() {
    assert_eq!(
        join_across(&[], "echo hi"),
        ("echo hi".into(), "echo hi".into())
    );
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base.clone())];
    let mut cond_stack = Vec::new();
    let mut shell_stack = Vec::new();
    let mut after_rule = false;

    // Unmatched else/endif do not panic or empty shells.
    step_cond_shells(
        "else",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    assert_eq!(shells.len(), 1);

    // `if` opens heredoc, `else` ends outside a rule -> `endif` retains `if` heredoc shell.
    step_cond_shells(
        "ifdef A",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    after_rule = true;
    Rc::make_mut(&mut shells[0]).read_command("cat <<EOF");
    step_cond_shells(
        "else",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    after_rule = false;
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    assert!(after_rule);
    let (_, sh) = join_across(&shells, &format!("a {SPLIT}  b"));
    assert!(sh.contains('\n'));

    // `if` opens heredoc, `else` stays in Command -> `endif` retains both and flags heredoc split.
    let mut shells: ShellSet = vec![Rc::new(base.clone())];
    let mut after_rule = true;
    step_cond_shells(
        "ifdef LONG",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    Rc::make_mut(&mut shells[0]).read_command("cat <<'EOF'");
    step_cond_shells(
        "else",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    Rc::make_mut(&mut shells[0]).read_command("echo ok");
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    let (_, sh) = join_across(&shells, &format!("echo a {SPLIT}  b"));
    assert!(sh.contains('\n'));

    // Non-sh `other_language` (`python3`) preserves `if`-branch state on `endif` without `else`.
    let py = Shell::of(&joined_lines(
        ".ONESHELL:\nSHELL := /usr/bin/python3\nall:\n",
    ));
    let mut shells: ShellSet = vec![Rc::new(py)];
    let mut after_rule = true;
    step_cond_shells(
        "ifdef PY",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    Rc::make_mut(&mut shells[0]).read_command("x = \"\"\"hello");
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    let (m, _) = join_across(&shells, &format!("\"\"\" # note {SPLIT}print('ran')"));
    assert!(m.contains('\n'));
}

#[test]
fn test_merge_shells_dedups_benign_branches_before_heredoc_and_python() {
    // 3 sequential benign ifdefs must not saturate cap 8 with duplicate Command shells.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cond_stack, mut shell_stack, mut after_rule) = (Vec::new(), Vec::new(), true);
    for cond in ["ifdef A", "ifdef B", "ifdef C"] {
        step_cond_shells(
            cond,
            &mut after_rule,
            &mut cond_stack,
            &mut shells,
            &mut shell_stack,
        );
        for s in &mut shells {
            Rc::make_mut(s).read_command("echo ok");
        }
        step_cond_shells(
            "endif",
            &mut after_rule,
            &mut cond_stack,
            &mut shells,
            &mut shell_stack,
        );
    }
    assert!(shells.len() <= 2);
    // Fresh entry shell must survive so leading `@#` still breaks on the skipped-ifdef path.
    let (m_fresh, _) = join_across(&shells, &format!("@# comment {SPLIT}echo ran"));
    assert!(m_fresh.contains('\n'));
    step_cond_shells(
        "ifdef D",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    for s in &mut shells {
        Rc::make_mut(s).read_command("cat <<'EOF'");
    }
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    let (_, sh) = join_across(&shells, &format!("echo a {SPLIT}  b"));
    assert!(sh.contains('\n'));

    // Queued heredoc inside open double quote must not collide with plain open double quote.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cond_stack, mut shell_stack, mut after_rule) = (Vec::new(), Vec::new(), true);
    step_cond_shells(
        "ifdef A",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    Rc::make_mut(&mut shells[0]).read_command("cat <<'EOF'; echo \"hi");
    step_cond_shells(
        "else",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    Rc::make_mut(&mut shells[0]).read_command("echo \"hi");
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    for s in &mut shells {
        Rc::make_mut(s).read_command("\"");
    }
    let (_, sh) = join_across(&shells, &format!("a {SPLIT}  b"));
    assert!(sh.contains('\n'));

    // Same for non-sh (`python3`) sequential benign ifdefs followed by triple-quoted string.
    let py = Shell::of(&joined_lines(
        ".ONESHELL:\nSHELL := /usr/bin/python3\nall:\n",
    ));
    let mut shells: ShellSet = vec![Rc::new(py)];
    let (mut cond_stack, mut shell_stack, mut after_rule) = (Vec::new(), Vec::new(), true);
    for cond in ["ifdef A", "ifdef B", "ifdef C"] {
        step_cond_shells(
            cond,
            &mut after_rule,
            &mut cond_stack,
            &mut shells,
            &mut shell_stack,
        );
        for s in &mut shells {
            Rc::make_mut(s).read_command("x = 1");
        }
        step_cond_shells(
            "endif",
            &mut after_rule,
            &mut cond_stack,
            &mut shells,
            &mut shell_stack,
        );
    }
    assert_eq!(shells.len(), 1);
    step_cond_shells(
        "ifdef D",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    for s in &mut shells {
        Rc::make_mut(s).read_command("x = \"\"\"hello");
    }
    step_cond_shells(
        "endif",
        &mut after_rule,
        &mut cond_stack,
        &mut shells,
        &mut shell_stack,
    );
    let (m, _) = join_across(&shells, &format!("\"\"\" # note {SPLIT}print('ran')"));
    assert!(m.contains('\n'));
}

#[test]
fn test_merge_shells_dedups_structurally_without_eviction() {
    // Nested $(...) or active heredoc followed by 4 benign ifdefs must not evict fresh `@#`.
    for opener in ["x=$(echo hi", "cat <<'EOF'"] {
        let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
        let mut shells: ShellSet = vec![Rc::new(base)];
        let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
        step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
        Rc::make_mut(&mut shells[0]).read_command(opener);
        step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
        for cond in ["ifdef B", "ifdef C", "ifdef D", "ifdef E"] {
            step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
            for s in &mut shells {
                Rc::make_mut(s).read_command("echo ok");
            }
            step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
        }
        assert!(shells.len() <= 3);
        let (m, _) = join_across(&shells, &format!("@# comment {SPLIT}echo ran"));
        assert!(m.contains('\n'), "fresh @# evicted after {opener}");
    }

    // Multi-branch else-ifdef with $(...) + open quote followed by benign ifdefs keeps open quote.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("x=$(echo 1");
    step_cond_shells("else ifdef B", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("x=$(echo 2");
    step_cond_shells("else ifdef C", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("echo \"hi");
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("x=$(echo 3");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    for cond in ["ifdef D", "ifdef E"] {
        step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
        for s in &mut shells {
            Rc::make_mut(s).read_command("echo ok");
        }
        step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    }
    let (m, sh) = join_across(&shells, &format!("a {SPLIT}  b"));
    assert_ne!(m, sh);
}

#[test]
fn test_merge_shells_distinguishes_nested_stacks_and_heredocs() {
    // Distinct nested open stacks must not collide in `same_state`.
    for (a, b, probe) in [
        ("((1", "x=$((1", &format!("))# comment {SPLIT}echo ran")),
        (
            "x=$( (echo",
            "x=$($(echo",
            &format!(")# comment {SPLIT}echo ran"),
        ),
        ("((1\n)", "x=$(echo", &format!(")# comment {SPLIT}echo ran")),
    ] {
        let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
        let mut shells: ShellSet = vec![Rc::new(base)];
        let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
        step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
        Rc::make_mut(&mut shells[0]).read_command(a);
        step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
        Rc::make_mut(&mut shells[0]).read_command(b);
        step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
        assert_eq!(shells.len(), 2, "must not collapse {a:?} and {b:?}");
        let (m, _) = join_across(&shells, probe);
        assert!(m.contains('\n'), "comment break lost for {a:?} vs {b:?}");
    }

    // `x=$( (cat` vs `x=$((1` diverge on `<<'EOF'` heredoc acceptance.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("x=$( (cat");
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("x=$((1");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert_eq!(shells.len(), 2);
    for s in &mut shells {
        Rc::make_mut(s).read_command("<<'EOF'");
    }
    let (_, sh) = join_across(&shells, &format!("a {SPLIT}  b"));
    assert!(sh.contains('\n'));

    // Identical heredoc across 3 benign ifdefs collapses to 1, leaving room for quote + 2nd heredoc.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("cat <<'EOF1'");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    for cond in ["ifdef B", "ifdef C", "ifdef D"] {
        step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
        for s in &mut shells {
            Rc::make_mut(s).read_command("echo ok");
        }
        step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    }
    assert!(shells.len() <= 3);
    step_cond_shells("ifdef E1", &mut ar, &mut cs, &mut shells, &mut ss);
    step_cond_shells("else ifdef E2", &mut ar, &mut cs, &mut shells, &mut ss);
    for s in &mut shells {
        Rc::make_mut(s).read_command("cat <<'EOF2'");
    }
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    for s in &mut shells {
        Rc::make_mut(s).read_command("echo 'hi");
    }
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert!(shells.len() >= 4);

    // 9-branch else-ifdef chain with 9 distinct states retains all 9 branches under cap 16.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    for i in 0..9 {
        let cond = if i == 0 { "ifdef B0" } else { "else ifdef B" };
        step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
        Rc::make_mut(&mut shells[0]).read_command(&format!("cat <<'EOF{i}'"));
    }
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert!(shells.len() >= 9);

    // Earlier escaped newline inside `before` must not collapse distinct states.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("(\\\n(echo hi");
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("echo $\\\n(echo hi");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert_eq!(shells.len(), 2);
    let (m, _) = join_across(&shells, &format!(")# comment{SPLIT}echo ran"));
    assert!(m.contains('\n'));

    // Quoted heredoc delimiters with `$()` must not collapse (`cat <<'$('` vs `cat <<"$("`).
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef A", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("cat <<'$('");
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("cat <<\"$(\"");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert_eq!(shells.len(), 2);
    for s in &mut shells {
        Rc::make_mut(s).read_command("$(");
    }
    let (m, _) = join_across(&shells, &format!("echo hi # c{SPLIT}echo ran"));
    assert!(m.contains('\n'));
}

#[test]
fn test_merge_shells_no_dedup_poisoning_or_else_starvation() {
    // Closed heredoc / bit-shift / here-string / closed single-quoted continuation must not poison dedup.
    for prefix in [
        "cat <<'EOF'\nhello\nEOF",
        "x=$((1 << 2))",
        "cat <<< hi",
        "echo 'a\\\nb'",
    ] {
        let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
        let mut shells: ShellSet = vec![Rc::new(base)];
        let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
        Rc::make_mut(&mut shells[0]).read_command(prefix);
        for cond in ["ifdef A", "ifdef B", "ifdef C", "ifdef D"] {
            step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
            for s in &mut shells {
                Rc::make_mut(s).read_command("echo ok");
            }
            step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
        }
        assert!(shells.len() <= 2, "dedup poisoned after {prefix:?}");
    }

    // `else ifdef` branches must not be starved when Branch 1 exits with 16 distinct states.
    let base = Shell::of(&joined_lines(".ONESHELL:\nall:\n"));
    let mut shells: ShellSet = vec![Rc::new(base)];
    let (mut cs, mut ss, mut ar) = (Vec::new(), Vec::new(), true);
    step_cond_shells("ifdef B1", &mut ar, &mut cs, &mut shells, &mut ss);
    for i in 0..16 {
        let cond = if i == 0 { "ifdef H0" } else { "else ifdef H" };
        step_cond_shells(cond, &mut ar, &mut cs, &mut shells, &mut ss);
        Rc::make_mut(&mut shells[0]).read_command(&format!("cat <<'EOF{i}'"));
    }
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    assert_eq!(shells.len(), 16);
    step_cond_shells("else ifdef B2", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("echo 'hi");
    step_cond_shells("else ifdef B3", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("echo \"hi");
    step_cond_shells("else", &mut ar, &mut cs, &mut shells, &mut ss);
    Rc::make_mut(&mut shells[0]).read_command("echo ok");
    step_cond_shells("endif", &mut ar, &mut cs, &mut shells, &mut ss);
    let (m, sh) = join_across(&shells, &format!("a {SPLIT}  b"));
    assert!(sh.contains('\n') && m != sh);
}
