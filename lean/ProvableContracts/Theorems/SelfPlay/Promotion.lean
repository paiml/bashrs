/-!
# Self-play promotion rule and held-out split (SP-1, paiml/bashrs#1267)

SCOPE. A hand-written Lean MODEL of two rules of the self-play loop, not an extraction of the Rust:
* promotion: a student replaces the teacher only when its held-out score is strictly higher;
* the split: the training set is the task list with every held-out task removed.

NOT covered: that a held-out score measures anything (it is a `Nat` here), that scoring is repeatable
on a real machine, or that the Rust loop implements this model; those are witnessed by tests only.
Tasks are compared by an identifier (in the Rust, the sha256 of the task text): two different texts
that describe the same behaviour are different tasks here.
-/

namespace ProvableContracts.SelfPlay

/-- A model generation: an identifier and its score on the held-out tasks. -/
structure Generation where
  id : Nat
  heldOut : Nat
  deriving DecidableEq

/-- One promotion decision: the student takes over only on a strict held-out improvement. -/
def promote (teacher student : Generation) : Generation :=
  if teacher.heldOut < student.heldOut then student else teacher

/-- The teacher after a run of students, each compared with the teacher of its round. -/
def run (teacher : Generation) : List Generation → Generation
  | [] => teacher
  | student :: rest => run (promote teacher student) rest

/-- One decision never lowers the teacher's held-out score. -/
theorem promote_monotone (teacher student : Generation) :
    teacher.heldOut ≤ (promote teacher student).heldOut := by
  unfold promote
  split
  · exact Nat.le_of_lt (by assumption)
  · exact Nat.le_refl _

/-- A tie or a regression keeps the teacher. -/
theorem promote_keeps_teacher_unless_better (teacher student : Generation)
    (h : student.heldOut ≤ teacher.heldOut) : promote teacher student = teacher := by
  unfold promote
  split
  · exact absurd h (Nat.not_le_of_gt (by assumption))
  · rfl

/-- If the teacher changed, the new one is strictly better on the held-out tasks. -/
theorem promote_changes_only_on_strict_gain (teacher student : Generation)
    (h : promote teacher student ≠ teacher) :
    teacher.heldOut < (promote teacher student).heldOut := by
  unfold promote at h ⊢
  split
  · assumption
  · rename_i hlt
    simp [hlt] at h

/-- Across any number of rounds the teacher's held-out score never goes down. -/
theorem run_monotone (students : List Generation) (teacher : Generation) :
    teacher.heldOut ≤ (run teacher students).heldOut := by
  induction students generalizing teacher with
  | nil => exact Nat.le_refl _
  | cons student rest ih =>
    exact Nat.le_trans (promote_monotone teacher student) (ih (promote teacher student))

/-- The training set: every task that is not held out. -/
def trainSet (tasks heldOut : List Nat) : List Nat :=
  tasks.filter (fun t => !heldOut.contains t)

/-- No held-out task is in the training set. -/
theorem heldOut_never_in_training (tasks heldOut : List Nat) (t : Nat)
    (h : t ∈ trainSet tasks heldOut) : t ∉ heldOut := by
  unfold trainSet at h
  have hc := (List.mem_filter.mp h).2
  intro hin
  simp at hc
  exact hc hin

/-- Training tasks come from the task list: the split adds nothing. -/
theorem training_subset_of_tasks (tasks heldOut : List Nat) (t : Nat)
    (h : t ∈ trainSet tasks heldOut) : t ∈ tasks := by
  unfold trainSet at h
  exact (List.mem_filter.mp h).1

end ProvableContracts.SelfPlay
