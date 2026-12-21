# Archived per-ticket contracts

These 103 files were generated once from `.pmat-work/<ticket>/contract.json`
(2026-04-08 and 2026-09-11) and lived in `contracts/work/`. Each is a
`kind: schema` stub with generic claims and no equation bound to code. No gate
read them, and `pv score` gave each 0.25, which pulled the mean for
`contracts/` down to 0.34 while the 19 real contracts averaged 0.85.

They were moved here on 2026-12-20 (#1239, list posted on #1231) so that
`pv lint contracts` and `pv score contracts` measure only contracts that are
enforced. The per-ticket source of truth is still `.pmat-work/<ticket>/contract.json`.

Nothing reads this directory. Do not move a file back into `contracts/`
unless it is rewritten to meet the score floor there.
