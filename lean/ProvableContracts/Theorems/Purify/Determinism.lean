import ProvableContracts.Theorems.Purify.Model

/-!
Determinism of the purifier MODEL (see `Model.lean`: the model of a subset, not the Rust code).
-/

namespace ProvableContracts.Purify

theorem hasNonDet_purifyWord (w : Word) : (purifyWord w).hasNonDet = false := by
  induction w with
  | lit cs => simp [purifyWord, Word.hasNonDet]
  | var n =>
    by_cases h : isNonDet n = true <;> simp [purifyWord, h, Word.hasNonDet]
  | cat a b iha ihb => simp [purifyWord, Word.hasNonDet, iha, ihb]

theorem hasNonDet_purifyCmd (n : String) (args : List Word) :
    (purifyCmd n args).any Word.hasNonDet = false := by
  unfold purifyCmd mkdirArgs rmArgs
  by_cases h1 : n = "mkdir"
  · by_cases h2 : (args.map purifyWord).any (hasFlag 'p') = true <;>
      simp [h1, h2, hasNonDet_purifyWord, Word.hasNonDet]
  · by_cases h3 : n = "rm"
    · by_cases h4 : args.any (hasFlag 'f') = true <;>
        simp [h3, h4, hasNonDet_purifyWord, Word.hasNonDet]
    · simp [h1, h3, hasNonDet_purifyWord]

theorem hasNonDet_purifyStmt (s : Stmt) : (purifyStmt s).hasNonDet = false := by
  induction s with
  | cmd n args => simp [purifyStmt, Stmt.hasNonDet, hasNonDet_purifyCmd]
  | andList l r ihl ihr => simp [purifyStmt, Stmt.hasNonDet, ihl, ihr]

/-- Determinism of the model purifier: for every script, the output holds no reference to
RANDOM, SECONDS, BASHPID or PPID. (`purify` is a total function, so equal inputs give equal outputs
by construction; the content of the statement is the absence of the non-deterministic constructs.) -/
theorem purify_deterministic (script : List Stmt) : Deterministic (purify script) := by
  unfold Deterministic purify
  induction script with
  | nil => simp
  | cons s rest ih => simp [List.any_cons, hasNonDet_purifyStmt, ih]

/-- Witness that the model is not vacuous: `$RANDOM` is replaced by the literal `0`. -/
theorem purify_random_witness :
    purify [.cmd "echo" [.var "RANDOM"]] = [.cmd "echo" [.lit ['0']]] := by
  decide

/-- Witness: the input holds a non-deterministic construct and the output does not. -/
theorem purify_random_removed_witness :
    ([Stmt.cmd "echo" [.var "RANDOM"]].any Stmt.hasNonDet = true) ∧
      Deterministic (purify [.cmd "echo" [.var "RANDOM"]]) := by
  exact ⟨by decide, purify_deterministic _⟩

end ProvableContracts.Purify
