"""Cursor motion: a key to the first present showing the caret at its destination.

C-f and C-n in the Emacsen, Right and Down in Zed and the terminals, whose
raw `cat` echoes the arrow's CSI so the terminal moves its own cursor. The
destination is where the caret settles after the key; the endpoint is the
first present that shows it there, decided from pixels as the letter
endpoint is."""
from dataclasses import dataclass, replace
import time

from lab import CONTROL, HEIGHT, wait
from score import Box, crop, cursor, frame_slots, held_summary, ink
from trials import (HELD_SETTLE_NS, MAX_SETTLE_NS, SETTLE_NS, around, frame_evidence,
                    frame_problem, settle, target_time, terminal_reset)

EMACSEN = ("gnu", "romacs")
# evdev codes
F, B, N, P, LEFT, RIGHT, UP, DOWN = 33, 48, 49, 25, 105, 106, 103, 108
BACK_HOLD_NS = 2_000_000
# Shorter than a held letter: about seven steps, so a caret moving down
# from the middle of the window stays clear of every app's scroll margin.
HELD_MOTION_NS = 510_000_000


@dataclass(frozen=True)
class Motion:
    axis: int  # 0: one cell along the row; 1: one row down
    key: tuple  # (evdev code, modifiers) in the Emacsen
    back: tuple
    arrow: tuple  # the same motion in the other apps
    arrow_back: tuple

    def keys(self, app):
        """The key that makes this motion in APP, and the one that undoes it."""
        return (self.key, self.back) if app in EMACSEN else (self.arrow, self.arrow_back)


MOTIONS = {
    "forward": Motion(0, (F, CONTROL), (B, CONTROL), (RIGHT, 0), (LEFT, 0)),
    "down": Motion(1, (N, CONTROL), (P, CONTROL), (DOWN, 0), (UP, 0)),
}
PHASES = ("forward", "forward-held", "down", "down-held")
DOWN = ("down", "down-held")


def region(marker, motion, held) -> Box:
    """The readback region a motion's caret moves in: the letter row for
    forward motion, else a narrow column of rows below the caret, as many
    as a held key's repeats reach."""
    if motion.axis == 0:
        return marker.roi
    x, y, _, height = marker.caret
    left, top = max(0, x - 4*marker.pitch), max(0, y - 8)
    rows = 11 if held else 4
    return left, top, 12*marker.pitch, min(HEIGHT - top, rows*height + 16)


def near(a: Box | None, b: Box | None) -> bool:
    return bool(a and b) and abs(a[0]-b[0]) <= 1 and abs(a[1]-b[1]) <= 1


def moved_problem(origin: Box, destination: Box, axis: int, pitch: int) -> str | None:
    """Why DESTINATION is not one motion from ORIGIN, or None. A caret moving
    down may change column (a shorter line pulls it left), never row
    forward."""
    if destination[2] > origin[2] + 2 or destination[3] > origin[3] + 2:
        return "more than one caret drawn"
    if near(destination, origin):
        return "caret stayed at its origin until the settle deadline"
    if axis == 0:
        if abs(destination[1] - origin[1]) > 1 or abs(destination[0] - origin[0] - pitch) > 2:
            return "caret did not move one cell forward on its row"
    elif not 0 < destination[1] - origin[1] <= 3*origin[3]:
        return "caret did not move one row down"
    return None


def row_ink(frame, destination: Box, pitch: int) -> bool:
    """Whether the destination row shows ink right of the caret: a wrapped
    line's continuation, where the next line itself is blank."""
    x, y, _, height = destination
    left, _, width, _ = frame.roi
    span = min(6*pitch, left + width - (x + pitch))
    cells = crop(frame, (x + pitch, y, span, height)) if span > 0 else None
    return bool(cells and any(ink(cells)))


def arrival(frames, t0: int, origin: Box, axis: int, pitch: int):
    """Score one motion key pressed at T0 from FRAMES: the caret must stand
    at ORIGIN before it and settle one motion away; `tL_ns` is the first
    present at or after T0 that shows it there."""
    before = [f for f in frames if f.ns < t0]
    after = [f for f in frames if f.ns >= t0]
    record = dict(t0_ns=t0, origin=origin, destination=None, tC_ns=None, tL_ns=None)
    if not before or before[-1].pixels is None:
        return record | dict(reason="missing pixels before the key")
    if not near(cursor(before[-1]), origin):
        return record | dict(reason="caret not at its origin before the key")
    carets = [cursor(f) for f in after]
    if len(carets) < 2 or carets[-1] is None or carets[-1] != carets[-2]:
        return record | dict(reason="caret did not settle")
    destination = record["destination"] = carets[-1]
    if problem := moved_problem(origin, destination, axis, pitch):
        return record | dict(reason=problem)
    for frame, caret in zip(after, carets):
        if frame.pixels is None:
            return record | dict(reason="missing pixels before the caret's arrival")
        if near(caret, destination):
            break
    stamps = [f.ns for f in after]
    slots = frame_slots(stamps, t0, frame.ns)
    reason = None if slots["second_possible_ns"] else "fewer than two possible presents after key down"
    return (record | dict(tC_ns=frame.ns, tL_ns=frame.ns, reason=reason,
                          destination_row_ink=row_ink(after[-1], destination, pitch)) | slots)


def held_steps(frames, t0: int, origin: Box, axis: int, pitch: int):
    """The steps a held motion key's repeats took from ORIGIN, each with the
    first present showing it, and why the sequence is unusable, or None.
    Moves shown together count as steps at one present, as letters shown
    together do. A row is the smallest move down seen."""
    moves, at, gap = [], origin, False
    for frame in (f for f in frames if f.ns >= t0):
        caret = cursor(frame)
        if frame.pixels is None:
            gap = True
            continue
        if caret is None or abs(caret[axis] - at[axis]) <= 1:
            continue
        if caret[axis] < at[axis] or axis == 0 and abs(caret[1] - origin[1]) > 1:
            return [], "caret moved against the held key"
        if axis == 1 and caret[1] - at[1] < origin[3] // 2:
            return [], "caret moved by part of a row: the view scrolled"
        moves.append((frame.ns, caret[axis] - at[axis], gap))
        at, gap = caret, False
    unit = pitch if axis == 0 else min((delta for _, delta, _ in moves), default=1)
    steps = []
    for ns, delta, missed in moves:
        for index in range(max(1, round(delta / unit))):
            steps.append(dict(tL_ns=ns, reason="missing pixels before this step" if missed and not index else None))
    return steps, None


def tap_end(lab, view, t0):
    """When the caret has stood still away from its origin for three
    presents, or the settle deadline."""
    earliest, deadline = t0 + SETTLE_NS, t0 + MAX_SETTLE_NS
    while time.monotonic_ns() < deadline:
        frames = lab.tape.frames(view.roi, earliest)
        recent = [cursor(f) for f in frames[-3:]]
        if len(recent) == 3 and recent[0] and len(set(recent)) == 1 and not near(recent[0], view.caret):
            return frames[-1].ns + 1
        time.sleep(.006)
    return deadline


def tap_trial(lab, view, app, key, motion, target):
    event = lab.keys.presses([key], target)[0]
    t0 = event["sent_ns"]
    stop = tap_end(lab, view, t0)
    frames = around(settle(lab, view, t0 - 70_000_000, stop, app), t0, stop)
    record = arrival(frames, t0, view.caret, motion.axis, view.pitch)
    cutoff = max(record["tL_ns"] or stop, record.get("second_possible_ns") or 0)
    record["reason"] = record["reason"] or frame_problem([f for f in frames if f.ns <= cutoff])
    return record | dict(injection=event, end_ns=stop, presents=frame_evidence(frames))


def held_trial(lab, view, app, key, motion, target):
    event = lab.keys.press(key[0], mods=key[1], target=target, hold_ns=HELD_MOTION_NS)
    t0 = event["sent_ns"]
    stop = event["released_ns"] + HELD_SETTLE_NS
    frames = around(settle(lab, view, t0 - 70_000_000, stop, app), t0, stop)
    steps, problem = held_steps(frames, t0, view.caret, motion.axis, view.pitch)
    stamps = [step["tL_ns"] if not step["reason"] else None for step in steps]
    joined = [stamp for stamp in stamps if stamp is not None]
    if not problem and (len(joined) < 2 or joined != sorted(joined)):
        problem = "held key lacks an ordered, settled repeat sequence"
    return dict(t0_ns=t0, end_ns=stop, injection=event, steps=steps, tL_ns=stamps[0] if stamps else None,
                held=held_summary(stamps),
                repeat_present_delay_ms=(stamps[1]-stamps[0])/1e6 if len(stamps) >= 2 and all(stamps[:2]) else None,
                repeat_steady=held_summary(stamps[1:]), reason=problem, presents=frame_evidence(frames))


def caret_now(lab, view, since):
    """The caret of the last three presents since SINCE when they agree."""
    recent = [cursor(f) for f in lab.tape.frames(view.roi, since)[-3:]]
    return recent[0] if len(recent) == 3 and len(set(recent)) == 1 else None


def settled_caret(lab, view, app, label, accept=lambda caret: True, timeout=4):
    """The caret once three presents since now agree on one ACCEPT takes;
    an error naming the last caret seen at the TIMEOUT."""
    since, seen = time.monotonic_ns(), []
    def check():
        seen.append(caret_now(lab, view, since))
        return seen[-1] if seen[-1] and accept(seen[-1]) else None
    try:
        return wait(check, label, timeout, app)
    except RuntimeError as exc:
        raise RuntimeError(f"{exc}: last caret {next((c for c in reversed(seen) if c), None)}, "
                           f"origin {view.caret}") from None


def at_origin(lab, view, app):
    settled_caret(lab, view, app, "caret settled at its origin", lambda caret: near(caret, view.caret))


def go_back(lab, view, app, root, spec, back, axis):
    """Return the caret to its origin: the terminal's out-of-band reset, or
    the undoing key once for each motion the caret still stands away, each
    shown before the next is pressed."""
    if spec.terminal:
        terminal_reset(root)
        return at_origin(lab, view, app)
    caret = settled_caret(lab, view, app, "caret before returning")
    for _ in range(60):
        if near(caret, view.caret):
            return None
        if abs(caret[axis] - view.caret[axis]) <= 1:
            raise RuntimeError(f"caret returned beside its origin: {caret}, not {view.caret}")
        if caret[axis] < view.caret[axis]:
            raise RuntimeError(f"caret returned past its origin: {caret} before {view.caret}")
        lab.keys.press(back[0], mods=back[1], hold_ns=BACK_HOLD_NS)
        moved_from = caret
        caret = settled_caret(lab, view, app, "caret moved by a return key",
                              lambda now: not near(now, moved_from))
    raise RuntimeError("caret did not return to its origin")


def phase(lab, marker, app, root, spec, row, seed):
    """Drive the motion workload ROW: taps of one motion key, or one held."""
    held = row.endswith("-held")
    motion = MOTIONS[row.removesuffix("-held")]
    key, back = motion.keys(spec.app)
    view = replace(marker, roi=region(marker, motion, held))
    lab.capture(view.roi)
    for _ in range(1 if held else 20 if spec.smoke else 120):
        at_origin(lab, view, app)
        target = target_time(seed, spec.refresh)
        yield (held_trial if held else tap_trial)(lab, view, app, key, motion, target)
        lab.tape.discard_before(time.monotonic_ns())
        go_back(lab, view, app, root, spec, back, motion.axis)
