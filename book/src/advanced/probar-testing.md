# Probar Testing Integration

Three commands look at a shell script or a playbook without running anything. The second part of this page describes how the browser tests of bashrs use Probar.

| Command | What it does |
|---------|--------------|
| `bashrs simulate` | Finds patterns in a script that differ from run to run |
| `bashrs mutate` | Counts the places in a script that a mutation test could change |
| `bashrs playbook` | Prints the version, the machine and the first state of a playbook file |

## `bashrs simulate` - Find Non-Deterministic Patterns

```bash
bashrs simulate script.sh
```

It searches the script, without its comments, for `$RANDOM`, `$$`, `$PPID`, `$(date`, `` `date `` and `mktemp`, and prints how many it found. The script is not run. The exit status is 0 also when there are such patterns, so in CI read `is_deterministic` from the JSON:

```bash
bashrs simulate script.sh --format json | jq -e .is_deterministic
```

### Options

- `--format <FORMAT>` - `human` (default), `json`, or `trace`, which lists the scanned lines
- `--trace` - Also print the steps of the scan
- `--verify` - Has no effect on the result: it adds a line that says that the script was not run
- `--seed <N>`, `--mock-externals` - Have no effect, because the script is not run

To replace such patterns, use [`bashrs purify`](../concepts/purification.md).

## `bashrs mutate` - Count Possible Mutations

```bash
bashrs mutate script.sh
```

It counts the places that a mutation test could change, such as a condition, an exit status or a string. No mutant is written or run, so there is no kill rate.

### Options

- `--count <N>` - How many of them to count at most (default: 10)
- `--show-survivors` - List the places. It works with the `human` format only
- `--format <FORMAT>` - `human` (default), `json` or `csv`
- `--config <FILE>` - Has no effect yet
- `-o, --output <DIR>` - Refused, because no mutant files are written

## `bashrs playbook` - Read a Playbook File

```bash
bashrs playbook install.playbook.yaml
```

A playbook describes a state machine:

```yaml
version: "1.0"
machine:
  id: "installer"
  initial: "uninstalled"
```

The command prints the version, the machine and its first state. It fails if the file has neither a version nor a machine. It does not check the YAML, the states or the steps yet, and it cannot run a step.

### Options

- `--run` - Refused without `--dry-run`, because no step can be run yet
- `--dry-run` - Prints the same as without it, marked as a dry run
- `--format <FORMAT>` - `human` (default), `json` or `junit`
- `--verbose` - Print the first state once more

---

## WASM + LLM Testing with Probar

The Shell Safety Classifier WASM app uses Probar for all browser and LLM correctness testing. This replaces Playwright entirely with pure Rust tests.

### Three-Layer Test Strategy

| Layer | Purpose | Browser? | Runs |
|-------|---------|----------|------|
| **Logic** | WASM correctness, LLM determinism | No (wasmtime) | Every commit |
| **Browser** | Cross-browser, IndexedDB, WebGPU | Yes (Docker/CDP) | Pre-release |
| **Performance** | Latency budgets, memory limits | No (wasmtime) | Every commit |

### Layer 1: Logic Tests (No Browser)

Test LLM correctness directly via wasmtime -- no browser overhead:

```rust,ignore
use jugar_probar::Assertion;

#[test]
fn test_classifier_wasm_deterministic() {
    let wasm = load_codebert_wasm();
    let input = "#!/bin/sh\necho hello";
    let r1 = wasm.call_classify(input);
    let r2 = wasm.call_classify(input);
    assert_eq!(r1.label, r2.label);
    assert!((r1.confidence - r2.confidence).abs() < 1e-6,
        "Classification must be deterministic");
}

#[test]
fn test_classifier_wasm_logits_sum_to_one() {
    let wasm = load_codebert_wasm();
    let logits = wasm.call_classify_raw("echo test");
    let sum: f32 = logits.probs.iter().sum();
    let assertion = Assertion::in_range(sum as f64, 0.999, 1.001);
    assert!(assertion.passed, "Softmax output must sum to 1.0");
}
```

### Layer 2: Docker Cross-Browser Tests

Validate Chrome, Firefox, and WebKit via Probar's Docker runner:

```rust,ignore
use probar::docker::{ParallelRunner, Browser};

#[test]
fn test_shell_safety_cross_browser() {
    let mut runner = ParallelRunner::builder()
        .browsers(&Browser::all())
        .tests(&["tests/probar_shell_safety.rs"])
        .build()
        .expect("Parallel runner");

    runner.simulate_run().expect("Run");
    assert!(runner.all_passed());
}
```

### Layer 3: Performance Benchmarks

Hard latency budgets that fail automatically on regression:

```rust
#[test]
fn test_linter_wasm_latency_under_10ms() {
    let wasm = load_bashrs_wasm();
    let input = "eval $x\nmkdir /tmp/test";

    let start = Instant::now();
    for _ in 0..100 {
        let _ = wasm.call_lint(input);
    }
    let avg = start.elapsed() / 100;
    assert!(avg < Duration::from_millis(10));
}

#[test]
fn test_classifier_wasm_inference_under_500ms() {
    let wasm = load_codebert_wasm();
    let start = Instant::now();
    for _ in 0..10 {
        let _ = wasm.call_classify("eval $x");
    }
    let avg = start.elapsed() / 10;
    assert!(avg < Duration::from_millis(500));
}
```

### LLM-Specific Probar Assertions

Beyond standard WASM testing, verify LLM-specific properties:

| Property | What It Tests |
|----------|--------------|
| Numerical stability | No NaN/Inf in any embedding |
| Calibration | High-confidence (>0.9) predictions >85% accurate |
| Monotonicity | Adding unsafe code doesn't decrease risk score |
| Consistency | Similar scripts get similar scores |
| Reference parity | WASM output matches native within 1% |

### Probar vs Playwright for LLM Testing

| Capability | Playwright | Probar |
|------------|-----------|--------|
| WASM state | Black box (DOM only) | Direct memory access |
| LLM internals | Cannot inspect | Verify embeddings, logits, weights |
| Determinism | Non-deterministic | Fully deterministic |
| Per-test overhead | ~500ms | ~10ms |
| CI | Node.js + browser | `cargo test` |

See the [SSC v11 spec](https://github.com/paiml/bashrs/blob/main/docs/specifications/shell-safety-inference.md) Section 8.4 for the complete Probar test suite.

---

## See Also

- [CLI Commands Reference](../reference/cli.md)
- [Shell Safety Classifier](./shell-safety-classifier.md)
- [Property Testing](./property-testing.md)
- [Mutation Testing](./mutation-testing.md)
- [PMAT Integration](./pmat-integration.md)
