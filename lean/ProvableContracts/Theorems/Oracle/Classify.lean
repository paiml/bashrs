/-!
# What the error oracle answers (paiml/bashrs#1423, #1430)

SCOPE. A hand-written Lean MODEL of five rules of the inference code, not an extraction of the Rust:
* `bashrs_oracle::leading_class`: of the votes of the trees, the class with the most, the first one of a tie,
  and as confidence the votes of that same class; no answer without a vote;
* `Oracle::classify`: an oracle without training gives no answer;
* `Oracle::load`: a model is read only if it answers for one set of features;
* `ErrorClassifier::confidence`: the rule of thumb of the keyword classifier;
* `bashrs::cli::commands::classify_commands::missing_file`: a model file that is given and does not exist is found.

NOT covered: how the forest is trained and how a tree votes (aprender), whether an answer is right, the features,
and `f32`. The Rust compares `votes / trees` in `f32`; F-ORC-002 of `contracts/oracle-classify-v1.yaml` tests that
this keeps the order of the votes for up to 4096 trees. That the Rust does what this model says is witnessed by
tests only (F-ORC-001 to F-ORC-008).
-/

namespace ProvableContracts.Oracle

/-- The answer after one more class: the new one wins only with more votes. -/
def better (best next : Nat × Nat) : Nat × Nat :=
  if best.2 < next.2 then next else best

/-- The votes with the numbers of their classes, from `first` on. -/
def number (first : Nat) : List Nat → List (Nat × Nat)
  | [] => []
  | votes :: rest => (first, votes) :: number (first + 1) rest

/-- The class with the most votes, and its votes. Without a vote there is no answer. -/
def leadingClass (votes : List Nat) : Option (Nat × Nat) :=
  match number 0 votes with
  | [] => none
  | first :: rest => (some (rest.foldl better first)).filter (fun best => 0 < best.2)

/-- `answer` names a class and the votes of that class, no class has more, and each class before it has fewer. -/
def Leads (votes : List Nat) (answer : Nat × Nat) : Prop :=
  votes[answer.1]? = some answer.2 ∧
  (∀ other count : Nat, votes[other]? = some count → count ≤ answer.2) ∧
  (∀ other count : Nat, other < answer.1 → votes[other]? = some count → count < answer.2)

private theorem last_or_before {votes : List Nat} {new other count : Nat}
    (h : (votes ++ [new])[other]? = some count) :
    votes[other]? = some count ∨ (other = votes.length ∧ count = new) := by
  by_cases before : other < votes.length
  · rw [List.getElem?_append_left before] at h
    exact Or.inl h
  · rw [List.getElem?_append_right (Nat.le_of_not_lt before)] at h
    have at_zero : other - votes.length = 0 := by
      have := (List.getElem?_eq_some_iff.mp h).1
      simp only [List.length_singleton] at this
      omega
    rw [at_zero] at h
    simp at h
    exact Or.inr ⟨by omega, h.symm⟩

private theorem before_of_some {votes : List Nat} {other count : Nat}
    (h : votes[other]? = some count) : other < votes.length :=
  (List.getElem?_eq_some_iff.mp h).1

private theorem leads_step {votes : List Nat} {best : Nat × Nat} (h : Leads votes best) (new : Nat) :
    Leads (votes ++ [new]) (better best (votes.length, new)) := by
  obtain ⟨own, most, first⟩ := h
  unfold better
  by_cases more : best.2 < new
  · simp only [more, if_true]
    refine ⟨by simp, ?_, ?_⟩
    · intro other count at_other
      rcases last_or_before at_other with old | ⟨_, same⟩
      · exact Nat.le_of_lt (Nat.lt_of_le_of_lt (most other count old) more)
      · exact Nat.le_of_eq same
    · intro other count before at_other
      rcases last_or_before at_other with old | ⟨last, _⟩
      · exact Nat.lt_of_le_of_lt (most other count old) more
      · exact absurd last (Nat.ne_of_lt before)
  · simp only [more, if_false]
    refine ⟨?_, ?_, ?_⟩
    · rw [List.getElem?_append_left (before_of_some own)]
      exact own
    · intro other count at_other
      rcases last_or_before at_other with old | ⟨_, same⟩
      · exact most other count old
      · exact same ▸ Nat.le_of_not_lt more
    · intro other count before at_other
      rcases last_or_before at_other with old | ⟨last, _⟩
      · exact first other count before old
      · exact absurd (before_of_some own) (by omega)

private theorem leads_fold (rest : List Nat) : ∀ (votes : List Nat) (best : Nat × Nat), Leads votes best →
    Leads (votes ++ rest) ((number votes.length rest).foldl better best) := by
  induction rest with
  | nil => intro votes best h; simpa [number] using h
  | cons new rest ih =>
    intro votes best h
    have next := ih (votes ++ [new]) _ (leads_step h new)
    simpa [number] using next

private theorem best_leads (new : Nat) (rest : List Nat) :
    Leads (new :: rest) ((number 1 rest).foldl better (0, new)) := by
  have start : Leads [new] (0, new) := by
    refine ⟨by simp, ?_, ?_⟩
    · intro other count at_other
      rcases last_or_before (votes := []) at_other with old | ⟨_, same⟩
      · simp at old
      · exact Nat.le_of_eq same
    · intro other count before _
      exact absurd before (Nat.not_lt_zero other)
  simpa using leads_fold rest [new] (0, new) start

private theorem of_leading {new : Nat} {rest : List Nat} {answer : Nat × Nat}
    (h : leadingClass (new :: rest) = some answer) :
    (number 1 rest).foldl better (0, new) = answer ∧ 0 < answer.2 := by
  simp only [leadingClass, number, Nat.zero_add, Option.filter_eq_some_iff, Option.some.injEq,
    decide_eq_true_eq] at h
  exact h

/-- The answer is the class with the most votes, the first one of a tie, and the confidence is its own votes. -/
theorem leading_class_leads (votes : List Nat) (answer : Nat × Nat)
    (h : leadingClass votes = some answer) : Leads votes answer := by
  cases votes with
  | nil => simp [leadingClass, number] at h
  | cons new rest => exact (of_leading h).1 ▸ best_leads new rest

private theorem le_sum {votes : List Nat} {count : Nat} (h : count ∈ votes) : count ≤ votes.sum := by
  induction votes with
  | nil => simp at h
  | cons new rest ih =>
    simp only [List.sum_cons]
    rcases List.mem_cons.mp h with same | old
    · omega
    · have := ih old
      omega

private theorem sum_zero {votes : List Nat} (h : ∀ count ∈ votes, count = 0) : votes.sum = 0 := by
  induction votes with
  | nil => rfl
  | cons new rest ih =>
    simp only [List.sum_cons]
    have := h new (by simp)
    have := ih (fun count mem => h count (List.mem_cons_of_mem new mem))
    omega

private theorem votes_of_leads {votes : List Nat} {answer : Nat × Nat} (leads : Leads votes answer) :
    0 < answer.2 ↔ 0 < votes.sum := by
  obtain ⟨own, most, _⟩ := leads
  constructor
  · intro some_vote
    exact Nat.lt_of_lt_of_le some_vote (le_sum (List.mem_of_getElem? own))
  · intro trees
    apply Nat.pos_of_ne_zero
    intro zero
    have none_voted : votes.sum = 0 := sum_zero (fun count mem => by
      obtain ⟨other, at_other⟩ := List.getElem?_of_mem mem
      have := most other count at_other
      omega)
    omega

/-- There is an answer exactly if a tree has voted. -/
theorem leading_class_answers (votes : List Nat) : (leadingClass votes).isSome = true ↔ 0 < votes.sum := by
  cases votes with
  | nil => simp [leadingClass, number]
  | cons new rest =>
    rw [← votes_of_leads (best_leads new rest)]
    simp [leadingClass, number, Option.isSome_filter]

/-- With `votes.sum` trees the confidence is a share of them: more than 0 and at most all. -/
theorem confidence_is_a_share (votes : List Nat) (answer : Nat × Nat)
    (h : leadingClass votes = some answer) : 0 < answer.2 ∧ answer.2 ≤ votes.sum := by
  have leads := leading_class_leads votes answer h
  have trees : 0 < votes.sum := (leading_class_answers votes).mp (by simp [h])
  exact ⟨(votes_of_leads leads).mpr trees, le_sum (List.mem_of_getElem? leads.1)⟩

/-- No constant share `part / whole` is the confidence of every answer: for each one there are trees whose answer has
another share, `answer.2 / votes.sum`. The constant before the fix was 0.85, so 85 / 100. -/
theorem no_constant_confidence (part whole : Nat) (real : 0 < whole) :
    ∃ votes answer, leadingClass votes = some answer ∧ 0 < votes.sum ∧
      answer.2 * whole ≠ part * votes.sum := by
  by_cases all : part = whole
  · refine ⟨[1, 1], (0, 1), rfl, by decide, ?_⟩
    have two : ([1, 1] : List Nat).sum = 2 := rfl
    rw [two]
    omega
  · refine ⟨[1], (0, 1), rfl, by decide, ?_⟩
    have one : ([1] : List Nat).sum = 1 := rfl
    rw [one]
    omega

/-- `Oracle::classify`: `none` is the error. -/
def classify (trained : Bool) (votes : List Nat) : Option (Nat × Nat) :=
  if trained then leadingClass votes else none

/-- Each answer is from a trained oracle, and it leads. An oracle without training gives an error, and a trained one
gives an answer if a tree has voted. -/
theorem classify_answers_only_when_trained (trained : Bool) (votes : List Nat) :
    (∀ answer, classify trained votes = some answer → trained = true ∧ Leads votes answer) ∧
    classify false votes = none ∧ ((classify true votes).isSome = true ↔ 0 < votes.sum) := by
  refine ⟨?_, by simp [classify], by simpa [classify] using leading_class_answers votes⟩
  intro answer h
  cases trained
  · simp [classify] at h
  · exact ⟨rfl, leading_class_leads votes answer (by simpa [classify] using h)⟩

/-- For each class, the number of trees that name it. A tree is a function from the features to a class. -/
def votesOf {Features : Type} (classes : Nat) (forest : List (Features → Nat)) (features : Features) : List Nat :=
  (List.range classes).map (fun c => (forest.filter (fun tree => tree features == c)).length)

/-- `Oracle::load`: it tries the model with one set of features, and refuses a model that gives no answer. -/
def loads {Features : Type} (classes : Nat) (forest : List (Features → Nat)) (tried : Features) : Bool :=
  (leadingClass (votesOf classes forest tried)).isSome

private theorem a_tree_votes {Features : Type} (classes : Nat) (forest : List (Features → Nat))
    (known : ∀ tree ∈ forest, ∀ features, tree features < classes) (features : Features) :
    0 < (votesOf classes forest features).sum ↔ forest ≠ [] := by
  constructor
  · intro trees none
    have : (votesOf classes forest features).sum = 0 := sum_zero (by simp [votesOf, none])
    omega
  · intro some_tree
    obtain ⟨tree, mem⟩ := List.exists_mem_of_ne_nil forest some_tree
    have own : (forest.filter (fun other => other features == tree features)).length ∈
        votesOf classes forest features :=
      List.mem_map.mpr ⟨tree features, List.mem_range.mpr (known tree mem features), rfl⟩
    refine Nat.lt_of_lt_of_le ?_ (le_sum own)
    exact List.length_pos_of_mem (List.mem_filter.mpr ⟨mem, by simp⟩)

/-- One try is enough: a model that is read answers for all features, and a model that is refused for none. -/
theorem a_model_that_loads_answers {Features : Type} (classes : Nat) (forest : List (Features → Nat))
    (known : ∀ tree ∈ forest, ∀ features, tree features < classes) (tried features : Features) :
    (loads classes forest tried = true ↔ (classify true (votesOf classes forest features)).isSome = true) ∧
    (loads classes forest tried = true ↔ forest ≠ []) := by
  have tried_votes := a_tree_votes classes forest known tried
  have votes := a_tree_votes classes forest known features
  simp only [loads, classify, if_true, leading_class_answers]
  exact ⟨by rw [tried_votes, votes], tried_votes⟩

/-- `ErrorClassifier::confidence` in hundredths, times the number of known words: 0.6 + 0.35 * matched / known. -/
def keywordConfidence (matched known : Nat) : Nat := 60 * known + 35 * matched

/-- From 0.6 to 0.95, and each matched word gives more. -/
theorem keyword_confidence_bounds (matched known : Nat) (part : matched ≤ known) :
    60 * known ≤ keywordConfidence matched known ∧
    keywordConfidence matched known ≤ 95 * known ∧
    (∀ more, matched < more → keywordConfidence matched known < keywordConfidence more known) ∧
    (keywordConfidence matched known = 95 * known ↔ matched = known) := by
  unfold keywordConfidence
  refine ⟨by omega, by omega, ?_, by omega⟩
  intro more h
  omega

/-- `missing_file`: the first file that is given and does not exist. -/
def missingFile {File : Type} (doesExist : File → Bool) (given : List (Option File)) : Option File :=
  (given.filterMap id).find? (fun file => !doesExist file)

/-- The command goes on exactly if every file that is given exists, and what it names is given and missing. -/
theorem missing_file_iff {File : Type} (doesExist : File → Bool) (given : List (Option File)) :
    (missingFile doesExist given = none ↔ ∀ file, some file ∈ given → doesExist file = true) ∧
    (∀ file, missingFile doesExist given = some file → some file ∈ given ∧ doesExist file = false) := by
  refine ⟨?_, ?_⟩
  · unfold missingFile
    rw [List.find?_eq_none]
    constructor
    · intro all file given_file
      have := all file (List.mem_filterMap.mpr ⟨some file, given_file, rfl⟩)
      simpa using this
    · intro all file mem
      obtain ⟨option, given_option, same⟩ := List.mem_filterMap.mp mem
      have := all file (by simpa [id] using same ▸ given_option)
      simp [this]
  · intro file h
    unfold missingFile at h
    have found := List.find?_some h
    obtain ⟨option, given_option, same⟩ := List.mem_filterMap.mp (List.mem_of_find?_eq_some h)
    exact ⟨by simpa [id] using same ▸ given_option, by simpa using found⟩

end ProvableContracts.Oracle
