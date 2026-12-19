# Lesson 3: Move Computation or Stop Waiting?

A worker VM and a parked turn can both improve responsiveness, but they solve different bottlenecks.

> A worker changes **who computes**. Parking changes **whether the main VM must stand still while waiting**.

## 1. First find where time goes

### CPU-bound work

```text
Main VM: compute compute compute …
```

Examples include parsing a large frozen input, searching a large text snapshot, or transforming data. A worker may help if the task is pure and isolated.

### I/O-bound work

```text
Main VM: send request → wait for an external result
```

Examples include Git, a language server, HTTP, and file or network I/O. The main problem is the wait, so the design needs asynchronous completion and potentially a parked turn.

## 2. When is a worker suitable?

A task fits the worker contract when:

1. Its expensive part is CPU computation.
2. Its inputs can be frozen.
3. Its output is data, not arbitrary mutation of live state.
4. The owner can attach versions and reject stale results.

```text
Frozen input → pure worker computation → versioned data → owner validates
```

A small `setq`, an edit at the current point, or arbitrary context-dependent `:eval` does not become a worker task merely because it might be slow.

## 3. What must parking cooperate with?

Parking requires cooperation from three layers:

| Layer | Role |
| --- | --- |
| Elisp | Reach a waiting point exposed by an API that supports parking |
| Rust VM | Decide whether the current run may park and save the resumable engine and turn state |
| Host | Enable parkable execution, retain the turn ID, schedule other work, and resume with a completion |

This is not an Elisp annotation that can suspend any code at any instruction. An arbitrary synchronous API still blocks, and a two-second CPU `:eval` has no external waiting point to park at.

Conceptually it resembles `async/await`: Elisp reaches a supported wait, the VM preserves the continuation, and the host later resumes it. The original computation continues rather than becoming an unrelated new command.

## 4. Decision guide

| Task | Preferred model | Reason |
| --- | --- | --- |
| Pure search over a frozen 20 MB text | Worker VM | CPU work with data input and output |
| Ask a language server for diagnostics | External request + parked turn | Most time is an external wait |
| Insert a character at the current point | Main VM | It mutates authoritative state and depends on live context |
| Cheap mode-line formatting | Main VM | Isolation overhead would exceed the work |
| Pure expensive mode-line summary over frozen data | Worker after redesign | Interim display and freshness must be defined |
| Arbitrary mode-line `:eval` using live context | Main VM unless redesigned | A worker cannot reproduce the live context transparently |

## 5. The mechanisms can compose

A main VM may send work to a worker and park while awaiting its result. The worker moves computation; parking avoids standing still for that result. Not every worker task requires parking, and not every parked turn involves a worker.

Both models still need cancellation, bounded queues, completion identity, freshness checks, and an explicit owner for visible effects.

## 6. Common misunderstandings

- **“Parking makes arbitrary Lisp asynchronous.”** Only supported waiting points can park.
- **“A worker can directly update the real buffer when done.”** The owner validates and applies results.
- **“Every slow operation needs a worker.”** I/O waits need a different mechanism.
- **“A parked A and a running B execute in parallel on the main VM.”** The VM interleaves turns at explicit boundaries.

## Self-check

1. Why is a frozen-text search a better worker candidate than a Git request?
2. Why can synchronous I/O still block even when parking exists?
3. What must Elisp, the Rust VM, and the host each provide for parking?
4. Why does moving a mode-line computation to a worker require an interim display policy?

Next: [Lesson 4: Query a Flight](/tutorial/flight-query).
