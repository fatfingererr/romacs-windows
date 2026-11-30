"""Join Romacs' absolute input stamps and relative settlement/drawn stamps."""
from bisect import bisect_left
from collections import defaultdict
import json
import time


def diagnostics(path):
    rows = []
    if not path.is_file():
        return rows
    for line in path.read_text(errors="replace").splitlines():
        if line.startswith("{"):
            try:
                rows.append(json.loads(line))
            except json.JSONDecodeError:
                continue
    return rows


def nearest(ordered, stamp):
    at = bisect_left(ordered, stamp)
    return min(ordered[max(0, at-1):at+1], key=lambda value: abs(value-stamp))


def map_settlements(ingress, events):
    # Match a shared clock origin, including traces with missing settlements.
    relative = [r["ingress_ns"] for r in events if isinstance(r.get("ingress_ns"), int)]
    if len(relative) < 2 or len(ingress) < 2 or len(relative) != len(events):
        return {}, "insufficient paired trace timestamps"
    candidates = set()
    for stamp in ingress[:32]:
        origin = stamp-relative[0]
        match = tuple(nearest(ingress, stamp+origin) for stamp in relative)
        if len(set(match)) == len(match) and all(
            abs(a-b-origin) <= 200_000 for a, b in zip(match, relative)
        ):
            candidates.add(match)
    if len(candidates) != 1:
        return {}, "native/settlement clocks failed to reconcile uniquely"
    return dict(zip(candidates.pop(), events)), None


def draw_receipt(stamp, settlement, draws):
    record = dict(monotonic_ingress_ns=stamp, key_to_drawn_ns=None)
    if not settlement:
        return record
    presentation = settlement.get("presentation")
    record["settlement"] = settlement
    if presentation is not None:
        index = bisect_left(draws, (presentation, -1))
        if index < len(draws):
            drawn = draws[index][1]
            if drawn >= settlement["ingress_ns"]:
                record.update(drawn_presentation=draws[index][0], drawn_ns=drawn,
                              key_to_drawn_ns=drawn-settlement["ingress_ns"])
    return record


def terminal_draws(path):
    # Terminal input is sent to the PTY without an evaluator settlement.
    # Join its native draw to the compositor event that revealed the glyph.
    rows = diagnostics(path)
    relevant = [r for r in rows if r.get("stage") in ("present_call_end", "presented") and "draw_seq" in r]
    if any(r.get("clock_id") != time.CLOCK_MONOTONIC for r in relevant):
        return {}
    identity = lambda row: (row["frame"], row["presentation"], row["draw_seq"])
    calls = {identity(r): r["ns"] for r in relevant if r["stage"] == "present_call_end"}
    feedback = defaultdict(list)
    for r in relevant:
        if r["stage"] == "presented" and identity(r) in calls:
            feedback[r["ns"]].append((r["presentation"], r["draw_seq"], calls[identity(r)]))
    return {stamp: records[0] for stamp, records in feedback.items() if len(records) == 1}


def terminal_receipts(ingress, key, draws):
    letters = key.get("letters", [key])
    targets = ([draws.get(letter["tL_ns"]) for letter in letters]
               if len(ingress) == len(letters) else [None] * len(ingress))
    receipts = []
    for stamp, target in zip(ingress, targets):
        receipt = dict(monotonic_ingress_ns=stamp, key_to_drawn_ns=None)
        if target and target[2] >= stamp:
            presentation, draw, done = target
            receipt.update(drawn_presentation=presentation, draw_seq=draw, drawn_monotonic_ns=done,
                           key_to_drawn_ns=done-stamp, source="native present return matched by Wayland feedback")
        receipts.append(receipt)
    return receipts


def join(path, phases, surface=None):
    rows = diagnostics(path)
    ingress = sorted(r["monotonic_ns"] for r in rows if r.get("diagnostic") == "key-ingress")
    events = [r for r in rows if r.get("diagnostic") == "latency-key"]
    draws = sorted((r["presentation"], r["drawn_ns"]) for r in rows if r.get("diagnostic") == "drawn")
    if surface:
        feedback = terminal_draws(surface)
        reason = None if feedback else "terminal native draw has no matched Wayland feedback"
    else:
        matched, reason = map_settlements(ingress, events)
    for name, keys in phases.items():
        for key in keys:
            times = ingress[bisect_left(ingress, key["t0_ns"]):bisect_left(ingress, key["end_ns"])]
            key["receipts"] = (terminal_receipts(times, key, feedback) if surface else
                               [draw_receipt(t, matched.get(t), draws) for t in times])
            if not times or name != "held" and len(times) != 1:
                key["receipt_problem"] = f"unexpected number of Romacs native ingress stamps: {len(times)}"
            elif any(r["key_to_drawn_ns"] is None for r in key["receipts"]):
                key["receipt_problem"] = reason or "one or more native keys lack a drawn settlement"
    return reason
