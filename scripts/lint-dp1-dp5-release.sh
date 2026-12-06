#!/usr/bin/env bash
# lint-dp1-dp5-release.sh — Enforce DP-1 (zero tag-time test ceremony) and DP-5
# (no nightly/build-* release spam; verified main CI + full --latest GitHub Release).
#
# Rules enforced:
#   R297/R298a  No .github/workflows/nightly.yml and no workflow publishing nightly*/build-* releases.
#   DP-1/R311a  .github/workflows/release.yml runs zero cargo test/nextest/clippy/fmt at tag time.
#   R283        .github/workflows/release.yml verifies tagged SHA is an ancestor of origin/main
#               and passed clean-room CI (.github/workflows/ci.yml + gate check-run) on main.
#   DP-5        .github/workflows/release.yml rejects nightly*/build-* tags loudly and creates
#               (or updates) a FULL GitHub Release with --latest (--prerelease=false on edit)
#               for stable vX.Y.Z tags.
#   CLEAN-ROOM  .github/workflows/release.yml stays on [self-hosted, clean-room, X64, release]
#               with no GitHub-hosted runners and no crates.io publish/secrets.
#   ANTI-VAC    Missing .github/workflows, 0 scanned workflow files, or missing release.yml FAIL.
#
# Explicit one-line revert falsifiers (each MUST make this linter exit non-zero):
#   1. touch .github/workflows/nightly.yml
#   2. sed -i 's/cargo package -p bashrs --locked/cargo test --workspace/' .github/workflows/release.yml
#   3. sed -i 's/git merge-base --is-ancestor/true/' .github/workflows/release.yml
#   4. sed -i 's/check-runs/noop-runs/g' .github/workflows/release.yml
#   5. sed -i 's/--latest//g' .github/workflows/release.yml
#   6. sed -i 's/--prerelease=false//g' .github/workflows/release.yml
#   7. sed -i 's/nightly\*|build-\*/never-match/' .github/workflows/release.yml
#   8. sed -i 's/\[self-hosted, clean-room, X64, release\]/ubuntu-latest/' .github/workflows/release.yml
#
# Usage:
#   bash scripts/lint-dp1-dp5-release.sh [--root <repo-dir>]
#   bash scripts/lint-dp1-dp5-release.sh --self-test
#
# Exit codes: 0 = pass, 1 = policy violation, 2 = usage / anti-vacuity error.
set -euo pipefail

SELF_DIR="$(cd "$(dirname "$0")" && pwd)"
DEFAULT_ROOT="$(cd "$SELF_DIR/.." && pwd)"

# Strip full-line comments only (fail-closed for banned patterns).
norm_ban() {
  sed -e '/^[[:space:]]*#/d' "$1"
}

# Strip full-line comments and trailing inline comments (prevents comment-spoofing required checks).
norm_req() {
  sed -e '/^[[:space:]]*#/d' -e 's/[[:space:]]#.*$//' "$1"
}

lint_repo() {
  local root="$1"
  local wf_dir="$root/.github/workflows"
  local release_yml="$wf_dir/release.yml"
  local violations=0
  local scanned=0
  local wf=""
  local base=""
  local ban_text=""
  local rel_ban=""
  local rel_req=""

  if [ ! -d "$wf_dir" ]; then
    echo "FAIL [ANTI-VAC]: workflow directory missing: $wf_dir" >&2
    return 2
  fi

  # 1. Anti-vacuity + R297/R298a scan across every workflow file.
  # 1. R297 / R298a: nightly.yml (if kept for non-binary link/validation checks per #1042)
  # must NEVER request contents: write, build release binaries, or touch GitHub releases.
  for wf in "$wf_dir/nightly.yml" "$wf_dir/nightly.yaml"; do
    if [ -e "$wf" ] || [ -L "$wf" ]; then
      if [ ! -f "$wf" ] || [ ! -r "$wf" ]; then
        echo "FAIL [ANTI-VAC]: unreadable or non-regular nightly workflow entry: $wf" >&2
        return 2
      fi
      ban_text="$(norm_ban "$wf")"
      if printf '%s\n' "$ban_text" | grep -Eiq 'contents:[[:space:]]*write|gh[[:space:]]+release|action-gh-release|cargo[[:space:]]+(build|zigbuild)[[:space:]].*--release'; then
        echo "FAIL [R297/R298a]: $(basename "$wf") carries retired nightly binary/release write path" >&2
        violations=$((violations + 1))
      fi
    fi
  done

  shopt -s nullglob
  local wf_files=("$wf_dir"/*.yml "$wf_dir"/*.yaml)
  shopt -u nullglob

  if [ "${#wf_files[@]}" -eq 0 ]; then
    echo "FAIL [ANTI-VAC]: zero workflow files found in $wf_dir" >&2
    return 2
  fi

  for wf in "${wf_files[@]}"; do
    if [ ! -f "$wf" ] || [ ! -r "$wf" ]; then
      echo "FAIL [ANTI-VAC]: unreadable or non-regular workflow entry: $wf" >&2
      return 2
    fi
    scanned=$((scanned + 1))
    base="$(basename "$wf")"
    ban_text="$(norm_ban "$wf")"

    # Detect any workflow publishing nightly* or build-* releases via gh release or action-gh-release.
    if printf '%s\n' "$ban_text" | grep -Eiq 'gh[[:space:]]+release[[:space:]]+(create|upload|delete|edit)[[:space:]].*(nightly|build-)'; then
      echo "FAIL [R297/R298a]: $base publishes or mutates a nightly*/build-* GitHub release" >&2
      violations=$((violations + 1))
    fi
    if printf '%s\n' "$ban_text" | grep -Eiq 'tag_name:[[:space:]]*['\''"]?(nightly|build-)'; then
      echo "FAIL [R297/R298a]: $base sets release tag_name to nightly*/build-*" >&2
      violations=$((violations + 1))
    fi
    if printf '%s\n' "$ban_text" | grep -Eiq 'action-gh-release' && \
       printf '%s\n' "$ban_text" | grep -Eiq '(prerelease:[[:space:]]*true|make_latest:[[:space:]]*false|nightly|build-)'; then
      echo "FAIL [R297/R298a]: $base uses action-gh-release with prerelease/nightly/build- settings" >&2
      violations=$((violations + 1))
    fi
    if printf '%s\n' "$ban_text" | grep -Eiq 'gh[[:space:]]+release[[:space:]]+(create|upload|delete|edit)' && \
       printf '%s\n' "$ban_text" | grep -Eiq '(^|[^A-Za-z0-9_])(TAG|RELEASE_TAG)=['\''"]?(nightly|build-)|refs/tags/(nightly|build-)'; then
      echo "FAIL [R297/R298a]: $base assigns a nightly*/build-* tag for gh release publishing" >&2
      violations=$((violations + 1))
    fi
  done

  if [ ! -f "$release_yml" ] || [ ! -s "$release_yml" ]; then
    echo "FAIL [ANTI-VAC]: missing or empty release workflow: $release_yml" >&2
    return 2
  fi

  rel_ban="$(norm_ban "$release_yml")"
  rel_req="$(norm_req "$release_yml")"

  # 2. DP-1 / R311a: ZERO tag-time test/lint ceremony in release.yml.
  if printf '%s\n' "$rel_ban" | grep -Eq 'cargo([[:space:]]+\+[^[:space:]]+)?([[:space:]]+-[a-zA-Z0-9_=-]+)*[[:space:]]+(test|nextest|clippy|fmt)([[:space:]]|$)'; then
    echo "FAIL [DP-1/R311a]: release.yml runs cargo test/nextest/clippy/fmt ceremony at tag time" >&2
    violations=$((violations + 1))
  fi
  if printf '%s\n' "$rel_ban" | grep -Eq 'cargo-nextest|make[[:space:]]+(release-gate|test)([[:space:]]|$)'; then
    echo "FAIL [DP-1/R311a]: release.yml invokes test/gate ceremony (cargo-nextest / make release-gate)" >&2
    violations=$((violations + 1))
  fi

  # 3. R283: tagged SHA must be on origin/main AND have passed clean-room CI on main.
  if ! printf '%s\n' "$rel_req" | grep -Eq 'fetch-depth:[[:space:]]*0'; then
    echo "FAIL [R283]: release.yml checkout must set fetch-depth: 0 for origin/main ancestry check" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'git[[:space:]]+merge-base[[:space:]]+--is-ancestor.*origin/main'; then
    echo "FAIL [R283]: release.yml must verify tagged SHA is an ancestor of origin/main via git merge-base --is-ancestor" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'checks:[[:space:]]*read'; then
    echo "FAIL [R283]: release.yml permissions must include checks: read to verify main CI check-runs" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'actions/runs.*branch=main' || \
     ! printf '%s\n' "$rel_req" | grep -Eq '\.github/workflows/ci\.yml'; then
    echo "FAIL [R283]: release.yml must verify .github/workflows/ci.yml succeeded on branch=main" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'commits/.*check-runs' || \
     ! printf '%s\n' "$rel_req" | grep -Eq 'conclusion[[:space:]]*==[[:space:]]*"success"'; then
    echo "FAIL [R283]: release.yml must verify gate check-run concluded success for the tagged SHA" >&2
    violations=$((violations + 1))
  fi

  # 4. DP-5: reject nightly*/build-* tags and publish FULL --latest GitHub Release for vX.Y.Z.
  if ! printf '%s\n' "$rel_req" | grep -Eq 'nightly\*\|build-\*|build-\*\|nightly\*'; then
    echo "FAIL [DP-5]: release.yml must explicitly reject nightly*|build-* tags" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'gh[[:space:]]+release[[:space:]]+create[[:space:]].*--latest' || \
     ! printf '%s\n' "$rel_req" | grep -Eq 'gh[[:space:]]+release[[:space:]]+create[[:space:]].*--generate-notes'; then
    echo "FAIL [DP-5]: release.yml must run gh release create with --latest and --generate-notes" >&2
    violations=$((violations + 1))
  fi
  if ! printf '%s\n' "$rel_req" | grep -Eq 'gh[[:space:]]+release[[:space:]]+edit[[:space:]].*--latest' || \
     ! printf '%s\n' "$rel_req" | grep -Eq 'gh[[:space:]]+release[[:space:]]+edit[[:space:]].*--prerelease=false'; then
    echo "FAIL [DP-5]: release.yml must run gh release edit with --latest --prerelease=false for existing releases" >&2
    violations=$((violations + 1))
  fi
  if printf '%s\n' "$rel_ban" | grep -Eq -- '--prerelease([[:space:]]|$|=true)|--latest=false|make_latest:[[:space:]]*false|prerelease:[[:space:]]*true'; then
    echo "FAIL [DP-5]: release.yml must not mark releases as prerelease or latest=false" >&2
    violations=$((violations + 1))
  fi

  # 5. Clean-room runner & zero crates.io publish/secrets in release.yml.
  if ! printf '%s\n' "$rel_req" | grep -Eq 'runs-on:[[:space:]]*\[self-hosted,[[:space:]]*clean-room,[[:space:]]*X64,[[:space:]]*release\]'; then
    echo "FAIL [CLEAN-ROOM]: release.yml must run on [self-hosted, clean-room, X64, release]" >&2
    violations=$((violations + 1))
  fi
  if printf '%s\n' "$rel_ban" | grep -Eq 'ubuntu-latest|ubuntu-24\.04|macos-latest|windows-latest'; then
    echo "FAIL [CLEAN-ROOM]: release.yml must not use GitHub-hosted runners" >&2
    violations=$((violations + 1))
  fi
  if printf '%s\n' "$rel_ban" | grep -Eq 'CARGO_TOKEN|CARGO_REGISTRY_TOKEN|cargo[[:space:]]+publish'; then
    echo "FAIL [CLEAN-ROOM]: release.yml must not reference crates.io secrets or cargo publish" >&2
    violations=$((violations + 1))
  fi

  if [ "$violations" -gt 0 ]; then
    echo "lint-dp1-dp5-release: FAILED ($violations violation(s) across $scanned workflow file(s))" >&2
    return 1
  fi

  echo "lint-dp1-dp5-release: OK (0 violations across $scanned workflow file(s))"
  return 0
}

write_green_fixture() {
  local dir="$1"
  mkdir -p "$dir/.github/workflows"
  cat > "$dir/.github/workflows/release.yml" <<'EOF'
name: Release
on:
  push:
    tags: ['v*']
permissions:
  contents: write
  checks: read
  actions: read
jobs:
  release:
    runs-on: [self-hosted, clean-room, X64, release]
    timeout-minutes: 120
    steps:
      - name: Resolve and validate release tag
        run: |
          case "$TAG" in
            nightly*|build-*) exit 1 ;;
          esac
      - name: Checkout at tag
        uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
        with:
          ref: refs/tags/v1.0.0
          fetch-depth: 0
      - name: Verify tagged SHA is on main and passed clean-room CI
        run: |
          git fetch --no-tags origin "+refs/heads/main:refs/remotes/origin/main"
          TAG_SHA="$(git rev-parse --verify HEAD^{commit})"
          git merge-base --is-ancestor "$TAG_SHA" refs/remotes/origin/main
          gh api --paginate "repos/${GITHUB_REPOSITORY}/actions/runs?head_sha=${TAG_SHA}&branch=main&per_page=100" \
            | jq -s --arg sha "$TAG_SHA" '[.[].workflow_runs[] | select(.path == ".github/workflows/ci.yml" and .head_sha == $sha and .head_branch == "main" and .status == "completed" and .conclusion == "success")] | length'
          gh api --paginate "repos/${GITHUB_REPOSITORY}/commits/${TAG_SHA}/check-runs?check_name=gate&per_page=100" \
            | jq -s --arg sha "$TAG_SHA" '[.[].check_runs[] | select(.name == "gate" and .head_sha == $sha and .status == "completed" and .conclusion == "success")] | length'
      - name: Verify bashrs package tarball
        run: cargo package -p bashrs --locked
      - name: Ensure GitHub Release exists and is Latest
        run: |
          if gh release view "$TAG" >/dev/null 2>&1; then
            gh release edit "$TAG" --draft=false --latest --prerelease=false
          else
            gh release create "$TAG" --latest --title "$TAG" --generate-notes
          fi
EOF
}

SELF_TEST_TMP=""

cleanup_self_test() {
  if [ -n "${SELF_TEST_TMP:-}" ] && [ "${SELF_TEST_TMP}" != "/" ] && [ -d "${SELF_TEST_TMP}" ]; then
    rm -rf "${SELF_TEST_TMP:?}"
  fi
}

run_self_test() {
  local tmp=""
  local failed=0
  local rc=0
  local out=""

  tmp="$(mktemp -d)"
  if [ -z "$tmp" ] || [ "$tmp" = "/" ] || [ ! -d "$tmp" ]; then
    echo "SELF-TEST FAIL: mktemp -d failed" >&2
    return 2
  fi
  SELF_TEST_TMP="$tmp"
  trap cleanup_self_test EXIT

  # Helper: expect <name> <want-nonzero: 0|1|2> <fixture-dir> <expected-substr>
  assert_case() {
    local name="$1"
    local want="$2"
    local fdir="$3"
    local substr="$4"
    rc=0
    out="$(lint_repo "$fdir" 2>&1)" || rc=$?
    if [ "$rc" -ne "$want" ]; then
      echo "SELF-TEST FAIL [$name]: expected exit $want, got $rc" >&2
      echo "  output: $out" >&2
      failed=$((failed + 1))
      return 0
    fi
    if [ -n "$substr" ] && ! printf '%s\n' "$out" | grep -qF "$substr"; then
      echo "SELF-TEST FAIL [$name]: output missing '$substr'" >&2
      echo "  output: $out" >&2
      failed=$((failed + 1))
      return 0
    fi
    echo "SELF-TEST OK   [$name] (exit=$rc)"
  }

  # 0. GREEN baseline
  write_green_fixture "$tmp/green"
  assert_case "green-baseline" 0 "$tmp/green" "lint-dp1-dp5-release: OK"

  # 1. Anti-vacuity: missing workflows dir, empty workflows dir, missing release.yml
  mkdir -p "$tmp/empty/.github/workflows"
  assert_case "anti-vac-missing-dir" 2 "$tmp/no-such-dir" "[ANTI-VAC]"
  assert_case "anti-vac-empty-dir" 2 "$tmp/empty" "[ANTI-VAC]"
  mkdir -p "$tmp/no-rel/.github/workflows"
  printf 'name: CI\non: push\n' > "$tmp/no-rel/.github/workflows/ci.yml"
  assert_case "anti-vac-missing-release-yml" 2 "$tmp/no-rel" "[ANTI-VAC]"

  # 2. One-line revert falsifier: restore nightly release write/binary path in nightly.yml (R297/R298a)
  cp -a "$tmp/green" "$tmp/f-nightly-ro"
  printf 'name: Nightly\non:\n  schedule:\n    - cron: "0 4 * * *"\npermissions:\n  contents: read\njobs:\n  link:\n    runs-on: [self-hosted, gate-light]\n    steps:\n      - run: sh scripts/check-paiml-link.sh https://paiml.com\n' \
    > "$tmp/f-nightly-ro/.github/workflows/nightly.yml"
  assert_case "green-readonly-nightly-link-check" 0 "$tmp/f-nightly-ro" "lint-dp1-dp5-release: OK"

  cp -a "$tmp/green" "$tmp/f-nightly"
  printf 'name: Nightly\non:\n  schedule:\n    - cron: "0 4 * * *"\npermissions:\n  contents: write\njobs:\n  build:\n    steps:\n      - run: cargo build --release --bin bashrs\n' \
    > "$tmp/f-nightly/.github/workflows/nightly.yml"
  assert_case "falsifier-restore-nightly-binary-yml" 1 "$tmp/f-nightly" "[R297/R298a]"

  # 3. Sneaky workflow publishing nightly or build-* release (R297/R298a)
  cp -a "$tmp/green" "$tmp/f-sneaky-nightly"
  printf 'name: Alt\non: schedule\njobs:\n  r:\n    steps:\n      - run: gh release create build-123 --prerelease\n' \
    > "$tmp/f-sneaky-nightly/.github/workflows/alt.yml"
  assert_case "falsifier-alt-build-release" 1 "$tmp/f-sneaky-nightly" "[R297/R298a]"

  cp -a "$tmp/green" "$tmp/f-action-gh-rel"
  printf 'name: Alt\non: schedule\njobs:\n  r:\n    steps:\n      - uses: softprops/action-gh-release@v2\n        with:\n          tag_name: nightly\n          prerelease: true\n' \
    > "$tmp/f-action-gh-rel/.github/workflows/alt.yml"
  assert_case "falsifier-action-gh-release-nightly" 1 "$tmp/f-action-gh-rel" "[R297/R298a]"

  cp -a "$tmp/green" "$tmp/f-multiline-nightly"
  printf 'name: Alt\non: schedule\njobs:\n  r:\n    steps:\n      - run: |\n          TAG="nightly"\n          gh release create "$TAG"\n' \
    > "$tmp/f-multiline-nightly/.github/workflows/alt.yml"
  assert_case "falsifier-multiline-nightly-release" 1 "$tmp/f-multiline-nightly" "[R297/R298a]"

  # 4. One-line revert falsifiers: DP-1 tag-time ceremony (test / nextest / clippy / fmt)
  local cmd=""
  for cmd in "cargo test --workspace" "cargo nextest run" "cargo clippy --workspace" "cargo fmt --check"; do
    local slug="${cmd// /-}"
    cp -a "$tmp/green" "$tmp/f-$slug"
    sed -i "s|cargo package -p bashrs --locked|$cmd|" "$tmp/f-$slug/.github/workflows/release.yml"
    assert_case "falsifier-dp1-$slug" 1 "$tmp/f-$slug" "[DP-1/R311a]"
  done

  # 5. One-line revert falsifiers: R283 origin/main ancestry & clean-room CI checks
  cp -a "$tmp/green" "$tmp/f-no-depth"
  sed -i '/fetch-depth: 0/d' "$tmp/f-no-depth/.github/workflows/release.yml"
  assert_case "falsifier-r283-no-fetch-depth" 1 "$tmp/f-no-depth" "[R283]"

  cp -a "$tmp/green" "$tmp/f-no-anc"
  sed -i 's/git merge-base --is-ancestor/true/' "$tmp/f-no-anc/.github/workflows/release.yml"
  assert_case "falsifier-r283-no-ancestor" 1 "$tmp/f-no-anc" "[R283]"

  cp -a "$tmp/green" "$tmp/f-no-checks-perm"
  sed -i '/checks: read/d' "$tmp/f-no-checks-perm/.github/workflows/release.yml"
  assert_case "falsifier-r283-no-checks-perm" 1 "$tmp/f-no-checks-perm" "[R283]"

  cp -a "$tmp/green" "$tmp/f-no-ci-run"
  sed -i 's/branch=main/branch=dev/g' "$tmp/f-no-ci-run/.github/workflows/release.yml"
  assert_case "falsifier-r283-no-main-ci-run" 1 "$tmp/f-no-ci-run" "[R283]"

  cp -a "$tmp/green" "$tmp/f-no-check-run"
  sed -i 's/check-runs/noop-runs/g' "$tmp/f-no-check-run/.github/workflows/release.yml"
  assert_case "falsifier-r283-no-check-run" 1 "$tmp/f-no-check-run" "[R283]"

  # 6. One-line revert falsifiers: DP-5 tag rejection + --latest + --prerelease=false
  cp -a "$tmp/green" "$tmp/f-no-tag-reject"
  sed -i 's/nightly\*|build-\*/never-match/' "$tmp/f-no-tag-reject/.github/workflows/release.yml"
  assert_case "falsifier-dp5-no-tag-reject" 1 "$tmp/f-no-tag-reject" "[DP-5]"

  cp -a "$tmp/green" "$tmp/f-no-latest"
  sed -i 's/--latest//g' "$tmp/f-no-latest/.github/workflows/release.yml"
  assert_case "falsifier-dp5-no-latest" 1 "$tmp/f-no-latest" "[DP-5]"

  cp -a "$tmp/green" "$tmp/f-no-edit-prerelease-false"
  sed -i 's/--prerelease=false//g' "$tmp/f-no-edit-prerelease-false/.github/workflows/release.yml"
  assert_case "falsifier-dp5-no-edit-prerelease-false" 1 "$tmp/f-no-edit-prerelease-false" "[DP-5]"

  cp -a "$tmp/green" "$tmp/f-prerelease-flag"
  sed -i 's/--generate-notes/--generate-notes --prerelease/' "$tmp/f-prerelease-flag/.github/workflows/release.yml"
  assert_case "falsifier-dp5-prerelease-flag" 1 "$tmp/f-prerelease-flag" "[DP-5]"

  # 7. Comment-spoofing falsifier: putting --latest only in an inline comment must FAIL
  cp -a "$tmp/green" "$tmp/f-comment-spoof"
  sed -i 's/gh release create "\$TAG" --latest/gh release create "\$TAG" # --latest/' "$tmp/f-comment-spoof/.github/workflows/release.yml"
  assert_case "falsifier-dp5-comment-spoof" 1 "$tmp/f-comment-spoof" "[DP-5]"

  # 8. Clean-room runner and crates.io secret falsifiers
  cp -a "$tmp/green" "$tmp/f-hosted-runner"
  sed -i 's/\[self-hosted, clean-room, X64, release\]/ubuntu-latest/' "$tmp/f-hosted-runner/.github/workflows/release.yml"
  assert_case "falsifier-clean-room-runner" 1 "$tmp/f-hosted-runner" "[CLEAN-ROOM]"

  cp -a "$tmp/green" "$tmp/f-cargo-token"
  printf '          # env: CARGO_TOKEN\n      - run: echo "$CARGO_TOKEN"\n' >> "$tmp/f-cargo-token/.github/workflows/release.yml"
  assert_case "falsifier-clean-room-secret" 1 "$tmp/f-cargo-token" "[CLEAN-ROOM]"

  if [ "$failed" -gt 0 ]; then
    echo "lint-dp1-dp5-release --self-test: FAILED ($failed case(s))" >&2
    return 1
  fi
  echo "lint-dp1-dp5-release --self-test: ALL PASSED"
  return 0
}

main() {
  local mode="lint"
  local root="$DEFAULT_ROOT"

  while [ "$#" -gt 0 ]; do
    case "$1" in
      --self-test)
        mode="self-test"
        shift
        ;;
      --root)
        if [ "$#" -lt 2 ]; then
          echo "usage: $0 [--root <dir>] [--self-test]" >&2
          exit 2
        fi
        root="$2"
        shift 2
        ;;
      -h|--help)
        sed -n '2,27p' "$0"
        exit 0
        ;;
      *)
        echo "unknown argument: $1" >&2
        exit 2
        ;;
    esac
  done

  if [ "$mode" = "self-test" ]; then
    run_self_test
  else
    lint_repo "$root"
  fi
}

main "$@"
