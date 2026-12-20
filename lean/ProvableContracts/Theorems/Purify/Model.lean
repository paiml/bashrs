/-!
# Purifier model (CE-9, paiml/bashrs#1240)

SCOPE. Everything in `ProvableContracts/Theorems/Purify/` is about a hand-written Lean MODEL of a
SUBSET of the bashrs purifier. It is not an extraction of the Rust code, and no theorem here proves
anything about the Rust code. The relation between the model and the Rust is witnessed by tests only.

The model mirrors these Rust functions (rash/src/bash_transpiler/purification/):
* `Purifier::purify`, `purify_statement`, `purify_body`      (mod.rs)         -> `purify`, `purifyStmt`
* `purify_command_stmt`, `make_command_idempotent`            (commands.rs)    -> `purifyCmd`
* `make_mkdir_idempotent` (prepend `-p` unless a literal flag word has `p`)    -> `mkdirArgs`
* `make_rm_idempotent`    (prepend `-f` unless a literal flag word has `f`)    -> `rmArgs`
* `purify_expression`, `purify_variable_expr` (expressions.rs): a variable in
  {RANDOM, SECONDS, BASHPID, PPID} is replaced by the literal `0`               -> `purifyWord`

Simplifications, stated so they are not mistaken for coverage: words are `lit`, `var`, and a binary
`cat` (the Rust has `Concat(Vec)` and many parameter-expansion forms); statements are a command or
an `&&` list (the Rust has pipelines, loops, functions, redirects, spans, and a report). Commands
other than mkdir and rm only have their arguments purified (the Rust also records warnings for
cp/mv; that side channel is not modelled). The Rust has no `ln` handling, so the model has none.
-/

namespace ProvableContracts.Purify

/-- A shell word. `lit` is literal text, `var` is a `$name` reference, `cat` is concatenation. -/
inductive Word where
  | lit : List Char → Word
  | var : String → Word
  | cat : Word → Word → Word
  deriving DecidableEq

/-- A statement: a command with arguments, or an `&&` list of two statements. -/
inductive Stmt where
  | cmd : String → List Word → Stmt
  | andList : Stmt → Stmt → Stmt
  deriving DecidableEq

/-- The variables the Rust purifier treats as non-deterministic (`non_deterministic_vars`). -/
def nonDetVars : List String := ["RANDOM", "SECONDS", "BASHPID", "PPID"]

def isNonDet (n : String) : Bool := nonDetVars.contains n

/-- Does the word contain a reference to a non-deterministic variable? -/
def Word.hasNonDet : Word → Bool
  | .lit _ => false
  | .var n => isNonDet n
  | .cat a b => a.hasNonDet || b.hasNonDet

def Stmt.hasNonDet : Stmt → Bool
  | .cmd _ args => args.any Word.hasNonDet
  | .andList l r => l.hasNonDet || r.hasNonDet

/-- A literal word that starts with `-` and contains the character `c`, as in the Rust flag test
`s.starts_with('-') && s.contains(c)`. -/
def hasFlag (c : Char) : Word → Bool
  | .lit ('-' :: rest) => rest.contains c
  | _ => false

/-- `purify_expression`: a non-deterministic variable becomes the literal `0`; other forms recurse. -/
def purifyWord : Word → Word
  | .lit cs => .lit cs
  | .var n => if isNonDet n then .lit ['0'] else .var n
  | .cat a b => .cat (purifyWord a) (purifyWord b)

/-- `make_mkdir_idempotent`: purify the arguments first, then prepend `-p` unless one is a `p` flag. -/
def mkdirArgs (args : List Word) : List Word :=
  if (args.map purifyWord).any (hasFlag 'p') then args.map purifyWord
  else .lit ['-', 'p'] :: args.map purifyWord

/-- `make_rm_idempotent`: test the raw arguments for an `f` flag, then purify them (prepending `-f`
when there was none). -/
def rmArgs (args : List Word) : List Word :=
  if args.any (hasFlag 'f') then args.map purifyWord
  else .lit ['-', 'f'] :: args.map purifyWord

/-- `make_command_idempotent`: dispatch on the command name; every other command only has its
arguments purified. -/
def purifyCmd (name : String) (args : List Word) : List Word :=
  if name = "mkdir" then mkdirArgs args
  else if name = "rm" then rmArgs args
  else args.map purifyWord

/-- `purify_statement`. -/
def purifyStmt : Stmt → Stmt
  | .cmd n args => .cmd n (purifyCmd n args)
  | .andList l r => .andList (purifyStmt l) (purifyStmt r)

/-- `Purifier::purify` on a script (`purify_body` maps `purify_statement` over the statements). -/
def purify (script : List Stmt) : List Stmt := script.map purifyStmt

/-- A script has no non-deterministic construct. -/
def Deterministic (script : List Stmt) : Prop := script.any Stmt.hasNonDet = false

end ProvableContracts.Purify
