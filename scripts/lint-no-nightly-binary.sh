#!/usr/bin/env bash
# lint-no-nightly-binary.sh — falsifier banning stale nightly binary release publishing
# (Noah R297/R298).
#
# Scans `.github/workflows/` and `scripts/` under a repository root and fails if any file
# re-introduces nightly binary release publishing or the stale hard-requirement claim:
#   - `gh release (create|upload|edit|delete) ... nightly`
#   - `tag_name: nightly` (GitHub Release actions such as softprops/action-gh-release)
#   - `nightly binary built is hard requirement`
#
# Usage:
#   scripts/lint-no-nightly-binary.sh [--root DIR]
#   scripts/lint-no-nightly-binary.sh --self-test
#
# Exit codes:
#   0  clean (at least 1 workflow scanned, 0 violations)
#   1  violation found (or self-test failed)
#   2  usage error, missing workflow directory, unreadable file, or anti-vacuity (0 files)
set -euo pipefail

SELF_BASENAME="lint-no-nightly-binary.sh"
SELF_TEST_TMP=""

cleanup_self_test() {
  if [ -n "$SELF_TEST_TMP" ] && [ -d "$SELF_TEST_TMP" ]; then
    rm -rf "${SELF_TEST_TMP:?}"
  fi
}

usage() {
  echo "usage: $0 [--root DIR] | --self-test" >&2
  exit 2
}

scan_file() {
  local file="$1"
  if [ ! -f "$file" ] || [ ! -r "$file" ]; then
    echo "lint-no-nightly-binary: cannot read file: $file" >&2
    return 2
  fi

  awk -v file="$file" '
    BEGIN { bad = 0 }
    {
      low = tolower($0)
      if (low ~ /nightly[ \t]+binary[ \t]+built[ \t]+is[ \t]+hard[ \t]+requirement/) {
        printf "FAIL %s:%d: stale nightly-binary hard-requirement claim\n", file, NR > "/dev/stderr"
        bad = 1
      }
      if (low ~ /^[ \t]*#/) {
        next
      }
      if (low ~ /gh[ \t]+release[ \t]+(create|upload|edit|delete)([ \t]|$).*nightly/) {
        printf "FAIL %s:%d: nightly binary gh release command is banned (R297/R298)\n", file, NR > "/dev/stderr"
        bad = 1
      }
      if (low ~ /tag_name:[ \t]*["\047]?nightly["\047]?([ \t]|$|#)/) {
        printf "FAIL %s:%d: nightly release tag_name is banned (R297/R298)\n", file, NR > "/dev/stderr"
        bad = 1
      }
    }
    END { exit bad }
  ' "$file"
}

scan_root() {
  local root="$1"
  local wf_dir="$root/.github/workflows"
  local scripts_dir="$root/scripts"
  local wf_scanned=0
  local script_scanned=0
  local violations=0
  local rc=0
  local f=""
  local base=""

  if [ ! -d "$wf_dir" ]; then
    echo "lint-no-nightly-binary: workflows directory not found: $wf_dir" >&2
    return 2
  fi

  while IFS= read -r f; do
    [ -n "$f" ] || continue
    wf_scanned=$((wf_scanned + 1))
    rc=0
    scan_file "$f" || rc=$?
    if [ "$rc" -eq 2 ]; then
      return 2
    elif [ "$rc" -ne 0 ]; then
      violations=$((violations + 1))
    fi
  done < <(find "$wf_dir" -maxdepth 1 \( -type f -o -type l \) \( -name '*.yml' -o -name '*.yaml' \) | LC_ALL=C sort)

  if [ "$wf_scanned" -eq 0 ]; then
    echo "lint-no-nightly-binary: anti-vacuity failure: 0 workflow files found in $wf_dir" >&2
    return 2
  fi

  if [ -d "$scripts_dir" ]; then
    while IFS= read -r f; do
      [ -n "$f" ] || continue
      base="$(basename "$f")"
      if [ "$base" = "$SELF_BASENAME" ]; then
        continue
      fi
      script_scanned=$((script_scanned + 1))
      rc=0
      scan_file "$f" || rc=$?
      if [ "$rc" -eq 2 ]; then
        return 2
      elif [ "$rc" -ne 0 ]; then
        violations=$((violations + 1))
      fi
    done < <(find "$scripts_dir" -type f | LC_ALL=C sort)
  fi

  echo "lint-no-nightly-binary: scanned $wf_scanned workflow(s) and $script_scanned script(s), $violations failing file(s)"
  if [ "$violations" -gt 0 ]; then
    return 1
  fi
  return 0
}

run_self_test() {
  local failures=0
  local rc=0

  SELF_TEST_TMP="$(mktemp -d)"
  if [ -z "$SELF_TEST_TMP" ] || [ ! -d "$SELF_TEST_TMP" ]; then
    echo "self-test: failed to create temporary directory" >&2
    return 2
  fi
  trap cleanup_self_test EXIT

  assert_case() {
    local name="$1"
    local want="$2"
    local target="$3"
    rc=0
    scan_root "$target" >/dev/null 2>&1 || rc=$?
    if [ "$rc" -ne "$want" ]; then
      echo "FAIL self-test [$name]: expected exit $want, got $rc" >&2
      failures=$((failures + 1))
    else
      echo "PASS self-test [$name]: exit $rc"
    fi
  }

  # 1. Clean tree (includes tagged binary-release.yml + nightly link validation) -> exit 0
  mkdir -p "$SELF_TEST_TMP/clean/.github/workflows" "$SELF_TEST_TMP/clean/scripts"
  cat > "$SELF_TEST_TMP/clean/.github/workflows/nightly.yml" <<'EOF'
name: Nightly
on:
  schedule:
    - cron: '0 4 * * *'
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - run: echo "ok"
EOF
  cat > "$SELF_TEST_TMP/clean/.github/workflows/binary-release.yml" <<'EOF'
name: Binary Release
on:
  release:
    types: [published]
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: gh release upload "$TAG" archive.tar.gz
EOF
  printf '#!/usr/bin/env bash\necho ok\n' > "$SELF_TEST_TMP/clean/scripts/ok.sh"
  assert_case "clean-tree-passes" 0 "$SELF_TEST_TMP/clean"

  # 2. gh release create nightly -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-create/.github/workflows"
  printf 'jobs:\n  r:\n    steps:\n      - run: gh release create nightly artifacts/*\n' \
    > "$SELF_TEST_TMP/bad-create/.github/workflows/nightly.yml"
  assert_case "bad-gh-release-create" 1 "$SELF_TEST_TMP/bad-create"

  # 3. gh release upload nightly -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-upload/.github/workflows"
  printf 'jobs:\n  r:\n    steps:\n      - run: gh release upload nightly bashrs.tar.gz --clobber\n' \
    > "$SELF_TEST_TMP/bad-upload/.github/workflows/nightly.yml"
  assert_case "bad-gh-release-upload" 1 "$SELF_TEST_TMP/bad-upload"

  # 4. gh release edit nightly -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-edit/.github/workflows"
  printf 'jobs:\n  r:\n    steps:\n      - run: gh release edit nightly --prerelease\n' \
    > "$SELF_TEST_TMP/bad-edit/.github/workflows/nightly.yml"
  assert_case "bad-gh-release-edit" 1 "$SELF_TEST_TMP/bad-edit"

  # 5. gh release delete nightly -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-delete/.github/workflows"
  printf 'jobs:\n  r:\n    steps:\n      - run: gh release delete nightly --yes --cleanup-tag\n' \
    > "$SELF_TEST_TMP/bad-delete/.github/workflows/nightly.yml"
  assert_case "bad-gh-release-delete" 1 "$SELF_TEST_TMP/bad-delete"

  # 6. softprops/action-gh-release tag_name: nightly -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-tag/.github/workflows"
  printf 'jobs:\n  r:\n    steps:\n      - uses: softprops/action-gh-release@v3\n        with:\n          tag_name: nightly\n' \
    > "$SELF_TEST_TMP/bad-tag/.github/workflows/nightly.yml"
  assert_case "bad-tag-name-nightly" 1 "$SELF_TEST_TMP/bad-tag"

  # 7. Stale hard-requirement claim in scripts/ -> exit 1
  mkdir -p "$SELF_TEST_TMP/bad-req/.github/workflows" "$SELF_TEST_TMP/bad-req/scripts"
  printf 'name: CI\non: push\n' > "$SELF_TEST_TMP/bad-req/.github/workflows/ci.yml"
  printf '#!/usr/bin/env bash\n# nightly binary built is hard requirement\n' \
    > "$SELF_TEST_TMP/bad-req/scripts/check.sh"
  assert_case "bad-hard-requirement-script" 1 "$SELF_TEST_TMP/bad-req"

  # 8. Anti-vacuity: empty .github/workflows/ -> exit 2
  mkdir -p "$SELF_TEST_TMP/empty/.github/workflows"
  assert_case "anti-vacuity-zero-workflows" 2 "$SELF_TEST_TMP/empty"

  # 9. Missing .github/workflows/ -> exit 2
  mkdir -p "$SELF_TEST_TMP/missing"
  assert_case "missing-workflows-dir" 2 "$SELF_TEST_TMP/missing"

  cleanup_self_test
  trap - EXIT

  if [ "$failures" -ne 0 ]; then
    echo "lint-no-nightly-binary: self-test FAILED ($failures case(s))" >&2
    return 1
  fi
  echo "lint-no-nightly-binary: all 9 self-test cases passed"
  return 0
}

main() {
  local mode="scan"
  local root=""

  while [ $# -gt 0 ]; do
    case "$1" in
      --self-test)
        mode="self-test"
        shift
        ;;
      --root)
        [ $# -ge 2 ] || usage
        root="$2"
        shift 2
        ;;
      -h|--help)
        usage
        ;;
      *)
        echo "lint-no-nightly-binary: unknown argument: $1" >&2
        usage
        ;;
    esac
  done

  if [ "$mode" = "self-test" ]; then
    run_self_test
    return $?
  fi

  if [ -z "$root" ]; then
    root="$(cd "$(dirname "$0")/.." && pwd)"
  fi

  scan_root "$root"
}

main "$@"
