#!/usr/bin/env bash
# Runner-label rule test (make runner-labels-test). Thin wrapper: every planted fixture and
# every finding from review rounds runs as a Rust test in tests/runner_labels.rs, plus the
# real-tree case. Fixtures are parsed as YAML; decisions are made on resolved values.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
exec nice -n 10 cargo test -j 8 -p bashrs-specs --test runner_labels
