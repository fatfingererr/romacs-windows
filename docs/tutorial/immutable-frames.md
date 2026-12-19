# Lesson 1: Immutable Frames

An immutable frame is like a **photograph of the editor at one instant**. The buffer can keep changing, but the photograph being painted does not change underneath the renderer.

Romacs calls the boundary value `FrameSnapshot`. This is display data, not the Emacs frame object that contains windows.

## 1. Start with a normal Emacs idea

A buffer holds editable text and related state. A command changes that state. Display work then decides what should appear on screen.

Romacs makes the hand-off explicit:

```text
Command changes editor state
   ↓
Display preparation
   ↓
Immutable FrameSnapshot
   ↓
Layout and rendering
```

The snapshot is stable, not necessarily newest. If another command produces a newer state, that state needs a newer snapshot.

## 2. A concrete typing example

```text
Time 1: Editor state is v20
Time 2: Snapshot S20 is sent to the renderer
Time 3: The renderer starts painting S20
Time 4: You type a character and the main VM produces v21
Time 5: Romacs prepares S21
```

S20 remains internally consistent. It may be shown briefly or discarded when S21 is ready. The renderer does not modify the buffer to repair S20.

The central distinction is:

> Dropping an obsolete picture does not drop the command that changed the editor.

```text
Editor history: v20 → v21 → v22 → v23 → v24   (all commands preserved)
Displayed:      S20 ───────────────────→ S24   (middle frames may be skipped)
```

Undo, markers, text properties, and input ordering belong to editor execution, not to whether every intermediate picture was painted.

## 3. Why not share mutable state?

If the renderer read a buffer while commands changed it, the renderer could observe a mixture of old and new rows. Avoiding that would require single-thread ordering, locks, or fine-grained version checks.

The immutable hand-off instead gives presentation one consistent version. Its benefits are clear ownership, safe cross-thread delivery, and easy rejection of stale frames.

Its costs are also real: display data must be prepared and transferred, old frames can retain memory, and work spent on an obsolete frame can be wasted. Immutability does not make every operation faster.

## 4. What about Lisp and fontification?

Emacs Lisp can still participate in display preparation. For example, major-mode rules can attach `face` properties to text before the snapshot is complete.

```text
Text properties and mode-line evaluation
   ↓
FrameSnapshot
   ↓
Pure layout and rendering without Lisp callbacks
```

A `face` is display metadata, not a pixel. The renderer consumes the prepared result; it does not call back into a major mode while painting.

This differs from GNU Emacs redisplay, which can call Lisp directly while deciding what to display. GNU gains on-demand computation and freshness, while accepting tighter coupling between display code and the live Lisp world.

## 5. Common misunderstandings

- **“Immutable means editing stops.”** No. Only the handed-off display version is immutable.
- **“Immutable means latest.”** No. A snapshot can be stable and stale at the same time.
- **“Every intermediate frame must be shown.”** No. The editor needs every ordered edit, not every intermediate picture.
- **“Snapshots eliminate slow Lisp.”** No. Slow Lisp during display preparation can still delay the next snapshot.

## Self-check

1. Why can S20 remain visible after editor state becomes v21?
2. Why can S20 be discarded without losing your keystroke?
3. Why is a `face` property not the same as a pixel?
4. What cost remains even when rendering cannot call Lisp?

Next: [Lesson 2: The Execution Environment](/tutorial/execution-environment).
