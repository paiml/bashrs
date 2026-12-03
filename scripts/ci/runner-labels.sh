#!/usr/bin/env bash
# Runner-label checker for .github/workflows. Thin wrapper: the rule lives in
# tests/runner_labels.rs, which parses each workflow as YAML and decides on resolved values.
# Runs the real-tree case: no pull_request job on clean-room, every PR sovereign-ci call
# passes runs_on off clean-room, and the release jobs keep clean-room.
set -eu
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
exec nice -n 10 cargo test -j 8 -p bashrs-specs --test runner_labels -- real_tree_passes --exact
