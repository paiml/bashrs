# NEXT (w-wr-bashrs-1)

## Done
- #1020 -> PR #1024 (C2 no-network help test), MERGED.
- #1027 -> PR #1029 (RA-2a observe_script), MERGED 10:05Z by fleet app.
- #1032 -> PR #1036 (RA-2b equivalence_run), MERGED.

## Current
- Nothing open in my branches. Worktree on feat/ra2b-equivalence-run (merged).

## Next three
1. #1021 (RA-2 sandbox runner remainder of #850). RA-2a/RA-2b cover most of it; check what is left before filing.
2. #845 (comply: UG-10h flag verdicts become script comply rules). Likely large; split into one-PR slices under the #681 epic.
3. #687 is skipped: needs a major curve25519-dalek bump (owned by another writer; see claims file).

## Blockers
- cargo is refused on this host (cargo-memcap). Tests run in CI only; no local clippy or test run.
- Lane reviews (non-author PASS) not yet obtained for #1036; merges so far were done by the fleet app.
