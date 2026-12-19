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

Examples include Git, a language server, HTTP, and file or network I/O. The main problem is the wait, so the design needs asynchronous completion. If the original command remains alive to receive the result, it may also use a parked turn.

## 2. The actual worker API and an example

A task fits the worker contract when:

1. Its expensive part is CPU computation.
2. Its inputs can be frozen.
3. Its output is data, not arbitrary mutation of live state.
4. The owner can attach versions and reject stale results.

```text
Frozen input → pure worker computation → versioned data → owner validates
```

Romacs provides `isolate-spawn` to run a function in a worker isolate and return a future. This example follows the TODO counter in the official performance guide:

```lisp
(defvar-local my-todo-count nil)

(defun my-count-todos ()
  (let* ((source (current-buffer))
         (snapshot (buffer-snapshot))
         (job (isolate-spawn
               '(lambda (text)
                  (let ((case-fold-search nil) (start 0) (n 0))
                    (while (string-match "TODO" text start)
                      (setq start (match-end 0) n (1+ n)))
                    n))
               (snapshot-string snapshot))))
    (unwind-protect
        (let ((count (isolate-await job)))
          (when (buffer-snapshot-current-p snapshot source)
            (with-current-buffer source
              (when (and (= (point-min) (snapshot-begin snapshot))
                         (= (- (point-max) (point-min))
                            (length (snapshot-string snapshot))))
                (setq my-todo-count count)))))
      (unless (isolate-future-done-p job)
        (isolate-future-cancel job)))))
```

This code demonstrates four important points:

- `buffer-snapshot` and `snapshot-string` freeze the input, so the worker does not search text that the main VM is concurrently changing.
- `isolate-spawn` accepts a symbol or quoted lambda form; here the worker receives plain text and counts TODO markers.
- `isolate-await` waits for the future's result. The host can run other commands during the wait; the main VM is not busy-spinning.
- Before applying the result, `buffer-snapshot-current-p` and the narrowing checks ensure that the source still matches the snapshot. `unwind-protect` cancels unfinished work.

A small `setq`, an edit at the current point, or arbitrary context-dependent `:eval` does not become a worker task merely because it might be slow.

## 3. Actual APIs for waiting and yielding

| Need | Verified API | Role |
| --- | --- | --- |
| Run pure computation in a worker | `isolate-spawn` | Start work and return a future |
| Keep the original command and wait for a worker | `isolate-await` | Obtain the result while the host can run other commands |
| Handle a worker result by completion notification | `isolate-on-done` | Register a callback; it can use `(isolate-await done 0)` to obtain the result |
| Wait for external process output | `accept-process-output`, `call-process` | Supported waits can automatically park in a parkable turn |
| Yield from a long main-VM command in batches | `romacs-yield` | Cooperatively yield at a parkable boundary, not wait for a particular HTTP response |

Wrapping arbitrary code in an invented name cannot turn it into resumable asynchronous work. You must use an API that Romacs actually provides and that supports the current kind of wait.

Parking requires cooperation from three layers:

| Layer | Role |
| --- | --- |
| Elisp | Reach a waiting point exposed by an API that supports parking |
| Rust VM | Decide whether the current run may park and save the resumable engine and turn state |
| Host | Enable parkable execution, retain the turn ID, schedule other work, and resume with a completion |

An arbitrary synchronous API can still block, and a two-second CPU `:eval` has no external waiting point to park at. Conceptually, parking resembles `async/await`: Elisp reaches a supported wait, the VM preserves the continuation, and the host later resumes the original computation.

## 4. Decision guide

| Task | Preferred model | Reason |
| --- | --- | --- |
| Pure search over a frozen 20 MB text | Worker VM | CPU work with data input and output |
| Ask a language server for diagnostics | Asynchronous callback, or a supported wait + parked turn | Most time is an external wait |
| Insert a character at the current point | Main VM | It mutates authoritative state and depends on live context |
| Cheap mode-line formatting | Main VM | Isolation overhead would exceed the work |
| Pure expensive mode-line summary over frozen data | Worker after redesign | Interim display and freshness must be defined |
| Arbitrary mode-line `:eval` using live context | Main VM unless redesigned | A worker cannot reproduce the live context transparently |

## 5. The mechanisms can compose

A main VM may send work to a worker and wait with `isolate-await`. The worker moves computation; parking avoids standing still for that result. With `isolate-on-done`, the original command can instead finish and a callback can run later, so the original turn need not be preserved.

Not every worker task requires parking, and not every parked turn involves a worker. Both models still need cancellation, bounded queues, completion identity, freshness checks, and an explicit owner for visible effects.

## 6. Common misunderstandings

- **“Parking makes arbitrary Lisp asynchronous.”** Only supported waiting points can park.
- **“`romacs-yield` waits for a particular request.”** It lets a long command yield between batches.
- **“A worker can directly update the real buffer when done.”** The owner validates and applies results.
- **“Every slow operation needs a worker.”** I/O waits need a different mechanism.
- **“A parked A and a running B execute in parallel on the main VM.”** The VM interleaves turns at explicit boundaries.

## Self-check

1. Why is a frozen-text search a better worker candidate than a Git request?
2. How do `isolate-await` and `isolate-on-done` differ in the lifetime they require from the original command?
3. Why can synchronous I/O still block even when parking exists?
4. Why does moving a mode-line computation to a worker require an interim display policy?

Next: [Lesson 4: Query a Flight](/tutorial/flight-query).
