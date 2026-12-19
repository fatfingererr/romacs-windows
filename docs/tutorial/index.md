# Romacs Tutorial for Emacs Beginners

This tutorial builds the mental models needed to understand Romacs without starting from implementation details. You only need basic Emacs ideas—buffers, commands, and a little Elisp—and no prior concurrency or Rust knowledge.

Each lesson follows the same pattern: an intuition, a concrete example, a flow diagram, a common misunderstanding, and a short self-check.

## Learning route

| Lesson | Question | What you should be able to explain |
| --- | --- | --- |
| [1. Immutable Frames](/tutorial/immutable-frames) | How can the editor change while an old frame is being painted? | Stable display versions, stale frames, and why dropping a frame does not lose an edit |
| [2. The Execution Environment](/tutorial/execution-environment) | Who executes a command, computes in the background, or paints a frame? | The roles of the host, main VM, editor state, worker VM, renderer, and external process |
| [3. Computation or Waiting](/tutorial/computation-or-waiting) | Should slow work use a worker VM or a parked turn? | CPU-bound versus I/O-bound work, frozen inputs, and explicit waiting points |
| [4. Flight Query](/tutorial/flight-query) | What does a complete asynchronous command look like? | Starting a request, running a completion callback, checking freshness, and updating a buffer |

## How to study

1. Read one lesson at a time and draw its flow in your own words.
2. Answer the self-check before moving on.
3. Do not just memorize API names; focus on ownership, waiting points, and result freshness.
4. Use the architecture guides only after the mental model feels clear.

## Tutorial and architecture guides

The tutorial teaches **how to reason** about the system. The architecture section records the more precise contracts. Two useful companions are [Immutable Frames in Romacs](/architecture/learning-from-emacs) and [The Romacs Execution Environment](/architecture/execution-environment).

Start with [Lesson 1: Immutable Frames](/tutorial/immutable-frames).
