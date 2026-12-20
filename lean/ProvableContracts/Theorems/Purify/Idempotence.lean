import ProvableContracts.Theorems.Purify.Model
import ProvableContracts.Theorems.Purify.Determinism

/-!
Idempotence of the purifier MODEL (see `Model.lean`: the model of a subset, not the Rust code).
-/

namespace ProvableContracts.Purify

theorem purifyWord_idem (w : Word) : purifyWord (purifyWord w) = purifyWord w := by
  induction w with
  | lit cs => simp [purifyWord]
  | var n =>
    by_cases h : isNonDet n = true
    · simp [purifyWord, h]
    · simp [purifyWord, h]
  | cat a b iha ihb => simp [purifyWord, iha, ihb]

theorem map_purifyWord_idem (args : List Word) :
    (args.map purifyWord).map purifyWord = args.map purifyWord := by
  induction args with
  | nil => simp
  | cons a rest ih => simp [purifyWord_idem, ih]

theorem hasFlag_purifyWord (c : Char) (w : Word) : hasFlag c (purifyWord w) = hasFlag c w := by
  induction w with
  | lit cs => simp [purifyWord]
  | var n =>
    by_cases h : isNonDet n = true
    · simp [purifyWord, h, hasFlag]
    · simp [purifyWord, h, hasFlag]
  | cat a b iha ihb => simp [purifyWord, hasFlag]

theorem any_hasFlag_map_purifyWord (c : Char) (args : List Word) :
    (args.map purifyWord).any (hasFlag c) = args.any (hasFlag c) := by
  induction args with
  | nil => simp
  | cons a rest ih => simp [List.any_cons, hasFlag_purifyWord, ih]

theorem hasFlag_dash (c : Char) : hasFlag c (.lit ['-', c]) = true := by
  simp [hasFlag]

theorem mkdirArgs_idem (args : List Word) : mkdirArgs (mkdirArgs args) = mkdirArgs args := by
  by_cases h : (args.map purifyWord).any (hasFlag 'p') = true
  · have e1 : mkdirArgs args = args.map purifyWord := by
      unfold mkdirArgs; rw [if_pos h]
    rw [e1]
    have h' : ((args.map purifyWord).map purifyWord).any (hasFlag 'p') = true := by
      rw [map_purifyWord_idem]; exact h
    unfold mkdirArgs
    rw [if_pos h', map_purifyWord_idem]
  · have e1 : mkdirArgs args = Word.lit ['-', 'p'] :: args.map purifyWord := by
      unfold mkdirArgs; rw [if_neg h]
    rw [e1]
    have h' : ((Word.lit ['-', 'p'] :: args.map purifyWord).map purifyWord).any
        (hasFlag 'p') = true := by
      simp [purifyWord, hasFlag]
    unfold mkdirArgs
    rw [if_pos h']
    rw [List.map_cons, map_purifyWord_idem]
    rfl

theorem rmArgs_idem (args : List Word) : rmArgs (rmArgs args) = rmArgs args := by
  by_cases h : args.any (hasFlag 'f') = true
  · have e1 : rmArgs args = args.map purifyWord := by
      unfold rmArgs; rw [if_pos h]
    rw [e1]
    have h' : (args.map purifyWord).any (hasFlag 'f') = true := by
      rw [any_hasFlag_map_purifyWord]; exact h
    unfold rmArgs
    rw [if_pos h', map_purifyWord_idem]
  · have e1 : rmArgs args = Word.lit ['-', 'f'] :: args.map purifyWord := by
      unfold rmArgs; rw [if_neg h]
    rw [e1]
    have h' : (Word.lit ['-', 'f'] :: args.map purifyWord).any (hasFlag 'f') = true := by
      simp [hasFlag]
    unfold rmArgs
    rw [if_pos h']
    rw [List.map_cons, map_purifyWord_idem]
    rfl

theorem purifyCmd_idem (n : String) (args : List Word) :
    purifyCmd n (purifyCmd n args) = purifyCmd n args := by
  by_cases h1 : n = "mkdir"
  · have e : ∀ a, purifyCmd n a = mkdirArgs a := by
      intro a; unfold purifyCmd; rw [if_pos h1]
    rw [e, e]; exact mkdirArgs_idem args
  · by_cases h3 : n = "rm"
    · have e : ∀ a, purifyCmd n a = rmArgs a := by
        intro a; unfold purifyCmd; rw [if_neg h1, if_pos h3]
      rw [e, e]; exact rmArgs_idem args
    · have e : ∀ a, purifyCmd n a = a.map purifyWord := by
        intro a; unfold purifyCmd; rw [if_neg h1, if_neg h3]
      rw [e, e, map_purifyWord_idem]


theorem purifyStmt_idem (s : Stmt) : purifyStmt (purifyStmt s) = purifyStmt s := by
  induction s with
  | cmd n args => simp [purifyStmt, purifyCmd_idem]
  | andList l r ihl ihr => simp [purifyStmt, ihl, ihr]

/-- Idempotence of the model purifier: `purify (purify s) = purify s` for every script. -/
theorem purify_idempotent (script : List Stmt) : purify (purify script) = purify script := by
  unfold purify
  induction script with
  | nil => simp
  | cons s rest ih => simp [List.map_cons, purifyStmt_idem, ih]

/-- Witness that the model is not vacuous: `mkdir` gains `-p` once, and a second pass adds nothing. -/
theorem purify_mkdir_witness :
    purify [.cmd "mkdir" [.lit ['d']]] = [.cmd "mkdir" [.lit ['-', 'p'], .lit ['d']]] ∧
      purify (purify [.cmd "mkdir" [.lit ['d']]]) = purify [.cmd "mkdir" [.lit ['d']]] := by
  exact ⟨by decide, purify_idempotent _⟩

/-- The capstone the contract equation names: both properties of the model hold for every script. -/
theorem purify_deterministic_and_idempotent (script : List Stmt) :
    Deterministic (purify script) ∧ purify (purify script) = purify script :=
  ⟨purify_deterministic script, purify_idempotent script⟩

end ProvableContracts.Purify
