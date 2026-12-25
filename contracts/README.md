# Provable Contracts

Popperian falsification contracts for bashrs. Each YAML defines claims
that are tested by the corresponding `*_contract_tests.rs` file.

## Contract → Test Mapping

| Contract | Tests | Domain |
|----------|-------|--------|
| transpiler-core-v1.yaml | transpiler_core_contract_tests.rs | Determinism, POSIX, safety |
| encoder-roundtrip-v1.yaml | encoder_roundtrip_contract_tests.rs | Escape/injection prevention |
| parser-soundness-v1.yaml | parser_soundness_contract_tests.rs | Lex/parse/AST correctness |
| linter-security-rules-v1.yaml | linter_security_contract_tests.rs | SEC001-008 |
| linter-det-idem-v1.yaml | linter_det_idem_contract_tests.rs | DET001-004, IDEM001-003 |
| linter-docker-make-v1.yaml | linter_docker_make_contract_tests.rs | DOCKER/MAKE rules |
| purification-pipeline-v1.yaml | purification_contract_tests.rs | Purify invariants |
| oracle-classify-v1.yaml | `bashrs-oracle` lib tests, `classify_commands` lib tests (F-ORC-001..006) | The error oracle answers with the class that most trees vote for and its share; seven Lean theorems about the model (GH-1423) |
| purify-corpus-v1.yaml | `corpus::purify_corpus` and `corpus::purify_real` lib tests (F-PCORPUS-001..005) | Every script of the purify corpus does the same after `purify`, or is refused as expected; real scripts are purified but never run (GH-1362) |
| purify-showcase-v1.yaml | `bashrs-showcase` lib tests, `showcase` lib tests (F-PSHOW-001..006) | The browser page shows what `purify` does, with a reason for every change (GH-1361) |
| property-invariants-v1.yaml | property_falsification_tests.rs | Universal properties (proptest) |
| transpiler-stdlib-v1.yaml | transpile_stdlib_tests.rs | Stdlib function emission |
| linter-coverage-v1.yaml | linter_coverage_contract_tests.rs | Rule coverage per format (GAP-4) |
| linter-lexer-context-v1.yaml | rash/src/linter/lexer_context_tests.rs | Lexer-context false positives: $(( )), nested quoting, heredoc bodies, escaped backticks, Makefile comments, printf formats (PMAT-248, GH-235/237/241/242/252/255/258/261) |
| corpus-registry-v1.yaml | corpus_registry_contract_tests.rs | Corpus is present, whole, and not filler (PMAT-245, #284) |
| training-config-v1.yaml | `corpus::training_config` lib tests (F-TC-001..008) | Training config derives from counts; tests no longer walk the corpus (PMAT-245, CI run 34368312280) |
| corpus-derived-generators-v1.yaml | `corpus::{model_card,ssc_report,contract_validation,baselines}` lib tests (F-CDG-001..007) | Corpus-derived generators take an injected registry; unit tests use tier-1, never the full corpus (PMAT-247) |
| dogfood-selflint-v1.yaml | rash/tests/dogfood_selflint_gate.rs (F-DOG-001..005) | Gate S: bashrs on its own tracked scripts with a per-file error ratchet; unmeasured is a failure (PMAT-263, quorum D4) |
| lint-triage-v1.yaml | bashrs-oracle/tests/lint_triage_contract_tests.rs (F-LT-001..005 and F-LT-010 enforced; F-LT-011..014 pending, one ticket each) | Lint-triage model: feature extraction is deterministic, bounded and total; the model is advisory and stays out of the default build (GH-1221, GH-1222, GH-1223) |
| format-layout-v1.yaml | `bash_quality::source_format` lib tests (F-FMT-001..004) | `bashrs format` changes the layout of a script and nothing else (GH-1358) |
| action-outputs-v1.yaml | `gate_allowlist::output_tests` lib tests (F-ACTOUT-001..009) | Every output that a step names and the allowlist marks is declared in the contract, and a gate step names none (GH-1099, GH-1129) |

## Running

```sh
make test-contracts       # Run all 120 falsification tests
make validate-contracts   # Tests + inventory dashboard
```

## Adding Contracts

1. Add YAML to `provable-contracts/contracts/`
2. Symlink: `ln -s ../provable-contracts/contracts/NAME.yaml contracts/`
3. Write `rash/tests/NAME_contract_tests.rs`
4. Add to `make test-contracts` target in Makefile
