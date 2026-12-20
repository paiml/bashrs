/-!
# Self-play reward gates (SP-1, paiml/bashrs#1267)

SCOPE. This is a hand-written Lean MODEL of the self-play reward rule, not an extraction of the Rust
code. It proves arithmetic facts about the rule: a candidate that fails any one of the four hard gates
scores zero, the score is bounded, and no bonus makes a failed candidate outrank a passing one.

NOT covered: that a gate verdict is correct. Whether a script really is safe, behaves the same under
dash, bash and busybox ash, or is idempotent is decided by the container oracle and by tests; here a
verdict is just a `Bool`. That the Rust reward function implements this model is witnessed by tests only.

Units: the reward is in thousandths. A passing candidate scores `base` (1000) plus a win bonus capped
at `bonusCap` (250).
-/

namespace ProvableContracts.SelfPlay

/-- The four hard gates, as verdicts. -/
structure Gates where
  /-- No safety regression: no lint error, no shellcheck error, no SEC/DET/IDEM finding. -/
  safe : Bool
  /-- Same stdout, exit code and file-system state in every shell, on clean and adversarial inputs. -/
  parity : Bool
  /-- A second run leaves the same state and exits 0. -/
  idempotent : Bool
  /-- The candidate is measurably better than the rules-only output. -/
  win : Bool
  deriving DecidableEq

/-- All four gates pass. -/
def Gates.all (g : Gates) : Bool := g.safe && g.parity && g.idempotent && g.win

def base : Nat := 1000

def bonusCap : Nat := 250

/-- The reward of a candidate with gate verdicts `g` and a raw win bonus `bonus`. -/
def reward (g : Gates) (bonus : Nat) : Nat :=
  if g.all then base + min bonus bonusCap else 0

/-- A candidate that fails the gates scores zero, whatever its bonus. -/
theorem reward_zero_of_failed_gate (g : Gates) (bonus : Nat) (h : g.all = false) :
    reward g bonus = 0 := by
  simp [reward, h]

/-- Failing any single gate is enough to fail them all. -/
theorem all_false_of_any_false (g : Gates)
    (h : g.safe = false ∨ g.parity = false ∨ g.idempotent = false ∨ g.win = false) :
    g.all = false := by
  rcases h with h | h | h | h <;> simp [Gates.all, h]

/-- The reward never exceeds `base + bonusCap`. -/
theorem reward_bounded (g : Gates) (bonus : Nat) : reward g bonus ≤ base + bonusCap := by
  unfold reward
  split
  · exact Nat.add_le_add_left (Nat.min_le_right bonus bonusCap) base
  · exact Nat.zero_le _

/-- A positive reward means every gate passed. -/
theorem reward_pos_iff (g : Gates) (bonus : Nat) : 0 < reward g bonus ↔ g.all = true := by
  unfold reward
  constructor
  · intro h
    split at h
    · assumption
    · exact absurd h (Nat.lt_irrefl 0)
  · intro h
    simp only [h, if_true]
    exact Nat.lt_of_lt_of_le (by decide : 0 < base) (Nat.le_add_right base _)

/-- No bonus makes up for a failed gate: a failed candidate always scores below a passing one. -/
theorem bonus_never_compensates (failed passed : Gates) (b b' : Nat)
    (hf : failed.all = false) (hp : passed.all = true) :
    reward failed b < reward passed b' := by
  rw [reward_zero_of_failed_gate failed b hf]
  exact (reward_pos_iff passed b').mpr hp

end ProvableContracts.SelfPlay
