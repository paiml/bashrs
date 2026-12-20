import ProvableContracts.Theorems.SelfPlay.Reward

/-!
# Learned-rewrite safety (SP-1, paiml/bashrs#1267)

SCOPE. A hand-written Lean MODEL of the selection rule of `bashrs purify --learned`, not an extraction
of the Rust. Given the rules-only output and an optional model candidate with its gate verdicts, the
rule returns the candidate only when the flag is on and all four gates passed; otherwise it returns the
rules-only output.

NOT covered: that the gate verdicts are correct (the container oracle and tests decide that), that the
candidate is good shell, or that the Rust selection code implements this model (tests only).
-/

namespace ProvableContracts.SelfPlay

/-- What `purify` returns. `learned` is the `--learned` flag, `rules` the rules-only output and
`candidate` a model rewrite with its gate verdicts, if the model proposed one. -/
def select {α : Type} (learned : Bool) (rules : α) (candidate : Option (α × Gates)) : α :=
  match learned, candidate with
  | true, some (rewrite, gates) => if gates.all then rewrite else rules
  | _, _ => rules

/-- With the flag off the output is the rules-only output, whatever the model proposed. -/
theorem flag_off_is_rules_only {α : Type} (rules : α) (candidate : Option (α × Gates)) :
    select false rules candidate = rules := by
  simp [select]

/-- With no candidate the output is the rules-only output. -/
theorem no_candidate_is_rules_only {α : Type} (learned : Bool) (rules : α) :
    select learned rules none = rules := by
  cases learned <;> simp [select]

/-- A candidate that failed the gates is never returned in place of the rules-only output. -/
theorem failed_candidate_is_rules_only {α : Type} (learned : Bool) (rules rewrite : α)
    (gates : Gates) (h : gates.all = false) :
    select learned rules (some (rewrite, gates)) = rules := by
  cases learned <;> simp [select, h]

/-- The output is the rules-only output, or a candidate that passed all four gates with the flag on. -/
theorem learned_output_is_rules_or_verified {α : Type} (learned : Bool) (rules : α)
    (candidate : Option (α × Gates)) :
    select learned rules candidate = rules ∨
      ∃ rewrite gates, candidate = some (rewrite, gates) ∧ gates.all = true ∧ learned = true ∧
        select learned rules candidate = rewrite := by
  cases learned with
  | false => exact Or.inl (flag_off_is_rules_only rules candidate)
  | true =>
    cases candidate with
    | none => exact Or.inl (no_candidate_is_rules_only true rules)
    | some pair =>
      obtain ⟨rewrite, gates⟩ := pair
      cases hg : gates.all with
      | false => exact Or.inl (failed_candidate_is_rules_only true rules rewrite gates hg)
      | true => exact Or.inr ⟨rewrite, gates, rfl, hg, rfl, by simp [select, hg]⟩

end ProvableContracts.SelfPlay
