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


/-! ### The decision as the Rust code takes it (GH-1275, `contracts/selfplay-learned-v1.yaml`)

`bashrs_oracle::selfplay_learned::choose_output` takes the flag, the four reward gates and the stderr
gate of the loop as six booleans. `Verdict` and `chooseOutput` are its Lean model. The model says
nothing about how a gate verdict is measured (the container oracle decides that), and the relation to
the Rust function is witnessed by tests only: the truth table of its 64 verdicts. -/

/-- The six booleans of `selfplay_learned::Verdict`. -/
structure Verdict where
  learned : Bool
  safety : Bool
  parity : Bool
  idempotent : Bool
  win : Bool
  stderrOk : Bool
  deriving DecidableEq

/-- The four reward gates and the stderr gate all hold. -/
def Verdict.allGates (v : Verdict) : Bool :=
  v.safety && v.parity && v.idempotent && v.win && v.stderrOk

/-- Mirror of `choose_output`: the candidate only with the flag on and every gate true. -/
def chooseOutput {α : Type} (rules candidate : α) (v : Verdict) : α :=
  if v.learned && v.allGates then candidate else rules

/-- The output is the rules-only output or the candidate, and nothing else. -/
theorem chooseOutput_rules_or_candidate {α : Type} (rules candidate : α) (v : Verdict) :
    chooseOutput rules candidate v = rules ∨ chooseOutput rules candidate v = candidate := by
  unfold chooseOutput
  split
  · exact Or.inr rfl
  · exact Or.inl rfl

/-- With the flag off the output is the rules-only output, whatever the gates say. -/
theorem chooseOutput_flag_off {α : Type} (rules candidate : α) (v : Verdict)
    (h : v.learned = false) : chooseOutput rules candidate v = rules := by
  simp [chooseOutput, h]

/-- A failed gate (any one of the five) gives the rules-only output. -/
theorem chooseOutput_failed_gate {α : Type} (rules candidate : α) (v : Verdict)
    (h : v.allGates = false) : chooseOutput rules candidate v = rules := by
  simp [chooseOutput, h]

/-- A candidate that differs from the rules-only output is returned only when the flag is on and
each of the five gates is true. -/
theorem chooseOutput_candidate_needs_all_gates {α : Type} (rules candidate : α) (v : Verdict)
    (hne : candidate ≠ rules) (h : chooseOutput rules candidate v = candidate) :
    v.learned = true ∧ v.safety = true ∧ v.parity = true ∧ v.idempotent = true ∧
      v.win = true ∧ v.stderrOk = true := by
  obtain ⟨l, s, p, i, w, e⟩ := v
  cases l <;> cases s <;> cases p <;> cases i <;> cases w <;> cases e <;>
    simp_all [chooseOutput, Verdict.allGates]

/-- The six-boolean decision agrees with `select` when the stderr gate holds. -/
theorem chooseOutput_eq_select {α : Type} (rules candidate : α) (v : Verdict)
    (he : v.stderrOk = true) :
    chooseOutput rules candidate v =
      select v.learned rules
        (some (candidate, { safe := v.safety, parity := v.parity,
                            idempotent := v.idempotent, win := v.win })) := by
  obtain ⟨l, s, p, i, w, e⟩ := v
  cases l <;> cases s <;> cases p <;> cases i <;> cases w <;> cases e <;>
    simp_all [chooseOutput, Verdict.allGates, select, Gates.all]

end ProvableContracts.SelfPlay
