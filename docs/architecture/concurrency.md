# Concurrency and Responsiveness

Romacs separates sequential editor semantics from parallel execution. The main VM remains the owner of Lisp-visible state, while parked turns, worker VMs, native engines, external processes, and the render thread handle work that can safely run elsewhere.

## Concurrency mechanisms

| Mechanism | Ownership model | Appropriate work |
| --- | --- | --- |
| Host-parked turns | Main VM resumes at explicit suspension points | Commands and asynchronous editor operations |
| Per-buffer write claims | Mutation is serialized for each buffer | Text edits and buffer-local transactions |
| Worker VM isolates | Frozen snapshots and message passing | CPU-bound pure Elisp computation |
| Native threads | Narrow, component-owned state | Rendering, spell checking, and bounded native work |
| External processes | Service-owned state and bounded protocols | Agents, browser runtimes, keeper, and foreign ecosystems |

Choosing a mechanism starts with ownership. Work that must mutate arbitrary Lisp state belongs on the owning VM. Work that can consume immutable data is a candidate for an isolate or native component. Work with an independent runtime or failure domain belongs out of process.

## Parking instead of nested blocking

A command may reach an I/O wait while unrelated buffers remain usable. Host parking removes the suspended computation from the native stack and lets the host schedule other turns. This avoids the responsiveness traps of recursive event loops and synchronous waits.

A parked operation still needs disciplined completion semantics:

- completion arrives as an event or resumable result;
- the owner applies visible state changes at a clean boundary;
- cancellation and quit must reach the wait;
- stale completions must be detected after restart or ownership changes.

## Buffer claims

Per-buffer write claims prevent concurrent mutation of the same buffer while allowing independent work elsewhere. Claims are not a global editor lock. Designs should keep their scope narrow and avoid holding one across an unbounded wait.

A transaction that spans multiple resources needs a defined acquisition and completion order. It must not introduce lock-order cycles or expose partially applied state to snapshots.

## Worker isolation

Isolates operate on frozen snapshots and communicate through messages. This makes background results explicit inputs and outputs rather than hidden writes to live editor state. A result is applied by the main owner only if it still corresponds to the state from which it was derived.

Snapshot-derived requests and results therefore need versioning or an equivalent staleness check. Parallel computation must not allow an old result to overwrite newer edits.

## Process and render execution

Native asynchronous processes use Romacs's process, channel, filter, and sentinel model. Their host events resume or notify the owning VM; they do not independently mutate buffers. Process lifetime and supervision remain explicit whether a child is tied to the editor or managed by another service.

The display render thread is separate from the VM and receives immutable snapshots. It must apply backpressure by coalescing or dropping superseded presentation work rather than allowing frame queues to grow without bound.

## Required design checks

Before adding concurrent work, document:

1. the owner of every mutable input and output;
2. the snapshot or protocol crossing each execution boundary;
3. cancellation, timeout, and stale-result behavior;
4. queue limits and backpressure;
5. process or thread failure behavior;
6. actual platform support, without treating a shared design as proof of implementation.

## Sources

- [Turns, claims, isolates, and display flow](https://github.com/romacs-org/romacs/blob/master/ARCHITECTURE.md)
