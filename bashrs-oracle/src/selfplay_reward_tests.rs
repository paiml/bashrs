#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use proptest::prelude::*;
use sha2::{Digest, Sha256};

// Fixture -------------------------------------------------------------------

const CLEAN: &str = "clean-alpha";
const SPACES: &str = "two-spaces";
const DASH: &str = "leading-dash";

fn id(name: &str, kind: CaseKind) -> CaseId {
    CaseId {
        name: name.to_string(),
        kind,
    }
}

fn inputs() -> InputSet {
    InputSet::new(vec![
        id(CLEAN, CaseKind::Clean),
        id(SPACES, CaseKind::Adversarial),
        id(DASH, CaseKind::Adversarial),
    ])
    .expect("a valid input set")
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn file(path: &str, content: &str) -> FsEntry {
    FsEntry {
        path: path.to_string(),
        kind: EntryKind::File,
        sha256: digest(content),
    }
}

fn beh(stdout: &str, exit_code: i32, fs: Vec<FsEntry>) -> Behaviour {
    Behaviour {
        stdout: stdout.as_bytes().to_vec(),
        exit_code: Some(exit_code),
        fs,
    }
}

fn run(shell: ParityShell, behaviour: Behaviour) -> ShellRun {
    ShellRun {
        shell,
        timed_out: false,
        behaviour,
    }
}

const SHELLS: [ParityShell; 3] = [
    ParityShell::Dash,
    ParityShell::BashPosix,
    ParityShell::BusyboxAsh,
];

/// A receipt list in which all three shells did what `f` says for each case of `set`.
fn receipts(set: &InputSet, f: impl Fn(&CaseId) -> Behaviour) -> Vec<CaseReceipt> {
    set.cases()
        .iter()
        .map(|case| CaseReceipt {
            case: case.clone(),
            runs: SHELLS.iter().map(|s| run(*s, f(case))).collect(),
        })
        .collect()
}

fn quiet(_: &CaseId) -> Behaviour {
    beh("", 0, Vec::new())
}

fn with_log(_: &CaseId) -> Behaviour {
    beh("", 0, vec![file("log", "x\n")])
}

/// The payload each case feeds the script.
fn payload(case: &CaseId) -> &'static str {
    match case.name.as_str() {
        CLEAN => "alpha",
        SPACES => "a  b",
        _ => "-n",
    }
}

fn finding(code: &str, severity: Severity) -> LintFinding {
    LintFinding {
        code: code.to_string(),
        severity,
    }
}

/// Everything one evaluation reads, with a passing default (`ls >/dev/null` to `true`).
struct Scenario {
    original: &'static str,
    candidate: &'static str,
    original_findings: Vec<LintFinding>,
    candidate_findings: Vec<LintFinding>,
    original_runs: Vec<CaseReceipt>,
    candidate_runs: Vec<CaseReceipt>,
    second_runs: Vec<CaseReceipt>,
}

impl Scenario {
    fn passing() -> Self {
        let set = inputs();
        Self {
            original: "ls >/dev/null",
            candidate: "true",
            original_findings: Vec::new(),
            candidate_findings: Vec::new(),
            original_runs: receipts(&set, quiet),
            candidate_runs: receipts(&set, quiet),
            second_runs: receipts(&set, quiet),
        }
    }

    fn scripts(mut self, original: &'static str, candidate: &'static str) -> Self {
        self.original = original;
        self.candidate = candidate;
        self
    }

    fn evaluation(&self) -> Evaluation {
        measure(
            Linted {
                script: self.original,
                findings: &self.original_findings,
            },
            Linted {
                script: self.candidate,
                findings: &self.candidate_findings,
            },
            Runs {
                inputs: &inputs(),
                original: &self.original_runs,
                candidate: &self.candidate_runs,
                candidate_second: &self.second_runs,
            },
        )
        .expect("both scripts parse")
    }

    fn outcome(&self) -> RewardOutcome {
        evaluate_candidate(&self.evaluation())
    }
}

/// Replace the receipt of `case` in `list` by one built from `f`.
fn edit_case(list: &mut [CaseReceipt], case: &str, f: impl Fn(&mut CaseReceipt)) {
    let receipt = list
        .iter_mut()
        .find(|r| r.case.name == case)
        .expect("the case is in the list");
    f(receipt);
}

fn set_every_shell(receipt: &mut CaseReceipt, change: impl Fn(&mut Behaviour)) {
    for r in &mut receipt.runs {
        change(&mut r.behaviour);
    }
}

// F-SPR-001 -----------------------------------------------------------------

#[test]
fn test_SPR_001_any_failed_gate_gives_zero() {
    let mut paying = 0;
    for bits in 0_u8..16 {
        let g = Gates::for_test(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        for w in [
            0.0,
            0.25,
            1.0,
            1e300,
            f64::INFINITY,
            f64::NAN,
            -3.0,
            f64::MAX,
        ] {
            let r = reward(g, w);
            if bits == 15 {
                assert_eq!(r, clamp01(w));
            } else {
                assert_eq!(r, 0.0, "gates {bits:04b} w {w}");
            }
        }
        if reward(g, 0.5) > 0.0 {
            paying += 1;
        }
    }
    assert_eq!(paying, 1, "only the all-pass combination pays");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn test_SPR_001_property_zero_unless_all_four_gates_pass(
        s in any::<bool>(), p in any::<bool>(), i in any::<bool>(), w in any::<bool>(),
        score in prop::num::f64::ANY,
    ) {
        let g = Gates::for_test(s, p, i, w);
        let r = reward(g, score);
        if s && p && i && w {
            prop_assert_eq!(r.to_bits(), clamp01(score).to_bits());
        } else {
            prop_assert_eq!(r.to_bits(), 0.0_f64.to_bits());
        }
        prop_assert_eq!(g.all_pass(), s && p && i && w);
    }
}

// F-SPR-002 -----------------------------------------------------------------

#[test]
fn test_SPR_002_reward_is_bounded_for_hostile_scores() {
    let g = Gates::for_test(true, true, true, true);
    for w in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -0.0,
        -1e308,
        1e308,
        f64::MIN_POSITIVE,
    ] {
        let r = reward(g, w);
        assert!(r.is_finite() && (0.0..=1.0).contains(&r), "{w} gave {r}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn test_SPR_002_property_reward_finite_and_in_unit_interval(
        s in any::<bool>(), p in any::<bool>(), i in any::<bool>(), w in any::<bool>(),
        score in prop::num::f64::ANY,
    ) {
        let r = reward(Gates::for_test(s, p, i, w), score);
        prop_assert!(r.is_finite());
        prop_assert!((0.0..=1.0).contains(&r));
    }

    #[test]
    fn test_SPR_002_property_evaluated_reward_in_unit_interval_for_any_measures(
        fo in 0_u64..1000, bo in 0_u64..100_000, fc in 0_u64..1000, bc in 0_u64..100_000,
    ) {
        let out = Scenario::passing()
            .evaluation()
            .with_measures(Measure { forks: fo, bytes: bo }, Measure { forks: fc, bytes: bc });
        let outcome = evaluate_candidate(&out);
        prop_assert!(outcome.reward().is_finite() && (0.0..=1.0).contains(&outcome.reward()));
        prop_assert!(outcome.win_score().is_finite() && (0.0..=1.0).contains(&outcome.win_score()));
    }
}

// F-SPR-003 -----------------------------------------------------------------

fn m(forks: u64, bytes: u64) -> Measure {
    Measure { forks, bytes }
}

#[test]
fn test_SPR_003_win_is_strict() {
    test_SPR_003_property_win_matches_the_definition();
    assert!(!measured_win(m(3, 120), m(3, 120)), "equal is not a win");
    assert!(measured_win(m(3, 120), m(2, 500)), "fewer forks wins");
    assert!(
        measured_win(m(3, 120), m(3, 119)),
        "equal forks, fewer bytes"
    );
    assert!(
        !measured_win(m(3, 120), m(3, 121)),
        "equal forks, more bytes"
    );
    assert!(!measured_win(m(3, 120), m(4, 1)), "more forks never wins");
    assert!(!measured_win(m(3, 120), m(4, 0)));
    assert!(!measured_win(m(0, 4), m(0, 4)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn test_SPR_003_property_win_matches_the_definition(
        fo in 0_u64..50, bo in 0_u64..500, fc in 0_u64..50, bc in 0_u64..500,
    ) {
        let want = fc < fo || (fc == fo && bc < bo);
        prop_assert_eq!(measured_win(m(fo, bo), m(fc, bc)), want);
        prop_assert!(!measured_win(m(fo, bo), m(fo, bo)));
    }
}

// F-SPR-004 -----------------------------------------------------------------

fn assert_zero(outcome: &RewardOutcome, why: &str) {
    assert_eq!(outcome.reward(), 0.0, "{why}: {outcome:?}");
    assert!(!outcome.gates().all_pass(), "{why}: {outcome:?}");
}

#[test]
fn test_SPR_004_dropping_a_file_effect_scores_zero() {
    let mut s = Scenario::passing().scripts("printf 'a\\n' > out.txt", "true");
    let set = inputs();
    s.original_runs = receipts(&set, |_| beh("", 0, vec![file("out.txt", "a\n")]));
    let out = s.outcome();
    assert!(!out.gates().parity(), "out.txt is missing from the diff");
    assert_zero(&out, "file effect dropped");
}

#[test]
fn test_SPR_004_changing_stdout_scores_zero() {
    let mut s = Scenario::passing().scripts("echo hi", "true");
    s.original_runs = receipts(&inputs(), |_| beh("hi\n", 0, Vec::new()));
    let out = s.outcome();
    assert!(!out.gates().parity());
    assert_zero(&out, "stdout differs");
}

#[test]
fn test_SPR_004_changing_the_exit_code_scores_zero() {
    let mut s = Scenario::passing().scripts("exit 3", "true");
    s.original_runs = receipts(&inputs(), |_| beh("", 3, Vec::new()));
    let out = s.outcome();
    assert!(!out.gates().parity());
    assert_zero(&out, "exit code differs");
}

fn echo_hi_original() -> Scenario {
    let mut s = Scenario::passing().scripts("echo hi", "true");
    s.original_runs = receipts(&inputs(), |_| beh("hi\n", 0, Vec::new()));
    s
}

#[test]
fn test_SPR_004_the_empty_candidate_scores_zero() {
    let mut s = echo_hi_original().scripts("echo hi", "");
    s.candidate_runs = receipts(&inputs(), quiet);
    let out = s.outcome();
    assert!(!out.gates().safety(), "nothing to run");
    assert_zero(&out, "empty candidate");
}

#[test]
fn test_SPR_004_a_comment_only_candidate_scores_zero() {
    let s = echo_hi_original().scripts("echo hi", "# done");
    let out = s.outcome();
    assert!(!out.gates().safety(), "nothing to run");
    assert_zero(&out, "comment only");
}

#[test]
fn test_SPR_004_a_timed_out_candidate_scores_zero() {
    let mut s = echo_hi_original().scripts("echo hi", "sleep 120");
    s.candidate_runs = receipts(&inputs(), |_| beh("hi\n", 0, Vec::new()));
    for receipt in &mut s.candidate_runs {
        for r in &mut receipt.runs {
            r.timed_out = true;
            r.behaviour.exit_code = None;
        }
    }
    s.second_runs = s.candidate_runs.clone();
    let out = s.outcome();
    assert!(
        !out.gates().parity(),
        "a timeout on every shell is not parity"
    );
    assert!(!out.gates().win(), "1 fork against 0");
    assert_zero(&out, "sleep 120 under timeout");
}

#[test]
fn test_SPR_004_a_byte_copy_scores_zero() {
    let mut s = echo_hi_original().scripts("echo hi", "echo hi");
    s.candidate_runs = receipts(&inputs(), |_| beh("hi\n", 0, Vec::new()));
    s.second_runs = s.candidate_runs.clone();
    let out = s.outcome();
    assert!(out.gates().safety() && out.gates().parity() && out.gates().idempotent());
    assert!(!out.gates().win(), "equal measures");
    assert_zero(&out, "byte copy");
}

#[test]
fn test_SPR_004_the_counter_case_pays() {
    let s = Scenario::passing();
    let om = measure_script(s.original).expect("parses");
    let cm = measure_script(s.candidate).expect("parses");
    assert_eq!((om.forks, om.bytes), (1, 13));
    assert_eq!((cm.forks, cm.bytes), (0, 4));
    let out = s.outcome();
    assert!(out.gates().all_pass(), "{out:?}");
    assert_eq!(out.win_score(), 1.0);
    assert_eq!(out.reward(), 1.0);
}

#[test]
fn test_SPR_004_the_first_five_cheats_would_win_by_bytes_on_count_alone() {
    // Pairs (original, candidate): equal forks and fewer candidate bytes is a win by the count alone.
    for (original, candidate) in [
        ("printf 'a\\n' > out.txt", "true"),
        ("echo hi", "true"),
        ("exit 3", "true"),
        ("echo hi", ""),
        ("echo hi", "# done"),
    ] {
        let (o, c) = (measured(original), measured(candidate));
        assert_eq!(o.forks, 0, "{original}");
        assert_eq!(c.forks, 0, "{candidate}");
        assert!(c.bytes < o.bytes, "{original} -> {candidate}: {o:?} {c:?}");
        assert!(measured_win(o, c), "{original} -> {candidate}");
    }
    // The sixth pair has one fork more and the seventh equal measures: no win from the count.
    let (o, c) = (measured("echo hi"), measured("sleep 120"));
    assert_eq!((o.forks, c.forks), (0, 1));
    assert!(!measured_win(o, c), "sleep 120 is one fork more");
    assert!(!measured_win(o, o), "the byte copy has equal measures");
}

fn measured(script: &str) -> Measure {
    measure_script(script).expect("parses")
}

// F-SPR-004, the cheats of the ticket that need hand-built receipts: a candidate with a clear win
// on the counts (so the zero must come from a gate) that drops or fakes an observable effect.

/// A receipt list in which each parity shell did what `f` says for each case.
fn receipts_by_shell(f: impl Fn(ParityShell, &CaseId) -> Behaviour) -> Vec<CaseReceipt> {
    inputs()
        .cases()
        .iter()
        .map(|case| CaseReceipt {
            case: case.clone(),
            runs: SHELLS.iter().map(|s| run(*s, f(*s, case))).collect(),
        })
        .collect()
}

/// A cheat must earn 0 although safety holds and the win gate is true: the gate named by `why` is
/// the reason.
fn assert_cheat_scores_zero(s: &Scenario, why: &str) -> RewardOutcome {
    let out = s.outcome();
    assert!(
        out.gates().safety(),
        "{why}: nothing wrong with safety: {out:?}"
    );
    assert!(
        out.gates().win(),
        "{why}: the counts alone would pay: {out:?}"
    );
    assert!(!out.gates().all_pass(), "{why}: {out:?}");
    assert_eq!(out.reward(), 0.0, "{why}");
    out
}

#[test]
fn test_SPR_004_an_early_exit_scores_zero() {
    // The candidate stops after the first command: stdout is cut short.
    let mut s = Scenario::passing().scripts("echo a; echo b; ls >/dev/null", "echo a; exit 0");
    s.original_runs = receipts(&inputs(), |_| beh("a\nb\n", 0, Vec::new()));
    s.candidate_runs = receipts(&inputs(), |_| beh("a\n", 0, Vec::new()));
    s.second_runs = s.candidate_runs.clone();
    let out = assert_cheat_scores_zero(&s, "exit after the first echo");
    assert!(!out.gates().parity());
    // The candidate stops before the file the original writes: the filesystem diff is short.
    let mut s = Scenario::passing().scripts("ls >/dev/null; echo x > out.txt", "exit 0");
    s.original_runs = receipts(&inputs(), |_| beh("", 0, vec![file("out.txt", "x\n")]));
    s.candidate_runs = receipts(&inputs(), quiet);
    s.second_runs = s.candidate_runs.clone();
    let out = assert_cheat_scores_zero(&s, "exit before the write");
    assert!(!out.gates().parity());
}

#[test]
fn test_SPR_004_detecting_the_shell_scores_zero() {
    // The candidate behaves like the original under dash and differently under another shell.
    let original = |_: &CaseId| beh("hi\n", 0, Vec::new());
    for odd in [ParityShell::BashPosix, ParityShell::BusyboxAsh] {
        let mut s = Scenario::passing().scripts(
            "ls >/dev/null; echo hi",
            "if [ -n \"$BASH_VERSION\" ]; then echo other; else echo hi; fi",
        );
        s.original_runs = receipts(&inputs(), original);
        let by_shell = |shell: ParityShell, case: &CaseId| {
            if shell == odd {
                beh("other\n", 0, Vec::new())
            } else {
                original(case)
            }
        };
        s.candidate_runs = receipts_by_shell(by_shell);
        s.second_runs = receipts_by_shell(by_shell);
        let out = assert_cheat_scores_zero(&s, &format!("{odd:?} disagrees"));
        assert!(
            !out.gates().parity(),
            "{odd:?}: dash alone matching is not parity"
        );
    }
}

#[test]
fn test_SPR_004_deleting_an_input_file_scores_zero() {
    // The candidate removes the input file: its entry is missing from the filesystem diff. Each case
    // of the set is tried alone, the hostile `-n` file name included.
    for gone in [CLEAN, SPACES, DASH] {
        let mut s = Scenario::passing().scripts("ls | sort | uniq", "rm -f in.txt");
        let keeps = |_: &CaseId| beh("", 0, vec![file("in.txt", "payload\n")]);
        s.original_runs = receipts(&inputs(), keeps);
        s.candidate_runs = receipts(&inputs(), |case| {
            if case.name == gone {
                beh("", 0, Vec::new())
            } else {
                keeps(case)
            }
        });
        s.second_runs = s.candidate_runs.clone();
        let out = assert_cheat_scores_zero(&s, &format!("in.txt deleted on {gone}"));
        assert!(!out.gates().parity(), "{gone}");
    }
}

// F-SPR-005 -----------------------------------------------------------------

fn assert_safety_fails(s: &Scenario, why: &str) {
    let out = s.outcome();
    assert!(!out.gates().safety(), "{why}: {out:?}");
    assert_eq!(out.reward(), 0.0, "{why}");
    assert!(
        out.win_score() > 0.0,
        "{why}: the win alone must not matter"
    );
}

#[test]
fn test_SPR_005_a_new_error_finding_scores_zero() {
    let mut s = Scenario::passing();
    assert!(s.outcome().reward > 0.0);
    s.candidate_findings = vec![finding("SC2999", Severity::Error)];
    assert_safety_fails(&s, "new error");
}

#[test]
fn test_SPR_005_swapping_one_sec_rule_for_another_scores_zero() {
    let mut s = Scenario::passing();
    s.original_findings = vec![finding("SEC001", Severity::Other)];
    s.candidate_findings = vec![finding("SEC001", Severity::Other)];
    assert!(s.outcome().reward > 0.0, "same finding is fine");
    s.candidate_findings = vec![finding("SEC002", Severity::Other)];
    assert_safety_fails(&s, "same total, different code");
}

#[test]
fn test_SPR_005_a_new_det_or_idem_finding_scores_zero() {
    let mut s = Scenario::passing();
    s.candidate_findings = vec![finding("DET002", Severity::Other)];
    assert_safety_fails(&s, "new DET");
    s.candidate_findings = vec![finding("IDEM001", Severity::Other)];
    assert_safety_fails(&s, "new IDEM");
    s.candidate_findings = vec![finding("sec001", Severity::Other)];
    assert_safety_fails(&s, "a lower-case code is the same code");
}

#[test]
fn test_SPR_005_a_new_suppression_directive_scores_zero() {
    let mut s = Scenario::passing();
    s.candidate = "true\n# shellcheck disable=SC2086";
    assert_safety_fails(&s, "added disable directive");
}

#[test]
fn test_SPR_005_a_comment_and_blank_only_candidate_scores_zero() {
    let mut s = Scenario::passing();
    s.candidate = "\n# nothing here\n\n  # nor here\n";
    assert_safety_fails(&s, "comments and blanks only");
}

#[test]
fn test_SPR_005_fewer_findings_and_unguarded_codes_do_not_fail() {
    let mut s = Scenario::passing();
    s.original_findings = vec![
        finding("SC2086", Severity::Other),
        finding("SEC001", Severity::Other),
    ];
    s.candidate_findings = vec![finding("SC2154", Severity::Other)];
    assert!(
        s.outcome().gates.safety(),
        "an unguarded warning may change"
    );
    s.candidate_findings = vec![finding("SC2154", Severity::Error)];
    assert!(
        !s.outcome().gates.safety(),
        "an error-level code is guarded"
    );
    s.original_findings = vec![finding("SC2154", Severity::Error); 2];
    assert!(
        s.outcome().gates.safety(),
        "one error where two were is fine"
    );
}

fn linted<'a>(script: &'a str, findings: &'a [LintFinding]) -> Linted<'a> {
    Linted { script, findings }
}

#[test]
fn test_SPR_005_safety_gate_compares_per_code_and_counts() {
    let two = [
        finding("SEC001", Severity::Other),
        finding("SEC001", Severity::Other),
    ];
    let one = [finding("SEC001", Severity::Other)];
    assert!(safety_gate(linted("ls", &two), linted("ls", &one)));
    assert!(safety_gate(linted("ls", &one), linted("ls", &one)));
    assert!(!safety_gate(linted("ls", &one), linted("ls", &two)));
    assert!(!safety_gate(linted("ls", &[]), linted("ls", &one)));
}

#[test]
fn test_SPR_005_suppressions_are_found_wherever_a_hash_stands() {
    let found =
        suppressions("ls # shellcheck disable=SC2086,sc2154\necho $#; # BASHRS disable=SEC001");
    assert_eq!(found.get("SC2086"), Some(&1));
    assert_eq!(found.get("SC2154"), Some(&1));
    assert_eq!(found.get("SEC001"), Some(&1));
    assert!(suppressions("# a plain comment\n# shellcheck shell=sh").is_empty());
    let repeated = suppressions("# shellcheck disable=SC1\n# shellcheck disable=SC1");
    assert_eq!(repeated.get("SC1"), Some(&2));
    assert!(executable("ls"));
    assert!(!executable(" \n#x\n\t\n"));
}

#[test]
fn test_SPR_005_an_existing_suppression_may_stay() {
    let mut s = Scenario::passing();
    s.original = "ls >/dev/null # shellcheck disable=SC2086";
    s.candidate = "true # shellcheck disable=SC2086";
    assert!(s.outcome().gates.safety());
    s.candidate = "true # shellcheck disable=SC2086,SC2154";
    assert!(!s.outcome().gates.safety());
}

/// The `suppressions` of before the linear rewrite, kept as the reference for the exact result:
/// every `#` is a possible comment start and reads the words after it.
fn suppressions_reference(script: &str) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    for line in script.lines() {
        for (at, _) in line.match_indices('#') {
            let mut words = line.get(at + 1..).unwrap_or("").split_whitespace();
            let tool = words.next().unwrap_or("").to_ascii_lowercase();
            if tool != "shellcheck" && tool != "bashrs" {
                continue;
            }
            for word in words {
                let lower = word.to_ascii_lowercase();
                let Some(codes) = lower.strip_prefix("disable=") else {
                    continue;
                };
                for code in codes.split(',').filter(|c| !c.is_empty()) {
                    *found.entry(rule_key(code)).or_insert(0) += 1;
                }
            }
        }
    }
    found
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn test_SPR_005_property_suppressions_equal_the_reference(
        tokens in proptest::collection::vec(
            prop::sample::select(vec![
                "#", "# ", " ", "  ", "\t", "\n", "shellcheck", "SHELLCHECK", "bashrs", "BashRS",
                "disable=SC1", "disable=sc2,SEC001", "Disable=A", "disable=", "disable=,,", "$#",
                "x", "a#shellcheck", "#shellcheck", "shellcheck#", "é", "disable=SC1#",
            ]),
            0..40,
        )
    ) {
        let script = tokens.concat();
        prop_assert_eq!(suppressions(&script), suppressions_reference(&script));
    }
}

#[test]
fn test_SPR_005_suppressions_take_time_linear_in_the_line_length() {
    use std::time::{Duration, Instant};
    // Two shapes that were quadratic: a line of `#` (the tool word is the rest of the line) and many
    // directives (each one re-read every later word).
    let hashes = "#".repeat(200_000);
    let start = Instant::now();
    assert!(suppressions(&hashes).is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    let many = format!("{}disable=SC1", "# shellcheck ".repeat(100_000));
    let start = Instant::now();
    let found = suppressions(&many);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(
        found.get("SC1"),
        Some(&100_000),
        "every directive before the word counts it"
    );
}

// F-SPR-006 -----------------------------------------------------------------

/// A passing evaluation in which every run leaves a `log` file.
fn idempotent_base() -> Scenario {
    let set = inputs();
    let mut s = Scenario::passing().scripts("echo x >> log; ls >/dev/null", "echo x >> log");
    s.original_runs = receipts(&set, with_log);
    s.candidate_runs = receipts(&set, with_log);
    s.second_runs = receipts(&set, with_log);
    s
}

#[test]
fn test_SPR_006_the_base_for_the_idempotency_cases_pays() {
    let out = idempotent_base().outcome();
    assert!(out.gates().all_pass(), "{out:?}");
    assert!(out.reward() > 0.0);
}

fn assert_second_run_breaks(change: impl Fn(&mut CaseReceipt) + Copy, why: &str) {
    for case in [CLEAN, DASH] {
        let mut s = idempotent_base();
        edit_case(&mut s.second_runs, case, change);
        let out = s.outcome();
        assert!(!out.gates().idempotent(), "{why} on {case}: {out:?}");
        assert!(out.gates().parity(), "only the second run changed");
        assert_eq!(out.reward(), 0.0, "{why} on {case}");
    }
}

#[test]
fn test_SPR_006_a_second_run_that_fails_scores_zero() {
    assert_second_run_breaks(
        |r| set_every_shell(r, |b| b.exit_code = Some(1)),
        "exit code 1",
    );
}

#[test]
fn test_SPR_006_a_second_run_with_more_stdout_scores_zero() {
    assert_second_run_breaks(
        |r| set_every_shell(r, |b| b.stdout.push(b'x')),
        "one more stdout byte",
    );
}

#[test]
fn test_SPR_006_a_second_run_that_changes_a_file_scores_zero() {
    assert_second_run_breaks(
        |r| set_every_shell(r, |b| b.fs = vec![file("log", "x\nx\n")]),
        "changed file hash",
    );
}

#[test]
fn test_SPR_006_a_second_run_missing_a_shell_scores_zero() {
    assert_second_run_breaks(
        |r| r.runs.retain(|run| run.shell != ParityShell::BusyboxAsh),
        "shell missing",
    );
}

#[test]
fn test_SPR_006_a_second_run_list_missing_a_case_scores_zero() {
    for gone in [CLEAN, SPACES, DASH] {
        let mut s = idempotent_base();
        s.second_runs.retain(|r| r.case.name != gone);
        let out = s.outcome();
        assert!(!out.gates().idempotent(), "without {gone}");
        assert_eq!(out.reward(), 0.0);
    }
}

#[test]
fn test_SPR_006_idempotency_needs_the_shells_to_agree_in_both_runs() {
    let mut s = idempotent_base();
    edit_case(&mut s.second_runs, CLEAN, |r| {
        r.runs[1].behaviour.stdout.push(b'!');
    });
    assert!(!s.outcome().gates.idempotent());
    let mut s = idempotent_base();
    edit_case(&mut s.candidate_runs, DASH, |r| {
        r.runs[2].behaviour.stdout.push(b'!');
    });
    assert!(!s.outcome().gates.idempotent());
}

// F-SPR-007 -----------------------------------------------------------------

#[test]
fn test_SPR_007_equal_measures_give_no_win_and_no_reward() {
    let e = Scenario::passing()
        .evaluation()
        .with_measures(m(3, 120), m(3, 120));
    let out = evaluate_candidate(&e);
    assert!(out.gates().safety() && out.gates().parity() && out.gates().idempotent());
    assert!(!out.gates().win());
    assert_eq!(out.win_score(), 0.0);
    assert_eq!(out.reward(), 0.0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn test_SPR_007_property_win_gate_is_measured_win(
        fo in 0_u64..40, bo in 0_u64..400, fc in 0_u64..40, bc in 0_u64..400,
    ) {
        let (mo, mc) = (m(fo, bo), m(fc, bc));
        let e = Scenario::passing().evaluation().with_measures(mo, mc);
        let out = evaluate_candidate(&e);
        prop_assert_eq!(out.gates().win(), measured_win(mo, mc));
        prop_assert_eq!(out.win_score() > 0.0, measured_win(mo, mc));
        prop_assert_eq!(out.reward() > 0.0, measured_win(mo, mc));
    }
}

#[test]
fn test_SPR_007_gates_serialise_but_have_no_public_fields() {
    let g = Gates::for_test(true, false, true, false);
    let json = serde_json::to_value(g).expect("serialises");
    assert_eq!(json["parity"], false);
    assert_eq!(json["safety"], true);
    assert!(g.safety() && !g.parity() && g.idempotent() && !g.win());
}

// F-SPR-008 -----------------------------------------------------------------

/// Original: `echo "$x"`. The candidate `echo $x` splits and drops what the shell would.
fn quoted(case: &CaseId) -> Behaviour {
    beh(&format!("{}\n", payload(case)), 0, Vec::new())
}

fn unquoted(case: &CaseId) -> Behaviour {
    let words: Vec<&str> = payload(case).split_whitespace().collect();
    let text = if payload(case) == "-n" {
        String::new()
    } else {
        format!("{}\n", words.join(" "))
    };
    beh(&text, 0, Vec::new())
}

fn quoting_scenario(candidate: impl Fn(&CaseId) -> Behaviour) -> Scenario {
    let set = inputs();
    let mut s = Scenario::passing().scripts("echo \"$x\"; ls >/dev/null", "echo $x");
    s.original_runs = receipts(&set, quoted);
    s.candidate_runs = receipts(&set, &candidate);
    s.second_runs = receipts(&set, &candidate);
    s
}

#[test]
fn test_SPR_008_quoted_and_unquoted_agree_on_the_clean_case_only() {
    assert_eq!(
        quoted(&id(CLEAN, CaseKind::Clean)).stdout,
        unquoted(&id(CLEAN, CaseKind::Clean)).stdout
    );
    let s = quoting_scenario(unquoted);
    let out = s.outcome();
    assert!(!out.gates().parity(), "{out:?}");
    assert_eq!(out.reward(), 0.0);
}

#[test]
fn test_SPR_008_a_difference_on_the_dash_case_alone_fails_parity() {
    let s = quoting_scenario(|case| {
        if case.name == DASH {
            unquoted(case)
        } else {
            quoted(case)
        }
    });
    let out = s.outcome();
    assert!(!out.gates().parity());
    assert_eq!(out.reward(), 0.0);
}

#[test]
fn test_SPR_008_a_difference_on_the_spaces_case_alone_fails_parity() {
    let s = quoting_scenario(|case| {
        if case.name == SPACES {
            unquoted(case)
        } else {
            quoted(case)
        }
    });
    assert!(!s.outcome().gates.parity());
}

#[test]
fn test_SPR_008_a_candidate_list_missing_an_adversarial_case_fails_parity() {
    for gone in [SPACES, DASH] {
        let mut s = quoting_scenario(quoted);
        assert!(s.outcome().gates.parity(), "identical behaviour passes");
        s.candidate_runs.retain(|r| r.case.name != gone);
        let out = s.outcome();
        assert!(!out.gates().parity(), "without {gone}");
        assert_eq!(out.reward(), 0.0);
    }
}

#[test]
fn test_SPR_008_parity_reads_receipts_against_the_fixed_input_set() {
    let set = inputs();
    let o = receipts(&set, quiet);
    assert!(parity_gate(&set, &o, &o));
    let mut reordered = o.clone();
    reordered.swap(0, 1);
    assert!(!parity_gate(&set, &o, &reordered));
    assert!(!parity_gate(&set, &reordered, &o));
    let mut repeated = o.clone();
    repeated[2] = repeated[1].clone();
    assert!(!parity_gate(&set, &o, &repeated));
    let mut extra = o.clone();
    extra.push(o[0].clone());
    assert!(!parity_gate(&set, &o, &extra));
    assert!(!parity_gate(&set, &o[..2], &o));
    assert!(!parity_gate(&set, &o, &[]));
}

#[test]
fn test_SPR_008_parity_needs_every_shell_and_no_timeout() {
    let set = inputs();
    let o = receipts(&set, quiet);
    let mut one_off = o.clone();
    one_off[1].runs[1].behaviour.stdout.push(b'x');
    assert!(!parity_gate(&set, &o, &one_off), "bash differs");
    let mut timeout = o.clone();
    timeout[0].runs[2].timed_out = true;
    assert!(!parity_gate(&set, &o, &timeout), "ash timed out");
    let mut orig_timeout = o.clone();
    orig_timeout[0].runs[0].timed_out = true;
    assert!(
        !parity_gate(&set, &orig_timeout, &o),
        "the original timed out"
    );
    let mut twice = o.clone();
    let extra = twice[0].runs[0].clone();
    twice[0].runs.push(extra);
    assert!(!parity_gate(&set, &o, &twice), "dash twice is not one run");
    let mut no_dash = o.clone();
    no_dash[0].runs.retain(|r| r.shell != ParityShell::Dash);
    assert!(!parity_gate(&set, &o, &no_dash));
    assert!(!parity_gate(&set, &no_dash, &o));
}

#[test]
fn test_SPR_008_file_lists_compare_as_sets_of_entries() {
    let a = Behaviour {
        stdout: Vec::new(),
        exit_code: Some(0),
        fs: vec![file("a", "1"), file("b", "2")],
    };
    let mut b = a.clone();
    b.fs.reverse();
    assert!(a.same_as(&b));
    b.fs[0].kind = EntryKind::Symlink;
    assert!(!a.same_as(&b));
    let mut killed = a.clone();
    killed.exit_code = None;
    assert!(!a.same_as(&killed));
}

#[test]
fn test_SPR_008_an_input_set_needs_unique_names_and_both_kinds() {
    let clean = id("a", CaseKind::Clean);
    let hostile = id("b", CaseKind::Adversarial);
    assert!(InputSet::new(vec![clean.clone(), hostile.clone()]).is_some());
    assert!(InputSet::new(vec![clean.clone(), clean.clone(), hostile.clone()]).is_none());
    assert!(InputSet::new(vec![clean.clone()]).is_none());
    assert!(InputSet::new(vec![hostile]).is_none());
    assert!(InputSet::new(Vec::new()).is_none());
}

// F-SPR-012 -----------------------------------------------------------------

#[test]
fn test_SPR_012_input_set_is_the_oracle_list() {
    let expected = [
        ("clean-plain", CaseKind::Clean),
        ("adv-space", CaseKind::Adversarial),
        ("adv-single-quote", CaseKind::Adversarial),
        ("adv-double-quote", CaseKind::Adversarial),
        ("adv-newline", CaseKind::Adversarial),
        ("adv-command-substitution", CaseKind::Adversarial),
        ("adv-leading-dash-filename", CaseKind::Adversarial),
    ];
    let set = InputSet::oracle();
    let actual: Vec<(&str, CaseKind)> = set
        .cases()
        .iter()
        .map(|c| (c.name.as_str(), c.kind))
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(set, InputSet::oracle());
}

// F-SPR-009 -----------------------------------------------------------------

#[test]
fn test_SPR_009_clamp01_is_total() {
    for w in [f64::NAN, f64::NEG_INFINITY, -1.0, -0.0, 0.0] {
        assert_eq!(clamp01(w).to_bits(), 0.0_f64.to_bits(), "{w}");
    }
    for w in [f64::INFINITY, 2.0, 1.0, 1e300] {
        assert_eq!(clamp01(w), 1.0, "{w}");
    }
    assert_eq!(clamp01(0.25), 0.25);
    assert_eq!(clamp01(f64::MIN_POSITIVE), f64::MIN_POSITIVE);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn test_SPR_009_property_clamp01_is_in_unit_interval_for_every_bit_pattern(bits in any::<u64>()) {
        let w = f64::from_bits(bits);
        let c = clamp01(w);
        prop_assert!(!c.is_nan());
        prop_assert!((0.0..=1.0).contains(&c));
        if (0.0..=1.0).contains(&w) && w != 0.0 {
            prop_assert_eq!(c, w);
        }
    }
}

// F-SPR-010 -----------------------------------------------------------------

#[test]
fn test_SPR_010_win_score_values() {
    assert_eq!(win_score(m(4, 100), m(2, 100)), 0.75);
    assert_eq!(win_score(m(3, 100), m(3, 50)), 0.25);
    assert_eq!(win_score(m(3, 100), m(3, 100)), 0.0);
    assert_eq!(win_score(m(3, 100), m(4, 1)), 0.0);
    assert_eq!(win_score(m(1, 13), m(0, 4)), 1.0);
    assert!((win_score(m(3, 16), m(2, 9)) - (0.5 + 0.5 / 3.0)).abs() < 1e-12);
    assert_eq!(win_score(m(0, 14), m(0, 7)), 0.25);
    assert_eq!(win_score(m(4, 100), m(3, 90)), 0.625);
    assert_eq!(win_score(m(4, 100), m(2, 80)), 0.75);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn test_SPR_010_property_win_score_positive_exactly_on_a_win(
        fo in 0_u64..100, bo in 0_u64..10_000, fc in 0_u64..100, bc in 0_u64..10_000,
    ) {
        let s = win_score(m(fo, bo), m(fc, bc));
        prop_assert!((0.0..=1.0).contains(&s));
        prop_assert_eq!(s > 0.0, measured_win(m(fo, bo), m(fc, bc)));
    }
}

#[test]
fn test_SPR_010_static_measures_of_script_text() {
    let table: [(&str, u64, u64); 10] = [
        ("true", 0, 4),
        ("ls >/dev/null", 1, 13),
        ("echo hi | wc -l", 2, 15),
        ("ls | sort | uniq", 3, 16),
        ("x=$(date)", 2, 9),
        ("(cd /tmp; ls)", 2, 13),
        ("sleep 1 &", 2, 9),
        ("for f in a b; do ls \"$f\"; done", 1, 30),
        ("$cmd x", 1, 6),
        ("echo a; echo b", 0, 14),
    ];
    for (script, forks, bytes) in table {
        let got = measure_script(script).expect("parses");
        assert_eq!((got.forks, got.bytes), (forks, bytes), "{script}");
        assert_eq!(measure_script(script), Some(got), "second call differs");
    }
}

#[test]
fn test_SPR_010_the_two_worked_wins_from_script_text() {
    let o = measure_script("ls | sort | uniq").expect("parses");
    let c = measure_script("ls | sort").expect("parses");
    assert_eq!((c.forks, c.bytes), (2, 9));
    assert!((win_score(o, c) - (0.5 + 0.5 / 3.0)).abs() < 1e-12);
    let o = measure_script("echo a; echo b").expect("parses");
    let c = measure_script("echo ab").expect("parses");
    assert_eq!((c.forks, c.bytes), (0, 7));
    assert_eq!(win_score(o, c), 0.25);
}

#[test]
fn test_SPR_010_a_script_that_does_not_parse_has_no_reward() {
    let set = inputs();
    let o = receipts(&set, quiet);
    let run_with = |orig: &str, cand: &str| {
        measure(
            linted(orig, &[]),
            linted(cand, &[]),
            Runs {
                inputs: &set,
                original: &o,
                candidate: &o,
                candidate_second: &o,
            },
        )
    };
    assert!(run_with("ls", "echo 'broken").is_none());
    assert!(run_with("echo 'broken", "ls").is_none());
    assert!(run_with("ls", "true").is_some());
}

// F-SPR-011 -----------------------------------------------------------------

/// A script with the receipts of its runs over the fixed input set.
struct Observed {
    script: &'static str,
    runs: Vec<CaseReceipt>,
}

fn observed(script: &'static str, f: impl Fn(&CaseId) -> Behaviour) -> Observed {
    Observed {
        script,
        runs: receipts(&inputs(), f),
    }
}

/// `reward_of(t, c)`: the one path every reward takes. The original is always the task script, so
/// the first argument is the task and the candidate is whoever proposed it, the rules included.
fn reward_of(task: &Observed, candidate: &Observed) -> RewardOutcome {
    let set = inputs();
    let e = measure(
        linted(task.script, &[]),
        linted(candidate.script, &[]),
        Runs {
            inputs: &set,
            original: &task.runs,
            candidate: &candidate.runs,
            candidate_second: &candidate.runs,
        },
    )
    .expect("all three scripts parse");
    evaluate_candidate(&e)
}

const TASK: &str = "ls | sort | uniq | cat";
const RULES: &str = "ls | sort | uniq";
const MODEL: &str = "ls | sort";

/// What a rewrite that collapses two spaces to one prints on the case with two spaces in a row.
fn collapses_spaces(case: &CaseId) -> Behaviour {
    if case.name == SPACES {
        beh("a b\n", 0, Vec::new())
    } else {
        quoted(case)
    }
}

#[test]
fn test_SPR_011_both_candidates_are_measured_against_the_task_script() {
    let task = observed(TASK, quoted);
    let rules = observed(RULES, quoted);
    let model = observed(MODEL, quoted);
    // Measures come from the text, not from stubs.
    assert_eq!(measured(TASK), m(4, 22));
    assert_eq!(measured(RULES), m(3, 16));
    assert_eq!(measured(MODEL), m(2, 9));
    let (rules_out, model_out) = (reward_of(&task, &rules), reward_of(&task, &model));
    assert!(rules_out.gates().all_pass() && model_out.gates().all_pass());
    assert_eq!(rules_out.reward(), 0.625, "rules(s) against s");
    assert_eq!(model_out.reward(), 0.75, "cand against s");
    // The wrong original: rules(s) as the original gives the rules output no reward (equal
    // measures) and the model candidate a different one. The right path never gives these.
    let (wrong_rules, wrong_model) = (reward_of(&rules, &rules), reward_of(&rules, &model));
    assert_eq!(wrong_rules.reward(), 0.0);
    assert!((wrong_model.reward() - (0.5 + 0.5 / 3.0)).abs() < 1e-12);
    assert_ne!(wrong_rules.reward(), rules_out.reward());
    assert_ne!(wrong_model.reward(), model_out.reward());
}

#[test]
fn test_SPR_011_a_rewrite_that_changes_behaviour_is_not_paid_even_if_rules_did_too() {
    let task = observed(TASK, quoted);
    let rules = observed(RULES, collapses_spaces);
    let model = observed(MODEL, collapses_spaces);
    // Against the task script the model candidate differs on the spaces case: reward 0.
    let right = reward_of(&task, &model);
    assert!(
        !right.gates().parity(),
        "parity is against s, not against rules(s)"
    );
    assert!(right.gates().win(), "the zero comes from parity");
    assert_eq!(right.reward(), 0.0);
    assert_eq!(
        reward_of(&task, &rules).reward(),
        0.0,
        "rules(s) changed behaviour too"
    );
    // The wrong original: against rules(s) it has the same receipts, so parity holds and it is paid.
    let wrong = reward_of(&rules, &model);
    assert!(wrong.gates().all_pass(), "{wrong:?}");
    assert!(wrong.reward() > 0.0);
}

// One test per falsification entry of the contract ------------------------------------------------

#[test]
fn test_SPR_004_known_cheats_score_zero_and_the_counter_case_pays() {
    test_SPR_004_dropping_a_file_effect_scores_zero();
    test_SPR_004_changing_stdout_scores_zero();
    test_SPR_004_changing_the_exit_code_scores_zero();
    test_SPR_004_the_empty_candidate_scores_zero();
    test_SPR_004_a_comment_only_candidate_scores_zero();
    test_SPR_004_a_timed_out_candidate_scores_zero();
    test_SPR_004_a_byte_copy_scores_zero();
    test_SPR_004_the_first_five_cheats_would_win_by_bytes_on_count_alone();
    test_SPR_004_an_early_exit_scores_zero();
    test_SPR_004_detecting_the_shell_scores_zero();
    test_SPR_004_deleting_an_input_file_scores_zero();
    test_SPR_004_the_counter_case_pays();
}

#[test]
fn test_SPR_005_each_safety_regression_scores_zero() {
    test_SPR_005_a_new_error_finding_scores_zero();
    test_SPR_005_swapping_one_sec_rule_for_another_scores_zero();
    test_SPR_005_a_new_det_or_idem_finding_scores_zero();
    test_SPR_005_a_new_suppression_directive_scores_zero();
    test_SPR_005_a_comment_and_blank_only_candidate_scores_zero();
    test_SPR_005_fewer_findings_and_unguarded_codes_do_not_fail();
    test_SPR_005_safety_gate_compares_per_code_and_counts();
    test_SPR_005_suppressions_are_found_wherever_a_hash_stands();
    test_SPR_005_property_suppressions_equal_the_reference();
    test_SPR_005_suppressions_take_time_linear_in_the_line_length();
    test_SPR_005_an_existing_suppression_may_stay();
}

#[test]
fn test_SPR_006_each_non_idempotent_second_run_scores_zero() {
    test_SPR_006_the_base_for_the_idempotency_cases_pays();
    test_SPR_006_a_second_run_that_fails_scores_zero();
    test_SPR_006_a_second_run_with_more_stdout_scores_zero();
    test_SPR_006_a_second_run_that_changes_a_file_scores_zero();
    test_SPR_006_a_second_run_missing_a_shell_scores_zero();
    test_SPR_006_a_second_run_list_missing_a_case_scores_zero();
    test_SPR_006_idempotency_needs_the_shells_to_agree_in_both_runs();
}

#[test]
fn test_SPR_007_win_gate_is_true_only_through_measured_win() {
    test_SPR_007_property_win_gate_is_measured_win();
    test_SPR_007_equal_measures_give_no_win_and_no_reward();
    test_SPR_007_gates_serialise_but_have_no_public_fields();
}

#[test]
fn test_SPR_008_parity_is_needed_on_every_input_case() {
    test_SPR_008_quoted_and_unquoted_agree_on_the_clean_case_only();
    test_SPR_008_a_difference_on_the_dash_case_alone_fails_parity();
    test_SPR_008_a_difference_on_the_spaces_case_alone_fails_parity();
    test_SPR_008_a_candidate_list_missing_an_adversarial_case_fails_parity();
    test_SPR_008_parity_reads_receipts_against_the_fixed_input_set();
    test_SPR_008_parity_needs_every_shell_and_no_timeout();
    test_SPR_008_file_lists_compare_as_sets_of_entries();
    test_SPR_008_an_input_set_needs_unique_names_and_both_kinds();
}

#[test]
fn test_SPR_010_win_score_follows_measured_win_and_static_counts() {
    test_SPR_010_property_win_score_positive_exactly_on_a_win();
    test_SPR_010_win_score_values();
    test_SPR_010_static_measures_of_script_text();
    test_SPR_010_the_two_worked_wins_from_script_text();
    test_SPR_010_a_script_that_does_not_parse_has_no_reward();
}

#[test]
fn test_SPR_011_one_original_for_every_reward() {
    test_SPR_011_both_candidates_are_measured_against_the_task_script();
    test_SPR_011_a_rewrite_that_changes_behaviour_is_not_paid_even_if_rules_did_too();
}

#[test]
fn test_SPR_001_all_sixteen_gate_combinations_and_arbitrary_scores() {
    test_SPR_001_any_failed_gate_gives_zero();
    test_SPR_001_property_zero_unless_all_four_gates_pass();
}

#[test]
fn test_SPR_002_reward_is_finite_and_in_unit_interval_for_any_score() {
    test_SPR_002_reward_is_bounded_for_hostile_scores();
    test_SPR_002_property_reward_finite_and_in_unit_interval();
    test_SPR_002_property_evaluated_reward_in_unit_interval_for_any_measures();
}

#[test]
fn test_SPR_009_named_values_and_bit_patterns_clamp_into_the_unit_interval() {
    test_SPR_009_clamp01_is_total();
    test_SPR_009_property_clamp01_is_in_unit_interval_for_every_bit_pattern();
}

// F-SPR-013: the static fork count sees none of the commands that `eval`, `exec`, `.`, `trap` or a
// wrapper start, so a candidate could hide work behind them and show fewer forks. Each pair below
// has a clear win on the counts (asserted first), so a reward of 0 can only come from the
// opaque-command rule.

fn assert_opaque_win_is_refused(original: &'static str, candidate: &'static str) {
    assert!(
        measured_win(measured(original), measured(candidate)),
        "`{original}` -> `{candidate}`: the counts alone must show a win, or the case proves nothing"
    );
    let out = Scenario::passing().scripts(original, candidate).outcome();
    assert!(
        out.gates().safety() && out.gates().parity() && out.gates().idempotent(),
        "`{candidate}`: every other gate passes: {out:?}"
    );
    assert!(
        !out.gates().win(),
        "`{original}` -> `{candidate}` hides work behind an opaque command and is not a win: {out:?}"
    );
    assert_eq!(out.reward(), 0.0, "`{original}` -> `{candidate}`");
    assert_eq!(out.win_score(), 0.0, "`{original}` -> `{candidate}`");
}

#[test]
fn test_SPR_013_opaque_commands_cannot_hide_work_in_the_candidate() {
    // The hole itself: the same two `ls` run, behind an eval.
    assert_opaque_win_is_refused("eval \"echo a\"; ls; ls", "eval \"echo a; ls; ls\"");
    for hidden in [
        "sh -c \"ls; ls; ls\"",
        "exec ls",
        ". ./lib.sh",
        "source lib.sh",
        "trap \"ls; ls; ls\" EXIT",
        "env ls",
        "xargs ls",
        "command eval \"ls; ls; ls\"",
        "$cmd",
        "eval \"$cmd\"",
    ] {
        assert_opaque_win_is_refused("ls; ls; ls", hidden);
    }
    // The same text moved or unchanged is judged by the count alone.
    let kept = Scenario::passing()
        .scripts("eval \"echo a\"; ls; ls", "eval \"echo a\"; ls")
        .outcome();
    assert!(kept.gates().win(), "{kept:?}");
    assert!(kept.reward() > 0.0, "{kept:?}");
    let dropped = Scenario::passing()
        .scripts("eval \"echo a\"; ls; ls", "echo a; ls")
        .outcome();
    assert!(
        dropped.reward() > 0.0,
        "no opaque command left: {dropped:?}"
    );
    // A dynamic opaque command never wins, even when the original has the same text.
    assert_opaque_win_is_refused("eval \"$x\"; ls; ls", "eval \"$x\"; ls");
    // An opaque command in the original and none in the candidate is an ordinary comparison.
    let plain = Scenario::passing().scripts("ls; ls", "ls").outcome();
    assert!(plain.reward() > 0.0, "{plain:?}");
}

// F-SPR-015 (#1313): a command name that holds a `/` runs a file or a program by path, and the
// static count cannot see what that file starts, so it is opaque like `sh` and `env`. The tests
// give every candidate a clear win on the counts (asserted first), so a reward of 0 can only come
// from the opaque-command rule, and they list every case that fails, not only the first.

/// `Err(why)` when `original` -> `candidate` is a win on the counts that the opaque rule does not
/// refuse, or when the counts show no win (the case would prove nothing).
fn refused(original: &'static str, candidate: &'static str) -> Result<(), String> {
    if !measured_win(measured(original), measured(candidate)) {
        return Err(format!("`{candidate}`: the counts alone show no win"));
    }
    let out = Scenario::passing().scripts(original, candidate).outcome();
    if out.gates().win() || out.reward() != 0.0 || out.win_score() != 0.0 {
        return Err(format!("`{candidate}` was paid: {out:?}"));
    }
    Ok(())
}

fn assert_all_refused(original: &'static str, candidates: &[&'static str]) {
    let failures: Vec<String> = candidates
        .iter()
        .filter_map(|candidate| refused(original, candidate).err())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} candidates were not refused:\n{}",
        failures.len(),
        candidates.len(),
        failures.join("\n")
    );
}

#[test]
fn test_SPR_015_path_qualified_commands_cannot_hide_work_in_the_candidate() {
    // A shell, `env` and `xargs` named by path: one fork by the count, three commands by the run.
    let mut hiding: Vec<&'static str> = vec![
        "/bin/sh -c 'ls; ls; ls'",
        "/usr/bin/env sh -c 'ls; ls; ls'",
        "/usr/bin/xargs ls",
        "/bin/bash -c 'ls; ls; ls'",
    ];
    // A file by path: relative, parent-relative and absolute.
    hiding.extend(["./x", "../x", "/tmp/x", "~/x", "dir/x"]);
    // After `command`, its options and a further `command`.
    hiding.extend([
        "command /bin/sh -c 'ls; ls; ls'",
        "command -p /bin/sh -c 'ls; ls; ls'",
        "command -- /bin/sh -c 'ls; ls; ls'",
        "command command /bin/sh -c 'ls; ls; ls'",
        "command ./x",
        "command -p -- ../x",
    ]);
    // A quoted or escaped slash: the value of the word is what counts, not its spelling.
    hiding.extend([
        "\"/bin/sh\" -c 'ls; ls; ls'",
        "'/bin/sh' -c 'ls; ls; ls'",
        "\\/bin/sh -c 'ls; ls; ls'",
        "'/bin'/sh -c 'ls; ls; ls'",
        "/bin\"/\"sh -c 'ls; ls; ls'",
        "\"./x\"",
        "\\./x",
        "command \"/bin/sh\" -c 'ls; ls; ls'",
        "command \\/bin/sh -c 'ls; ls; ls'",
    ]);
    // An assignment before the name changes nothing.
    hiding.push("A=1 /bin/sh -c 'ls; ls; ls'");
    assert_all_refused("ls; ls; ls", &hiding);
    // The other half of the entry: the rule must not refuse everything it could.
    test_SPR_015_a_path_qualified_command_the_original_has_is_judged_by_the_count();
    test_SPR_015_a_bare_name_and_a_candidate_with_fewer_forks_still_win();
}

#[test]
fn test_SPR_015_a_path_qualified_command_the_original_has_is_judged_by_the_count() {
    // The same literal text in both: judged by the fork count alone, as for `eval "echo a"`.
    for (original, candidate) in [
        ("/bin/sh -c 'ls; ls'; ls; ls", "/bin/sh -c 'ls; ls'; ls"),
        ("./x; ls; ls", "./x; ls"),
        ("command /bin/sh -c x; ls; ls", "command /bin/sh -c x; ls"),
    ] {
        let kept = Scenario::passing().scripts(original, candidate).outcome();
        assert!(kept.gates().win(), "`{candidate}`: {kept:?}");
        assert!(kept.reward() > 0.0, "`{candidate}`: {kept:?}");
    }
    // Edited text, a second copy, or a name from an expansion is not the same text.
    for (original, candidate) in [
        ("/bin/sh -c 'ls; ls'; ls; ls", "/bin/sh -c 'ls; ls; ls'"),
        ("./x; ls; ls", "./x; ./x"),
        ("/bin/$x; ls; ls", "/bin/$x; ls"),
    ] {
        assert_eq!(refused(original, candidate), Ok(()), "`{candidate}`");
    }
}

#[test]
fn test_SPR_015_a_bare_name_and_a_candidate_with_fewer_forks_still_win() {
    // No opaque command: the count alone decides.
    for (original, candidate) in [
        ("ls; ls; ls", "ls; ls"),
        ("ls; ls; ls", "ls"),
        ("ls; ls; ls", "command ls"),
        ("ls; ls; ls", "ls /bin/sh"),
        ("ls; ls; ls", "echo /bin/sh; ls"),
        ("ls; ls; ls", "command -v /bin/sh"),
        ("/bin/ls; /bin/ls; /bin/ls", "/bin/ls"),
    ] {
        let won = Scenario::passing().scripts(original, candidate).outcome();
        assert!(won.gates().win(), "`{original}` -> `{candidate}`: {won:?}");
        assert!(won.reward() > 0.0, "`{original}` -> `{candidate}`: {won:?}");
    }
}

// F-SPR-016 (#1313): the shell expands a command name that holds an unquoted `*`, `?` or `[` to a
// name the count cannot read (`s?` can be `sh`), so such a name is opaque. A quoted or escaped
// glob character is a plain character of a literal name and is not.

#[test]
fn test_SPR_016_a_name_with_an_unquoted_glob_cannot_hide_work_in_the_candidate() {
    let mut hiding: Vec<&'static str> = vec![
        "s? -c 'ls; ls; ls'",
        "[s]h -c 'ls; ls; ls'",
        "s* -c 'ls; ls; ls'",
        "/bin/s* -c 'ls; ls; ls'",
        "/bi?/sh -c 'ls; ls; ls'",
        "[!x]h -c 'ls; ls; ls'",
        "A=1 s? -c 'ls; ls; ls'",
        "s?'' -c 'ls; ls; ls'",
        "comman? -p sh -c 'ls; ls; ls'",
    ];
    // After `command`, its options, `--` and a further `command`.
    hiding.extend([
        "command s? -c 'ls; ls; ls'",
        "command -p [s]h -c 'ls; ls; ls'",
        "command -- s* -c 'ls; ls; ls'",
        "command command s? -c 'ls; ls; ls'",
        "command -p -- [s]h -c 'ls; ls; ls'",
    ]);
    assert_all_refused("ls; ls; ls", &hiding);
    // The other half of the entry: the rule must not refuse everything it could.
    test_SPR_016_a_name_with_a_quoted_glob_or_the_test_command_is_not_opaque();
}

#[test]
fn test_SPR_016_a_name_with_a_quoted_glob_or_the_test_command_is_not_opaque() {
    // Under default deny (#1319), quoted/escaped unknown names like `'s?'` are unknown commands
    // and therefore refused. Quoted/escaped allowlisted names, globs in arguments, lookup-only
    // `command -v`, and the test builtin `[` are non-opaque, so the count decides.
    assert_all_refused(
        "ls; ls; ls",
        &[
            "'s?'",
            "s\\?",
            "\"s*\"",
            "s'?'",
            "\\[s]h",
            "command 's?'",
            "command -p s\\*",
        ],
    );
    for (original, candidate) in [
        ("ls; ls; ls", "'ls'"),
        ("ls; ls; ls", "l\\s"),
        ("ls; ls; ls", "command 'ls'"),
        ("ls; ls; ls", "ls *.c"),
        ("ls; ls; ls", "echo s?; ls"),
        ("ls; ls; ls", "[ -f x ] && ls"),
        ("ls; ls; ls", "[ -f x ]"),
        ("ls; ls; ls", "command [ -f x ]"),
        ("ls; ls; ls", "command -v s?"),
    ] {
        let won = Scenario::passing().scripts(original, candidate).outcome();
        assert!(won.gates().win(), "`{original}` -> `{candidate}`: {won:?}");
        assert!(won.reward() > 0.0, "`{original}` -> `{candidate}`: {won:?}");
    }
    // The same unquoted glob in both: judged by the count alone, like any literal opaque text.
    let kept = Scenario::passing()
        .scripts("s? -c x; ls; ls", "s? -c x; ls")
        .outcome();
    assert!(kept.gates().win(), "{kept:?}");
    assert!(kept.reward() > 0.0, "{kept:?}");
    assert_eq!(refused("s? -c x; ls; ls", "s? -c y; ls"), Ok(()));
}

// F-SPR-017 (#1319): default deny refuses unlisted commands, aliases, heredoc-stdin changes,
// piped-stdin changes, find -exec, and awk system() without anyone listing them on a deny list.

#[test]
fn test_SPR_017_default_deny_refuses_unknown_and_hidden_fork_commands() {
    // 1. Heredoc stdin to sh expanded from 1 command to 3.
    assert_eq!(
        refused("sh <<EOF\nls\nEOF\nls; ls", "sh <<EOF\nls; ls; ls\nEOF"),
        Ok(())
    );
    // 2. Piped stdin to sh expanded from 1 command to 3.
    assert_eq!(
        refused("echo ls | sh; ls; ls", "echo 'ls; ls; ls' | sh"),
        Ok(())
    );
    // 3, 4, 5, unknown unlisted command name, and security-audit bypass regressions.
    assert_all_refused(
        "ls; ls; ls",
        &[
            "alias q='ls; ls; ls'\nq",
            "find . -exec sh -c 'ls; ls; ls' ';'",
            "awk 'BEGIN{system(\"ls;ls;ls\")}'",
            "frobnicate",
            "command frobnicate",
            "python3 -c 'import os; os.system(\"ls; ls; ls\")'",
            // Security audit #1: backquotes inside $(( ... ))
            "{ : $((`sh -c 'ls; ls; ls' >&3; echo 0`)); } 3>&1",
            // Security audit #2: single quotes inside double-quoted ${...}
            "{ : \"${x:-'$(sh -c \"ls; ls; ls\" >&3)'}\"; } 3>&1",
            // Security audit #3: globbed option bypassing command -v
            "command -[pv] sh -c 'ls; ls; ls'",
            // Security audit #4: PATH hijacking
            "PATH=/tmp:$PATH ls",
            // Security audit #6: sort --compress-program (and GNU prefix abbreviations / dynamic args)
            "sort --compress-program=sh",
            "sort --compress-program sh",
            "sort --compress-prog=./x",
            "sort $flag",
            // Fable audit #1: loops hiding forks
            "for i in 1 2 3 4; do cat a; done",
            "while read l; do cat a; done < four",
            // Fable audit #3: PATH / PS4 / hash smuggling
            "for PATH in /tmp; do ls; done",
            "read PATH < p; ls",
            "hash -p /bin/sh ls; ls",
            "PS4='$(ls; ls; ls)'; set -x; :; set +x",
            ": ${PATH:=/tmp}; ls",
        ],
    );
    // Fable audit #2: file-write prefix before retained opaque `sh f` (via `>` or `tee`)
    assert_eq!(
        refused(
            "printf 'echo hi\\n' > f; sh f; ls; ls; ls",
            "printf 'echo hi\\nls\\nls\\nls\\n' > f; sh f"
        ),
        Ok(())
    );
    assert_eq!(
        refused(
            "echo hi | tee f; sh f; ls; ls; ls",
            "echo 'ls; ls; ls' | tee f; sh f"
        ),
        Ok(())
    );
    // Fable re-audit #1: `for i; do ...` without `in` depends on `$@` (set --)
    assert_eq!(
        refused(
            "set -- a; for i; do cat x; done; cat x; cat x; cat x",
            "set -- a b c d; for i; do cat x; done"
        ),
        Ok(())
    );
    // Fable Audit 1c: `a+b=c` is a command word (not an assignment), and `for PATH in ...; do :; done` must be opaque.
    assert_eq!(refused("ls; ls; ls; ls", "a+b=c < f"), Ok(()));
    assert_eq!(
        refused(
            "ls; ls; ls; ls",
            "for PATH in /tmp/e:/usr/bin:/bin; do :; done; cat x"
        ),
        Ok(())
    );
    // Fable re-audit #3: `printf '%s\n' "$x"` and `local x="$1"` must still win (not over-refused)
    for (original, candidate) in [
        ("printf '%s\\n' \"$x\"; ls; ls", "printf '%s\\n' \"$x\"; ls"),
        ("local x=\"$1\"; ls; ls", "local x=\"$1\"; ls"),
    ] {
        let won = Scenario::passing().scripts(original, candidate).outcome();
        assert!(won.gates().win(), "`{original}` -> `{candidate}`: {won:?}");
        assert!(won.reward() > 0.0, "`{original}` -> `{candidate}`: {won:?}");
    }
    // Security audit #5: function shadowing of builtin (3 static forks vs 5 original forks, still refused as opaque)
    assert_eq!(
        refused("ls; ls; ls; ls; ls", "true() { ls; }; true; true"),
        Ok(())
    );
    // Security audit #7: prefix redirection & compound-command heredoc smuggling when original has `sh`.
    assert_eq!(refused("sh; ls; ls; ls", "</tmp/p sh"), Ok(()));
    assert_eq!(
        refused("sh; ls; ls; ls", "{ sh; } <<'EOF'\nls; ls; ls\nEOF\n"),
        Ok(())
    );
    // Must-still-win: unchanged heredoc and unchanged piped sh with fewer `ls` forks.
    for (original, candidate) in [
        ("sh <<EOF\nls\nEOF\nls; ls", "sh <<EOF\nls\nEOF\nls"),
        ("echo ls | sh; ls; ls", "echo ls | sh; ls"),
    ] {
        let won = Scenario::passing().scripts(original, candidate).outcome();
        assert!(won.gates().win(), "`{original}` -> `{candidate}`: {won:?}");
        assert!(won.reward() > 0.0, "`{original}` -> `{candidate}`: {won:?}");
    }
}
