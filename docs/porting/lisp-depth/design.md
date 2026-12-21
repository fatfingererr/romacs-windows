# Count-and-Grow Design

The design makes a **count** decide how deep a form may nest and lets the **native stack follow**, made from the heap wherever it is short. It adds no package, no `unsafe`, no thread and no new interpreter: `stacker`, already used by the reader, does the growing. Code below is quoted from the candidate tree `5f4b9915` (downstream, not yet published); upstream's files are linked at v0.3.0.

## Options weighed

| Option | For | Against | Used for |
| --- | --- | --- | --- |
| A. Larger stacks (thread sizes, `/STACK`, more segments) | no code | moves where the limit falls, not what decides it; the editor already had 64 MiB and still differed from the command line | nothing |
| B. Explicit traversal stacks | depth costs heap, not stack | datum conversion keeps backquote levels, quote identity and spelling decisions per level, about 150 lines of state machine for the same result; an explicit-stack compiler is a redesign of `compile.rs` and `node/` | **width** (the loops already existed on the node path) and **dropping** |
| C. VM frames and continuations | already how Lisp calls Lisp | the compiler and the converter are not Lisp | Lisp calls, unchanged |
| D. Structurally bounded dispatch | a bound that does not rest on code generation | | kept in reserve; the machine code showed it was not needed for these builds |
| **Count plus guaranteed growth** | a constant decides; memory = depth × frame, bounded by the constant | stack segments for pathological forms (about 96 MiB of frames at the limit in a development build) | **form depth**, in conversion and compilation |

## The count

```rust
// eval_depth.rs
pub(crate) const NESTING_LIMIT: usize = 16_384;
pub(crate) const NESTING_EXCEEDED: &str = "source nesting limit exceeded";

thread_local! {
    /// The compile steps open on this thread: a compile begun inside another
    /// (a macro's expander compiling) counts on from it, as its frames sit
    /// on the same stack.
    static COMPILE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One open compile step: the count it took is given back when it drops,
/// unwinding too.
pub(crate) struct Step(usize);
impl Drop for Step {
    fn drop(&mut self) { COMPILE_STEPS.set(self.0); }
}

pub(crate) fn compile_step_open() -> Result<Step> {
    let open = COMPILE_STEPS.get();
    if open >= NESTING_LIMIT {
        return Err(NESTING_EXCEEDED.into());
    }
    COMPILE_STEPS.set(open + 1);
    Ok(Step(open))
}
```

- **Per thread**, because the stack is per thread; a compile started inside another (a Lisp macro expander that compiles) counts on from it, because its frames sit on the same stack.
- **Restored by a guard**, so every exit (an error, a `throw` through the compiler, a Rust panic) gives the count back. A refused step leaves the count unchanged.
- **One compare and two thread-local accesses a step**, the only cost on the hot path.

Datum conversion counts by its own `depth` argument, the level it is converting, and refuses at the same constant where upstream checked the stack (in [`reader/mod.rs`][readermod] `datum_form`):

```rust
// GNU's eval has no nesting limit of its own, only the C stack: a
// macro's expansion may nest deeper than any source does, so the
// limit is the compiler's, the same on every stack, not the reader's.
if depth >= crate::eval_depth::NESTING_LIMIT {
    return Err("source nesting limit exceeded".into());
}
```

## The stack follows

Each compile step either runs in place, when at least a 512 KiB red zone is left, or runs on a new 2 MiB segment:

```rust
// compile.rs
pub(crate) fn expr(&mut self, b: &mut Builder, f: &Form) -> Result<usize> {
    let _step = eval_depth::compile_step_open()?;
    if eval_depth::compile_room() { self.expr_inner(b, f) } else { self.expr_stepped(b, f) }
}

// eval_depth.rs
const COMPILE_RED_ZONE: usize = 512 * 1024;
const COMPILE_SEGMENT: usize = 2 * 1024 * 1024;

pub(super) fn compile_room() -> bool {
    stacker::remaining_stack().is_some_and(|room| room >= COMPILE_RED_ZONE)
}

#[cold]
#[inline(never)]
pub(super) fn compile_step<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    if stacker::remaining_stack().is_none() {
        return Err(COMPILE_EXHAUSTED.into()); // only where the stack bound is unknown
    }
    stacker::grow(COMPILE_SEGMENT, run)
}
```

The node path (`Vm::expr_value`) opens a step the same way. Conversion grows at **every** level with the reader's red zone and segment (`stacker::maybe_grow` in `grown_datum_form`), where upstream grew only to 256 levels and then let the stack's room decide. Walks over a form that count nothing (a clone, a literal, backquote's walk) use a lighter helper:

```rust
const TREE_RED_ZONE: usize = 128 * 1024;
pub(crate) fn grown<T>(run: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(TREE_RED_ZONE, COMPILE_SEGMENT, run)
}
```

Because the count bounds the depth, the segments are bounded too, and they are freed as the walk returns. Growing enters no Lisp and collects nothing. On Windows a segment is a fiber's stack, which Windows commits whole.

**Why probe at every step rather than every sixteenth**, as Neomacs does: a probe is one read of the stack pointer and the thread's stack limit, cheaper than a step; and probing every step needs no adaptive reserve to cover the stack used between samples, which was what failed in Neomacs's debug builds.

## Width compiled by a loop

On the node path (a datum compiled in place) upstream already compiled `and`, `or` and `cond` with loops ([`node/control.rs`][control]: `short_circuit`, `expr_cond`). On the `Form` path they went through `expand`'s rewrite ([`expand/flow.rs`][flow]), which turned N clauses into N nested `if`s and copied the remaining arguments at each level. The candidate routes the `Form` path to the same loops:

```rust
// compile.rs, called first in expr_unexpanded
fn expr_wide(&mut self, b: &mut Builder, f: &Form) -> Option<Result<usize>> {
    let Form::List(items) = f else { return None };
    let Some((Form::Sym(head), args)) = items.split_first() else { return None };
    if !matches!(head.as_str(), "and" | "or" | "cond") {
        return None;
    }
    let nodes = node::form_nodes(args);
    match (head == "cond").then(|| nodes.iter().position(|&clause| self.node_items(clause).is_err())) {
        Some(Some(cut)) => self.expr_cond_cut(b, items, cut),
        _ => Some(self.datum_rewrite(b, Node::F(f), head, &nodes)),
    }
}
```

**`cond` clauses that are no proper list.** GNU's `Fcond` signals `(wrong-type-argument listp CLAUSE)` only when it *reaches* a clause that is not a list, and runs a dotted clause `(TEST . X)` by its list part (nil for `(TEST . X)`, the body for `(TEST B . X)`). Upstream's `flow::cond` reproduces that. The loop accepts only proper-list clauses, so `expr_cond_cut` cuts the `cond` at the first other clause:

| Form | Compiled as |
| --- | --- |
| `(cond C0 … Ck-1 BAD Ck+1 …)`, k > 0 | `(cond C0 … Ck-1 (t (cond BAD Ck+1 …)))`, the first k clauses by the loop |
| `(cond BAD C1 …)` | `(cond BAD (t (cond C1 …)))`, through upstream's unchanged `flow::cond`, which signals for `BAD` or runs it |
| `(cond BAD)` | upstream's rewrite as before |

Each inner `cond` is cut again at its own next bad clause, so a `cond` nests by the number of clauses that are not lists, never by its width. The results and order of evaluation are GNU's; the probes check `(cond (t 1) 5)` → 1 (an unreached bad clause), `(cond (t . x))` → nil, `(cond (t 3 . x))` → 3, a single-test clause after a cut, and 200,000-clause forms with a dotted or non-list clause in the middle and first. Upstream's `flow::cond` and `and_or` are unchanged.

## Every form drops by a loop

A `Form` nests as deep as its datum, which could now be 16,384 levels on a 256 KiB thread. Rust's drop glue recursed once a level. `Drop for Form` ([`repr.rs`][repr] in the candidate) drops by a loop, allocating nothing for a form with no nested list:

```rust
impl Drop for Form {
    fn drop(&mut self) {
        let nested = match self {
            Self::List(items) | Self::Vector(items) => items.iter().any(|f| !f.is_leaf()),
            Self::Dotted(items, tail) => !tail.is_leaf() || items.iter().any(|f| !f.is_leaf()),
            _ => false,
        };
        if !nested {
            return;
        }
        let mut pending = Vec::new();
        self.take_children(&mut pending);
        while let Some(mut form) = pending.pop() {
            form.take_children(&mut pending);
        }
    }
}
```

A type with `Drop` cannot be destructured by move, so nine places that took a form apart by moving out of it now borrow it and take its parts with `take_items` and `take_tail`. `Form::discard`, the loop the compiler used for its own forms only, is gone.

## Other walks over a form

| Walk | Change |
| --- | --- |
| Backquote expansion (`expand.rs`, `Walk::process`) | a level at a time on grown stack |
| The source cache's `contains_identity`, `collect_symbols` | upstream's recursion kept, each level grown |
| The source cache's structural key (`form_stamp`, through `serde_json`) | no key for a form deeper than 256 levels (`stamp_depth`), so such a form is not cached; a key is made with stack room sized by the form's depth, 64 KiB plus 8 KiB a level, so a shallow form stamps in place and one at 256 levels on a fresh segment |
| The pane header's `humanise_mode_name` | grown a level at a time |
| The function codec and frozen code | unchanged: they only see lambda lists, whose elements are checked to be symbols |

## What was removed, and what stays

| Removed | Why it is no longer needed |
| --- | --- |
| The downstream compile allowance (`COMPILE_STACK`, `COMPILE_SEGMENTS`, `Allowance`): segments up to 9 MiB below where a compile began, then a refusal by the room left | the count bounds the segments |
| Conversion's 256-level growth cap and its `native_stack_room` refusal | the count decides; growth at every level |
| `Form::discard` | every form drops by a loop |

| Kept | Why |
| --- | --- |
| The reader's 256 and the printer's 100 | upstream's policy limits, the same everywhere |
| `NATIVE_STACK_HEADROOM`, the engine's native floor, "native stack exhausted while compiling Lisp" | emergency guards: where the stack bound is unknown, or as defence |
| The top-level expansion counter (128) and its room check | upstream's |
| Windows's poll return every 512 ticks | the dispatch bound ([Optimized Dispatch on Windows](/porting/lisp-depth/optimized-dispatch)) |

## The collector

Nothing new holds a Lisp value where the collector could miss it. The step count is a `usize`. Conversion takes `&self`, allocates no Lisp object and runs no Lisp, so nothing can collect inside it; the `FormObject`s it makes are rooted handles, as before. A compile holds collection while its builder keeps unrooted constants, so no collection runs inside a compile at all; a Lisp macro expander that asks for one is refused it. Segments are native stack, which Romacs's precise collector never scans, exactly like the evaluator's own stack. No `REENTRY` call moved.

## Errors and unwinding

A refusal is an `Err` returned through every level, like upstream's refusals; each `Step` restores the count as it drops, panics included. A half-converted form drops by the loop. The compiler's existing error paths (truncation of a failed form's code, expansion failures) are unchanged. A caught refusal leaves no state: the next compile starts at zero.

## As commits

| Commit (unsigned, unpublished) | Files | Subject |
| --- | --- | --- |
| `bf7934c2e1eafff8eed6e1e4bf397af912460a86` | 8 | repr: Drop a form by a loop, whatever its depth |
| `0d89782531023ec494d94e117a880b7c0dc01789` | 17 in all | compile: Hold nesting to a count, the same on every stack |

---

<small>See more: [Upstream `eval_depth.rs`][evaldepth] `a1abcc8d` · [Upstream `compile.rs`][compile] `a1abcc8d` · [`stacker`](https://crates.io/crates/stacker)</small>

[readermod]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/reader/mod.rs
[control]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/node/control.rs
[flow]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/expand/flow.rs
[repr]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/repr.rs
[evaldepth]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/eval_depth.rs
[compile]: https://github.com/romacs-org/romacs/blob/a1abcc8d3e0dd1bc9c4b602b687022877ee9501c/crates/romacs-vm/src/compile.rs
