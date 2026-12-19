# The Romacs Execution Environment

When documentation says “the main VM is busy,” it does **not** mean every part of Romacs has stopped. The host may still receive input, a worker VM may still compute, the render thread may still paint an old frame, and an external process may still run.

The missing idea is an **execution map**: which actors exist, what state each one owns, and which operations must wait for the main VM.

This guide introduces that map before discussing individual concurrency mechanisms.

## 1. These names describe different kinds of things

| Name | What it is | Primary role |
| --- | --- | --- |
| Main or owning VM | A Lisp execution environment and owner of authoritative editor effects | Execute commands and preserve sequential Lisp-visible semantics |
| Worker VM isolate | An isolated Lisp execution environment | Compute over frozen inputs and return data |
| Native render thread | A native execution thread | Consume snapshots and scene data |
| External process | An independent operating-system process | Run foreign programs with their own state and lifetime |
| Host-parked turn | A suspended, resumable computation | Wait without occupying the native stack or blocking unrelated editor activity |
| Application host | The native application coordinator | Receive events and schedule VM, timer, and paint work |

A VM is not the same concept as an operating-system thread. A parked turn is not another VM. A worker VM is not a renderer.

The “main” VM is not main because it is the only place where work happens. It is main because **it owns the authoritative Lisp world and the order of Lisp-visible editor effects**.

## 2. The whole map

<ArchifyDiagram name="execution-environment" />

Read the owners first, then the data or messages crossing each boundary.

The shared rule is:

> Cross a boundary with owned data or messages, not a hidden write path into another actor's state.

## 3. Application host: receiving input is not executing a command

The host receives native keyboard and pointer events, starts the application, handles timers and batch execution, and schedules VM and paint work. It does not evaluate Emacs Lisp or decide major-mode policy.

Pressing `C-x b` therefore involves three different events:

```text
Host receives the key
   ↓
Main VM executes the buffer-switch command
   ↓
A new display result is prepared and presented
```

If the main VM is occupied, the host can receive the key while the command still waits. Receiving input does not prove that the authoritative buffer has changed.

## 4. Main VM and editor state: execution versus storage

The main VM executes commands, major modes, redisplay-related Lisp, mode-line `:eval`, timers, and window-change hooks. It applies Lisp-visible effects to authoritative state at defined boundaries.

`romacs-store` holds the data: versioned text, markers, text properties, overlays, undo information, transactions, and buffer write claims. It does not evaluate Lisp.

```text
Main VM       decides and executes an edit
Editor state  stores the resulting authoritative data
Renderer      consumes a display version derived from that data
```

Arbitrary Lisp mutation stays on the owning VM. Otherwise independent workers could race to change text, undo, markers, and buffer-local state, breaking sequential command semantics.

### What “the main VM is occupied” means

It means the VM is running work that cannot currently yield, so other operations **that need that VM** must wait. It does not imply that every native thread or external process is blocked.

## 5. Worker VM: independent computation, owned results

Worker VMs are intended for pure, CPU-bound Elisp over frozen inputs. Suitable work includes parsing, searching, synchronization, and transformations whose outputs are data.

```text
Main VM: authoritative buffer v20
   │
   │ frozen input
   ▼
Worker VM: compute from v20
   │
   │ versioned result
   ▼
Main VM: validate, apply, reject, or recompute
```

A worker cannot directly mutate live buffers, share arbitrary mutable Lisp objects with the owning VM, or access host resources as though it were the owner.

Newer edits can make its result stale. The worker's completion time does not make an old result valid; the owning VM checks whether the result still describes the relevant state.

### When is a worker appropriate?

A task is a candidate when:

1. Its expensive part is CPU computation rather than a synchronous external wait.
2. Its inputs can be frozen and sent across the boundary.
3. Its output is data rather than arbitrary mutation of live state.
4. The owner can attach version information and decide whether the result is still useful.

One concrete Romacs example is large-file fontification. The main VM can provide a buffer snapshot while the editor is idle; the worker runs the relevant mode and fontification machinery and returns text properties in batches. The main VM validates those results and can finish incomplete ranges itself instead of waiting indefinitely.

Workers are not created merely because some arbitrary Lisp is slow. The task must first fit this isolation contract.

## 6. Render thread and GPU: presentation without Lisp callbacks

The render thread consumes immutable snapshots and scene data. It does not evaluate mode-line Lisp, ask a major mode for missing faces, or mutate buffers to repair a frame.

It can consume the newest valid snapshot, coalesce work, and drop superseded frames. The GPU is farther downstream performing graphics work; it is not another Lisp execution environment.

A slow renderer can delay a new picture while the main VM continues editing. A slow synchronous computation on the main VM has a different effect: commands needing that VM wait even if they would never change the screen.

## 7. External processes: independent state, explicit events

External processes own their state and lifetime. They communicate through bytes, exit status, and filter or sentinel events. A child process never edits a buffer directly.

For example, a terminal can change a Git repository's current branch independently of Romacs. The external Git state has changed, but a Romacs mode line will not reflect it until Lisp runs and a new display result is produced.

## 8. Parked turns: waiting is not always occupying

A slow synchronous computation and an asynchronous wait are different.

### Synchronous, non-yielding work

```text
Main VM: run Lisp ───────────────→ finish
```

Other commands needing the main VM wait. This remains true even for a command such as `setq` that has no visible display effect.

### A host-parked wait

```text
Start asynchronous operation
   ↓
Park the resumable turn with the host
   ↓
Allow unrelated editor activity
   ↓
Completion arrives with identity and version information
   ↓
Resume the turn at an explicit point
```

A parked turn is not a new thread or VM. It is a saved computation. Parking lets an I/O wait avoid occupying the native stack or blocking unrelated editor activity, while resume and result application still preserve ownership and freshness rules.

Whether a slow external operation blocks the main VM therefore depends on how the wait is expressed, not merely on whether an external process exists.

## 9. Can mode-line `:eval` move to a worker VM?

**Only after the computation has been redesigned to fit the worker contract. Current Romacs mode-line `:eval` runs in the main VM during display preparation; it is not automatically moved to a worker.**

Arbitrary `:eval` code may read the current buffer, point, selected window or frame, narrowing, processes, or user-defined Lisp state. It may also mutate state or request host resources. A worker cannot simply receive that live context and reproduce the same semantics independently.

### A pure CPU computation can be redesigned

Suppose the expensive computation uses only a frozen project summary and returns a string:

```text
Main VM captures frozen inputs and a version
   ↓
Worker computes a mode-line string
   ↓
Main VM checks whether the result is still relevant
   ↓
A later snapshot uses the validated result
```

While the worker computes, the main VM can do other work. But the mode line must have a defined interim behavior: show the previous value, show a placeholder, or omit that item. This changes synchronous “evaluate now for this redisplay” behavior into asynchronous, versioned delivery.

### Arbitrary context-dependent `:eval` is not automatically eligible

If the form reads or mutates live editor state, freezing all relevant inputs may be difficult or impossible without changing behavior. Moving it to a worker is then not a transparent optimization; it is a semantic redesign.

### Slow I/O usually calls for a different mechanism

If the delay is caused by waiting for Git, a language server, or another external process, a CPU worker does not remove the wait. The design instead needs an external-process protocol, asynchronous completion, and potentially a parked turn, together with cancellation, bounded queues, and stale-result handling.

Starting another VM therefore does not magically make arbitrary `:eval` non-blocking. **The code's inputs, effects, and freshness contract determine whether it can leave the owning VM.**

## 10. Four kinds of “busy”

| Who is busy? | Can the main VM execute a new command? | What happens elsewhere? |
| --- | --- | --- |
| Main VM in synchronous, non-yielding Lisp | No; that command waits | Host can receive input; workers, rendering, and external processes can continue |
| Worker VM | Yes | Its result still needs owner-side freshness validation before application |
| Render thread | Yes | An old frame may remain visible; newer frames can supersede it |
| External process | Depends on the wait design | A synchronous wait can occupy the VM; a parked asynchronous wait permits unrelated activity |

This is why “the operation does not update the screen” does not imply “the operation avoids a busy main VM.” The question is **which owner must execute or apply it**.

## 11. The short version

> The host receives and schedules work. The main VM executes authoritative Lisp commands and applies editor effects. Editor state stores the resulting data. Worker VMs compute over frozen inputs and return versioned data. The render thread consumes prepared display data without Lisp. External processes communicate through events. A parked turn saves a waiting computation so unrelated work can continue. Independent execution never grants a hidden write path into the main VM's world.

## 12. Check your understanding

1. Why does receiving a key in the host not prove that a command has executed?
2. Why is the main VM not simply another name for the whole Romacs process?
3. Why can a worker finish computing while the main VM is busy but fail to apply its result immediately?
4. Why does a non-visual `setq` still wait behind synchronous main-VM Lisp?
5. What conditions make a task suitable for a worker VM?
6. Why cannot arbitrary mode-line `:eval` be moved to a worker without changing semantics?
7. What is the difference between a worker VM and a parked turn?

### Continue reading

- [Immutable Frames in Romacs](/architecture/learning-from-emacs)
- [Turns and Waits](/architecture/runtime/turns-and-waits)
- [Worker VMs](/architecture/runtime/worker-vms)
- [Concurrency Mechanisms](/architecture/concurrency/mechanisms)
- [Process and Render Execution](/architecture/concurrency/process-render)
