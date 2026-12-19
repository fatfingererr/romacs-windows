# Lesson 2: The Execution Environment

“The main VM is busy” does not mean all of Romacs has stopped. To understand that sentence, you need an execution map: which actors exist, what each one owns, and which operations must wait.

## 1. Meet the actors

| Actor | Responsibility | Cannot do |
| --- | --- | --- |
| Application host | Receive native events and schedule VM, timer, and paint work | Evaluate Elisp or decide editing policy |
| Main / owning VM | Execute commands and apply authoritative Lisp-visible effects | Let independent actors mutate its world arbitrarily |
| `romacs-store` | Hold text, markers, properties, overlays, undo, and versions | Execute Lisp or draw pixels |
| Worker VM isolate | Compute over frozen inputs and return data | Directly mutate live buffers or use host resources as the owner |
| Render thread / GPU | Consume prepared display data | Evaluate Lisp or mutate buffers |
| External process | Run independently with its own state | Directly edit a Romacs buffer |
| Parked turn | Preserve a resumable computation at an explicit wait | Count as another VM or OS thread |

The main VM is a logical execution owner, not another name for the whole Romacs process or an OS thread.

## 2. The map

```text
Host receives input
   ↓ schedules work
Main VM executes commands
   ↓ applies effects
romacs-store holds authoritative state
   ↓ display preparation
FrameSnapshot → layout → scene → render thread / GPU

Main VM ─frozen input→ Worker VM
Main VM ←versioned result─ Worker VM

External process ─bytes/status/events→ Main VM
```

Every boundary passes owned data or messages. None grants a hidden write path into another owner's state.

## 3. Receiving a key is not executing it

Suppose you press the key sequence to switch buffers:

```text
Host receives the key
   ↓
Main VM executes the switch command
   ↓
Current buffer changes in authoritative state
   ↓
A new display snapshot is prepared
```

If the main VM is running synchronous Lisp, the host may receive the key while the switch command still waits. If the renderer is busy but the main VM is free, the switch can execute before its new picture is ready.

These are different events:

- Input received
- Command executed
- State changed
- New frame displayed

## 4. What blocks what?

| Busy actor | Can the main VM execute another command? | Why |
| --- | --- | --- |
| Main VM in synchronous, non-yielding Lisp | No | That VM is the required executor |
| Worker VM | Yes | The worker is isolated; its result still needs validation |
| Render thread | Yes | The main VM can produce newer state while an old frame is painted |
| External process | Depends | A synchronous wait can occupy the VM; a parked asynchronous wait can free it |

A command does not escape a busy main VM merely because it has no visual effect. Even `setq` must wait if it needs the same owning VM.

## 5. Workers return proposals, not commands

```text
Main VM sends frozen buffer v20
   ↓
Worker computes from v20
   ↓
Worker returns data tagged with v20
   ↓
Main VM checks current state before applying anything
```

The worker may finish while the main VM is busy. Applying its result to authoritative state still requires the owner, and newer edits may make the result stale.

## 6. Parking is not parallel Lisp execution

A parked turn saves a resumable computation at a supported waiting point. The main VM can then run another turn and resume the original later.

```text
Main VM: A starts → A parks → B runs → A resumes
External:             request in flight ─→ result
```

A and B are interleaved at an explicit boundary, not running simultaneously inside the main VM. External completion also does not write a buffer directly; the owner resumes, validates, and applies effects.

## Self-check

1. Why can the host receive a key without executing its command?
2. Why must a non-visual `setq` wait behind synchronous main-VM Lisp?
3. Why can a worker finish but fail to apply its result immediately?
4. Why is a parked turn not another thread?

Next: [Lesson 3: Computation or Waiting](/tutorial/computation-or-waiting).
