"""Calibrate an insertion row, then drive its single, sentence and held keys."""
from dataclasses import dataclass
import os
import socket
import time

from lab import HEIGHT, SHIFT, WIDTH, marker_text, wait
from score import BG, Box, crop, cursor, dominant, held_summary, ink, key_record, refresh_summary

SENTENCE = 'if ("cats run'
TERMINAL_SENTENCE = "fastletters"
EVDEV = dict(zip("qwertyuiopasdfghjklzxcvbnm", (*range(16, 26), *range(30, 39), *range(44, 51))))
EVDEV.update({" ": 57, "(": 10, '"': 40})
BACKSPACE = 14
WARMUP = 66  # F8, private Emacs parse/fontification barrier
HELD_NS = 710_000_000
HELD_SETTLE_NS = 500_000_000
CADENCE_NS = 100_000_000
SETTLE_NS = 150_000_000
MAX_SETTLE_NS = 1_500_000_000
RETURN_HOLD_NS = 2_000_000
PHASES = ("single", "sentence", "held")


@dataclass(frozen=True)
class Row:
    app: str
    fixture: str
    refresh: int
    smoke: bool

    @property
    def terminal(self):
        return self.fixture == "terminal"


@dataclass(frozen=True)
class Marker:
    caret: Box
    pitch: int
    roi: Box
    # The row's paper: a glass layer's surface is not the fixture's background.
    paper: tuple[int, ...] = BG

    def cell(self, x, y=None):
        return x, self.caret[1] if y is None else y, self.pitch, self.caret[3]

    def x(self, column):
        return self.caret[0] + column * self.pitch


def modifiers(char):
    return SHIFT if char in '("' else 0


def press(keys, char, **kwargs):
    return keys.press(EVDEV[char], mods=modifiers(char), **kwargs) | {"char": char}


def terminal_reset(root):
    fd = os.open(root, os.O_PATH | os.O_DIRECTORY)
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as control:
            control.sendto(b"r", f"/proc/self/fd/{fd}/pty-control")
    finally:
        os.close(fd)


def reset(lab, terminal, count, root):
    if terminal:
        terminal_reset(root)
    else:
        for _ in range(count):
            lab.keys.press(BACKSPACE, hold_ns=2_000_000)


def marker_frame(lab, roi, start, process, label, accept, timeout=12):
    def read():
        frames = lab.tape.frames(roi, start)
        recent = [cursor(f) for f in frames[-3:]]
        if len(recent) == 3 and recent[0] and len(set(recent)) == 1 and accept(recent[0]):
            return frames[-1], recent[0]
        return None
    return wait(read, label, timeout, process)


def calibrate(lab, process, root, terminal, *, centered):
    # A newly mapped editor can still show the scratch buffer's top caret
    # before the recentered fixture has reached the compositor.
    # Near the left edge. An editor's row sits past a gutter of line numbers
    # where the app ships one; a terminal's full-height search stays narrow
    # for the output tape's budget.
    roi = (0, HEIGHT//4, 288, HEIGHT//2) if centered else (0, 0, 160, HEIGHT)
    def plausible(p):
        return p[0] < (160 if centered else 120) and 9 <= p[3] <= 44

    start = lab.capture(roi)
    _, base = marker_frame(lab, roi, start, process, "stationary magenta cursor", plausible)
    top = max(0, base[1]-8)
    roi = (0, top, 288, min(HEIGHT-top, base[1]-top+base[3]+8))
    start = lab.capture(roi)
    band, base = marker_frame(lab, roi, start, process, "local calibration band", plausible)
    paper = dominant(band.pixels)
    lab.tape.discard_before(start)
    stamp = press(lab.keys, "a")["sent_ns"]
    glyph, first = marker_frame(lab, roi, stamp, process, "one-cell caret advance",
                                lambda p: p[0] > base[0] and p[1] == base[1])
    step = first[0] - base[0]
    pixels = crop(glyph, (base[0], base[1], step, base[3]))
    if not (4 <= step <= 22 and 9 <= base[3] <= 44 and pixels and any(ink(pixels, paper=paper))):
        raise RuntimeError(f"cursor/glyph geometry failed: {base} -> {first}")
    for _ in range(4):
        stamp = press(lab.keys, "a")["sent_ns"]
    _, fifth = marker_frame(lab, roi, stamp, process, "five-cell caret advance",
                            lambda p: p[0] >= base[0]+5*(step-1) and p[1] == base[1])
    distance = fifth[0] - base[0]
    pitch = round(distance/5)
    if abs(distance-5*pitch) > 1 or abs(step-pitch) > 1:
        raise RuntimeError(f"caret did not follow an integer monospace grid: {base}, {first}, {fifth}")
    reset_at = time.monotonic_ns()
    reset(lab, terminal, 5, root)
    marker_frame(lab, roi, reset_at, process, "calibration reset", lambda p: p == base)
    left = max(0, base[0]-4*pitch)
    region = (left, top, base[0]-left+24*pitch, roi[3])
    if region[0] + region[2] >= WIDTH - 24:
        raise RuntimeError(f"calibrated row outside the work area: {region}")
    lab.tape.discard_before(time.monotonic_ns())
    lab.capture(region)
    return Marker(base, pitch, region, paper)


def frame_evidence(frames):
    return [dict(seq=f.seq, present_ns=f.ns, commit_ns=f.commit_ns,
                 pixels=f.pixels is not None, losses=f.losses) for f in frames]


def frame_problem(frames):
    if not frames or any(f.commit_ns is None for f in frames):
        return "present missing its commit"
    if any(a.seq + 1 != b.seq or a.ns >= b.ns for a, b in zip(frames, frames[1:])):
        return "discontinuous commit sequence or present clock"
    return None


def settle(lab, marker, start, stop, app):
    # Drain the window's last readbacks. A missing frame is evidence for the
    # key scorer, even when the compositor cannot deliver another frame yet.
    deadline = max(time.monotonic_ns(), stop) + 1_000_000_000
    while time.monotonic_ns() < deadline:
        for process in (app, lab.heartbeat):
            if process.poll() is not None:
                raise RuntimeError(f"{process.args[0]} exited {process.returncode}")
        frames = lab.tape.frames(marker.roi, start)
        if frames and frames[-1].ns >= stop:
            tail = [f for f in frames if f.ns < stop][-2:]
            if all(f.pixels is not None or f.losses for f in tail):
                break
        time.sleep(.006)
    return lab.tape.frames(marker.roi, start, stop)


def around(frames, start, end):
    baseline = next((f for f in reversed(frames) if f.ns < start), None)
    return ([baseline] if baseline else []) + [f for f in frames if start <= f.ns < end]


def score_tap(frames, event, end, marker, column, previous=None):
    t0 = event["sent_ns"]
    scope = around(frames, t0, frames[-1].ns+1) if frames else []
    before = scope[0] if scope and scope[0].ns < t0 else None
    visible = [f for f in scope if t0 <= f.ns < end]
    old, new = cursor(before) if before else None, cursor(visible[-1]) if visible else None
    expected = marker.cell(marker.x(column))
    observed = marker.cell(old[0], old[1]) if old else None
    cell = expected
    prior = [cursor(f) for f in frames if f.ns < t0][-2:]
    previous_visible = previous is None or (previous["cell"][0] < (observed or expected)[0]
                                             and not previous["reason"]
                                             and (previous.get("tL_ns") or previous["end_ns"]) <= t0)
    if (observed and observed != expected and prior == [old, old] and previous_visible
            and new and new[1] == old[1] and new[0] >= old[0]+marker.pitch-2):
        baseline = crop(before, observed)
        if baseline is not None and not any(ink(baseline, paper=marker.paper)):
            cell = observed
    blank = event["char"] == " "
    result = key_record(scope, t0, cell, blank=blank, settle_by=end, paper=marker.paper)
    final_caret = cursor(scope[-1]) if scope else None
    if blank and not result["reason"] and (not final_caret or final_caret[0] < cell[0]+marker.pitch):
        result["reason"] = "space did not advance the caret"
    if not blank and not result["reason"] and result.get("second_possible_ns") is None:
        result["reason"] = "fewer than two possible presents after key down"
    first = result.get("tL_ns") or end
    cutoff = max(first, result.get("second_possible_ns") or first)
    required = [f for f in scope if f.ns <= cutoff]
    return result | dict(injection=event, end_ns=end, old_caret=old, new_caret=new,
                         expected_cell=expected, cell_shift_px=(cell[0]-expected[0], cell[1]-expected[1]),
                         reason=result["reason"] or frame_problem(required),
                         presents=frame_evidence([f for f in scope if f.ns <= max(end-1, cutoff)]))


def tap_end(lab, view, t0, done):
    """When three presents agree on a caret DONE takes, at least the settle
    time after T0, or the settle deadline."""
    earliest, deadline = t0 + SETTLE_NS, t0 + MAX_SETTLE_NS
    while time.monotonic_ns() < deadline:
        recent = [cursor(f) for f in lab.tape.frames(view.roi, earliest)[-3:]]
        if len(recent) == 3 and recent[0] and len(set(recent)) == 1 and done(recent[0]):
            return lab.tape.frames(view.roi, earliest)[-1].ns + 1
        time.sleep(.006)
    return deadline


def tap_trial(lab, marker, app, text, target):
    start = time.monotonic_ns()
    replies = lab.keys.presses([(EVDEV[char], modifiers(char)) for char in text], target, cadence_ns=CADENCE_NS)
    events = [reply | {"char": char} for reply, char in zip(replies, text, strict=True)]
    stop = tap_end(lab, marker, events[-1]["sent_ns"], lambda caret: caret[0] >= marker.x(len(text)) - 2)
    frames = settle(lab, marker, start - 70_000_000, stop, app)
    ends = [e["sent_ns"] for e in events[1:]] + [stop]
    rows = []
    for column, (event, end) in enumerate(zip(events, ends)):
        rows.append(score_tap(frames, event, end, marker, column, rows[-1] if rows else None))
    return rows


def held_letters(frames, t0, marker):
    """Each letter a held key's repeats typed, scored as a tap is, from the
    previous letter's present on; and no sequence problem."""
    final = cursor(frames[-1]) if frames else None
    count = round((final[0] - marker.caret[0])/marker.pitch) if final else 0
    letters = []
    start = t0
    for i in range(max(0, count)):
        letter = key_record(around(frames, start, frames[-1].ns+1), start, marker.cell(marker.x(i)), paper=marker.paper)
        if not letter["reason"]:
            start = letter["tL_ns"]
        letters.append({key: letter.get(key) for key in ("cell", "tC_ns", "tL_ns", "tL_cursor_pixels", "reason")})
    return letters, None


def continuity(frames, records, t0):
    """Refuse each record whose present follows a gap in the commits since
    the previous record's present (or the key): it may not be the first."""
    start = t0
    for record in records:
        if record["reason"] or record["tL_ns"] is None:
            continue
        record["reason"] = frame_problem([f for f in around(frames, start, frames[-1].ns+1)
                                          if f.ns <= record["tL_ns"]])
        if not record["reason"]:
            start = record["tL_ns"]


def held_trial(lab, view, app, target, key, hold_ns, repeats, name):
    """Hold KEY (code, modifiers) for HOLD_NS from TARGET and score what its
    repeats showed: REPEATS(frames, t0) gives one record for each (`tL_ns`,
    `reason`) and the sequence's problem or None. The letter and motion
    held rows share this, so their checks are the same by construction."""
    event = lab.keys.press(key[0], mods=key[1], target=target, hold_ns=hold_ns)
    t0 = event["sent_ns"]
    stop = event["released_ns"] + HELD_SETTLE_NS
    frames = around(settle(lab, view, t0 - 70_000_000, stop, app), t0, stop)
    records, problem = repeats(frames, t0)
    continuity(frames, records, t0)
    stamps = [record["tL_ns"] if not record["reason"] else None for record in records]
    joined = [stamp for stamp in stamps if stamp is not None]
    if not problem and (len(joined) < 2 or joined != sorted(joined)):
        problem = "held key lacks an ordered, settled repeat sequence"
    return {"t0_ns": t0, "end_ns": stop, "injection": event, name: records,
            "tC_ns": records[0].get("tC_ns") if records else None,
            "tL_ns": stamps[0] if stamps else None, "held": held_summary(stamps),
            "repeat_present_delay_ms": (stamps[1]-stamps[0])/1e6 if len(stamps) >= 2 and all(stamps[:2]) else None,
            "repeat_steady": held_summary(stamps[1:]), "reason": problem, "presents": frame_evidence(frames)}


def ensure_baseline(lab, marker, after):
    def ready():
        frames = lab.tape.frames(marker.roi, after)
        return (len(frames) >= 3 and cursor(frames[-1]) == marker.caret
                and not any(ink(crop(frames[-1], marker.cell(marker.caret[0])), paper=marker.paper)))
    wait(ready, "blank insertion cell and settled starting caret", 4, lab.heartbeat)


def target_time(seed, hz):
    return time.monotonic_ns() + 18_000_000 + seed.randrange(round(1e9/hz))


def phase(lab, marker, app, root, spec, row, seed):
    repetitions = {"single": 20 if spec.smoke else 120, "sentence": 1 if spec.smoke else 12, "held": 1}
    text = "a" if row == "single" else TERMINAL_SENTENCE if spec.terminal else SENTENCE
    for _ in range(repetitions[row]):
        ensure_baseline(lab, marker, time.monotonic_ns())
        target = target_time(seed, spec.refresh)
        if row == "held":
            yield held_trial(lab, marker, app, target, (EVDEV["a"], 0), HELD_NS,
                             lambda frames, t0: held_letters(frames, t0, marker), "letters")
            lab.tape.discard_before(time.monotonic_ns())
            # As many letters as the app drew, however late: the motion
            # workloads that follow start from the same caret.
            return_caret(lab, marker, app, root, spec, (BACKSPACE, 0), 0)
        else:
            yield from tap_trial(lab, marker, app, text, target)
            lab.tape.discard_before(time.monotonic_ns())
            reset(lab, spec.terminal, len(text), root)


def warmup(lab, marker, process, root, spec):
    # Calibration has already typed and deleted five real keys in this cell.
    if spec.app in ("gnu", "romacs"):
        lab.keys.press(WARMUP)
        ready = root / "warm"
        status = wait(lambda: marker_text(ready), "editor parse and fontification barrier", 45, process)
        if status != "ready":
            raise RuntimeError(f"editor warmup failed: {status}")
    ensure_baseline(lab, marker, time.monotonic_ns())


def observe_refresh(lab, roi, hz):
    begin = time.monotonic_ns()
    time.sleep(.75)
    frames = lab.tape.frames(roi, begin)
    return refresh_summary([f.ns for f in frames], hz) | {
        "problem": (frame_problem(frames[:-2]) or
                    next(("present missing its region pixels" for f in frames[:-2]
                          if f.pixels is None or f.losses), None)) if roi[2] else None}


def near(a: Box | None, b: Box | None) -> bool:
    return bool(a and b) and abs(a[0]-b[0]) <= 1 and abs(a[1]-b[1]) <= 1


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


def return_caret(lab, view, app, root, spec, back, axis):
    """Return the caret to its origin: the terminal's out-of-band reset, or
    the key BACK once for each step the caret still stands away along AXIS,
    each shown before the next is pressed, however many keys the app took."""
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
        lab.keys.press(back[0], mods=back[1], hold_ns=RETURN_HOLD_NS)
        moved_from = caret
        caret = settled_caret(lab, view, app, "caret moved by a return key",
                              lambda now: not near(now, moved_from))
    raise RuntimeError("caret did not return to its origin")
