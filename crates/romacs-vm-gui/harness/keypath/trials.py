"""Calibrate an insertion row, then drive its single, sentence and held keys."""
from dataclasses import dataclass
import os
import socket
import time

from lab import HEIGHT, WIDTH, wait
from score import Box, crop, cursor, held_summary, ink, key_record, refresh_summary

SENTENCE = 'if ("cats run'
TERMINAL_SENTENCE = "fastletters"
EVDEV = dict(zip("qwertyuiopasdfghjklzxcvbnm", (*range(16, 26), *range(30, 39), *range(44, 51))))
EVDEV.update({" ": 57, "(": 10, '"': 40})
BACKSPACE = 14
HELD_NS = 710_000_000
CADENCE_NS = 100_000_000
SETTLE_NS = 150_000_000
MAX_SETTLE_NS = 1_500_000_000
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

    def cell(self, x):
        return x, self.caret[1], self.pitch, self.caret[3]

    def x(self, column):
        return self.caret[0] + column * self.pitch


def press(keys, char, **kwargs):
    return keys.press(EVDEV[char], shifted=char in '("', **kwargs) | {"char": char}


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


def calibrate(lab, process, root, terminal):
    roi = (0, 0, 160, HEIGHT)
    start = lab.capture(roi)
    _, base = marker_frame(lab, roi, start, process, "stationary magenta cursor",
                           lambda p: 16 <= p[0] < 120 and 9 <= p[3] <= 44)
    top = max(0, base[1]-8)
    roi = (0, top, 288, min(HEIGHT-top, base[1]-top+base[3]+8))
    start = lab.capture(roi)
    marker_frame(lab, roi, start, process, "local calibration band", lambda p: p == base)
    lab.tape.discard_before(start)
    stamp = press(lab.keys, "a")["sent_ns"]
    glyph, first = marker_frame(lab, roi, stamp, process, "one-cell caret advance",
                                lambda p: p[0] > base[0] and p[1] == base[1])
    step = first[0] - base[0]
    pixels = crop(glyph, (base[0], base[1], step, base[3]))
    if not (4 <= step <= 22 and 9 <= base[3] <= 44 and pixels and any(ink(pixels))):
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
    region = (base[0], base[1], 24*pitch, base[3])
    if region[0] + region[2] >= WIDTH - 24:
        raise RuntimeError(f"calibrated row outside the work area: {region}")
    lab.tape.discard_before(time.monotonic_ns())
    lab.capture(region)
    return Marker(base, pitch, region)


def frame_evidence(frames):
    return [dict(seq=f.seq, present_ns=f.ns, commit_ns=f.commit_ns,
                 pixels=f.pixels is not None, losses=f.losses) for f in frames]


def frame_problem(frames):
    if not frames or any(f.pixels is None or f.losses or f.commit_ns is None for f in frames):
        return "present missing its commit or region pixels"
    if any(a.seq + 1 != b.seq or a.ns >= b.ns for a, b in zip(frames, frames[1:])):
        return "discontinuous commit sequence or present clock"
    return None


def settle(lab, marker, start, stop, app):
    wait(lambda: (frames := lab.tape.frames(marker.roi, stop))
         and len(frames) >= 3 and frames[-1].pixels is not None,
         "post-key compositor presents", 3, lab.heartbeat)
    if app.poll() is not None:
        raise RuntimeError(f"app exited {app.returncode}")
    return lab.tape.frames(marker.roi, start, stop)


def around(frames, start, end):
    baseline = next((f for f in reversed(frames) if f.ns < start), None)
    return ([baseline] if baseline else []) + [f for f in frames if start <= f.ns < end]


def score_tap(frames, event, end, marker, column):
    t0 = event["sent_ns"]
    scope = around(frames, t0, end)
    before = scope[0] if scope and scope[0].ns < t0 else None
    last = scope[-1] if scope else None
    old, new = cursor(before) if before else None, cursor(last) if last else None
    expected_x, next_x = marker.x(column), marker.x(column+1)
    x = old[0] if old else expected_x
    result = key_record(scope, t0, marker.cell(expected_x), blank=event["char"] == " ")
    caret_problem = (not old or not new or abs(x - expected_x) > 2 or
                     abs(new[0] - next_x) > 2 or old[1] != new[1])
    if caret_problem:
        result["reason"] = f"unexpected caret advance {old} -> {new}"
    return result | dict(injection=event, end_ns=end, old_caret=old, new_caret=new,
                         reason=frame_problem(scope) or result["reason"], presents=frame_evidence(scope))


def tap_end(lab, marker, event, column):
    t0 = event["sent_ns"]
    earliest = t0 + SETTLE_NS
    deadline = t0 + MAX_SETTLE_NS
    while time.monotonic_ns() < deadline:
        frames = lab.tape.frames(marker.roi, earliest)
        if len(frames) >= 3:
            recent = [cursor(f) for f in frames[-3:]]
            if recent[0] and len(set(recent)) == 1 and abs(recent[0][0] - marker.x(column+1)) <= 2:
                return frames[-1].ns + 1
        time.sleep(.006)
    return deadline


def tap_trial(lab, marker, app, text, target):
    start = time.monotonic_ns()
    events = [press(lab.keys, char, target=target+i*CADENCE_NS) for i, char in enumerate(text)]
    stop = tap_end(lab, marker, events[-1], len(text)-1)
    frames = settle(lab, marker, start - 70_000_000, stop, app)
    ends = [e["sent_ns"] for e in events[1:]] + [stop]
    rows = [score_tap(frames, event, end, marker, column)
            for column, (event, end) in enumerate(zip(events, ends))]
    return rows


def held_letters(frames, t0, marker):
    final = cursor(frames[-1]) if frames else None
    count = round((final[0] - marker.caret[0])/marker.pitch) if final else 0
    letters = [key_record(frames, t0, marker.cell(marker.x(i))) for i in range(max(0, count))]
    return [{key: letter[key] for key in ("cell", "tC_ns", "tL_ns", "reason")} for letter in letters]


def held_trial(lab, marker, app, target):
    event = press(lab.keys, "a", target=target, hold_ns=HELD_NS)
    t0 = event["sent_ns"]
    stop = event["released_ns"] + SETTLE_NS
    frames = around(settle(lab, marker, t0 - 70_000_000, stop, app), t0, stop)
    letters = held_letters(frames, t0, marker)
    stamps = [letter["tL_ns"] for letter in letters if not letter["reason"]]
    reason = frame_problem(frames)
    if len(stamps) < 2 or len(stamps) != len(letters) or stamps != sorted(stamps):
        reason = reason or "held key lacks an ordered, settled repeat sequence"
    return dict(t0_ns=t0, end_ns=stop, injection=event, letters=letters, tC_ns=letters[0]["tC_ns"] if letters else None,
                tL_ns=stamps[0] if stamps else None, held=held_summary(stamps), reason=reason,
                presents=frame_evidence(frames))


def ensure_baseline(lab, marker, after):
    def ready():
        frames = lab.tape.frames(marker.roi, after)
        return (len(frames) >= 3 and cursor(frames[-1]) == marker.caret
                and not any(ink(crop(frames[-1], marker.cell(marker.caret[0])))))
    wait(ready, "blank insertion cell and settled starting caret", 4, lab.heartbeat)


def target_time(seed, hz):
    return time.monotonic_ns() + 18_000_000 + seed.randrange(round(1e9/hz))


def phase(lab, marker, app, root, spec, row, seed):
    repetitions = {"single": 3 if spec.smoke else 120, "sentence": 1 if spec.smoke else 12, "held": 1}
    text = "a" if row == "single" else TERMINAL_SENTENCE if spec.terminal else SENTENCE
    output = []
    for i in range(repetitions[row]):
        ensure_baseline(lab, marker, time.monotonic_ns())
        target = target_time(seed, spec.refresh)
        if row == "held":
            output.append(held_trial(lab, marker, app, target))
        else:
            output.extend(tap_trial(lab, marker, app, text, target))
        lab.tape.discard_before(time.monotonic_ns())
        if row != "held":
            reset(lab, spec.terminal, len(text), root)
        if output[-1]["reason"] and row == "single":
            break
    return output


def observe_refresh(lab, marker, hz):
    begin = time.monotonic_ns()
    time.sleep(.32)
    frames = lab.tape.frames(marker.roi, begin)
    return refresh_summary([f.ns for f in frames], hz) | {"problem": frame_problem(frames[:-2])}
