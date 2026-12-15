# shellcheck parity: recorded expectations (RA-1, bashrs#635)

Records what the pinned shellcheck says over `corpus/*.sh` and replays it, instead of hand-written expectations.

- `PIN`: the shellcheck version this corpus is recorded against (`0.8.0`). A different version is UNMEASURED (exit 2), never a pass.
- `record.sh`: runs shellcheck over the corpus and writes `expected.tsv` (`file<TAB>SC-code<TAB>count`).
- `replay.sh`: runs shellcheck again and prints `SCxxxx matched N/M` per rule. Exits non-zero on any mismatch or any new finding.
- `selftest.sh`: plants a wrong expectation, a dropped one, and a bashrs stub that prints nothing for one file; the replay must fail on each.
- bashrs (#1104): `replay.sh` also runs `bashrs lint --format json` over the corpus (SC-codes only) and prints `bashrs SCxxxx matched N/M` against the same recording. `BASHRS` names the binary (default: `bashrs` on PATH; UNMEASURED, exit 2, when it is not runnable). Every (file, rule) where bashrs differs from the recording must be in `known-diffs.tsv`, or the replay fails; a known row that no longer differs also fails.

Run: `BASHRS=/path/to/bashrs bash tests/shellcheck-parity/replay.sh` then `BASHRS=/path/to/bashrs bash tests/shellcheck-parity/selftest.sh`.
Build the binary with `cargo build -p bashrs`; the path is `target/debug/bashrs` under `CARGO_TARGET_DIR`.
Not wired into CI (no CI or gate change in this PR).

`known-diffs.tsv` rows are accepted differences, one ticket each (RA-3). `replay.sh` checks the line below against its own row count and fails when they differ.

known-diffs: 4
