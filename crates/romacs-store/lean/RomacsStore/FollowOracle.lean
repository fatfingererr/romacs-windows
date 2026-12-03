import RomacsStore.Follow

/-!
# The oracle: the model of `follow` over stdin

Reads `k K` (`LOG_KEEP`), then one command a line, and prints one line per
query:

- `i AT LEN`, `d AT LEN`: an insert or deletion; `r`: a recode; `n`: an op
  that moves no text. Each is an op that bumped the buffer's version.
- `q V POS`: `follow` of POS from version V, `some P` or `none`.
- `b V`: `dropped_since` V, `none`, or the bound (`max` for none) and the
  version the log holds from.
-/

namespace RomacsStore.Follow.Oracle

open RomacsStore.Follow

/-- The line answering a `follow` query. -/
def showFollow : Option Nat → String
  | none => "none"
  | some p => s!"some {p}"

/-- The line answering a `dropped_since` query. -/
def showBound : Option (Option Nat × Nat) → String
  | none => "none"
  | some (low, upto) => s!"{(low.map toString).getD "max"} {upto}"

/-- A command's words, parsed as naturals. -/
def nats (ws : List String) : Except String (List Nat) :=
  ws.mapM fun w => match w.toNat? with
    | some n => .ok n
    | none => .error s!"not a number: {w}"

/-- One command run against S: the store after it and its answer, if a query. -/
def command (K : Nat) (s : Store) (line : String) : Except String (Store × Option String) := do
  match (line.splitOn " ").filter (· ≠ "") with
  | [] => return (s, none)
  | "r" :: [] => return (apply K s (some .recode), none)
  | "n" :: [] => return (apply K s none, none)
  | c :: ws =>
    match c, ← nats ws with
    | "i", [a, l] => return (apply K s (some (.ins a l)), none)
    | "d", [a, l] => return (apply K s (some (.del a l)), none)
    | "q", [v, p] => return (s, some (showFollow (follow s v p)))
    | "b", [v] => return (s, some (showBound (droppedSince s v)))
    | _, _ => throw s!"bad command: {line}"

/-- Run every line after the first from STDIN, printing each answer. -/
partial def loop (K : Nat) (stdin : IO.FS.Stream) (stdout : IO.FS.Stream) (s : Store) :
    IO Unit := do
  let line ← stdin.getLine
  if line.isEmpty then return
  match command K s (line.replace "\n" "") with
  | .error e => throw (IO.userError e)
  | .ok (s, answer) =>
    if let some a := answer then stdout.putStrLn a
    loop K stdin stdout s

end RomacsStore.Follow.Oracle

open RomacsStore.Follow.Oracle in
def main : IO UInt32 := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  let first ← stdin.getLine
  match (first.replace "\n" "").splitOn " " with
  | ["k", k] =>
    match k.toNat? with
    | some K => loop K stdin stdout {}; stdout.flush; return 0
    | none => IO.eprintln s!"bad LOG_KEEP: {k}"; return 2
  | _ => IO.eprintln "the first line is k LOG_KEEP"; return 2
