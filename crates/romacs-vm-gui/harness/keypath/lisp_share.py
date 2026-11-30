"""Untimed evaluator instruction samples for the sentence workload."""
from contextlib import ExitStack
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import time

from lab import spawn, wait
from receipts import join
from trials import SENTENCE, ensure_baseline, tap_trial

PERIOD = 25_003
EVENT = "instructions:u"
SAMPLE = re.compile(r".*?\s+(\d+)\s+(\d+)\.(\d{9}):\s+(\d+)\s+instructions:u:\s*")
FRAME = re.compile(r"\s+[a-fA-F0-9]+\s+(.+)\s+\(.*\)\s*")
OWNERS = ("lisp", "native", "unclassified")


@dataclass(frozen=True)
class Sample:
    tid: int
    ns: int
    period: int
    stack: tuple[str, ...]


# Replace with the census's symbol ownership rules. Capture works before the
# classifier lands, but publishing a share requires an explicit classifier.
classify_symbol = None


def child_pids(pid):
    path = Path("/proc") / str(pid) / "task" / str(pid) / "children"
    try:
        for child in map(int, path.read_text().split()):
            yield child
            yield from child_pids(child)
    except (FileNotFoundError, ProcessLookupError):
        return


def evaluator_tid(app, binary):
    """Find the evaluator of the launched binary inside the private PID wrapper."""
    for pid in (app.pid, *child_pids(app.pid)):
        proc = Path("/proc") / str(pid)
        try:
            if not os.path.samefile(proc / "exe", binary):
                continue
            tids = [int(task.name) for task in (proc / "task").iterdir()
                    if (task / "comm").read_text().strip() == "romacs-evaluato"]
        except (FileNotFoundError, ProcessLookupError):
            continue
        if len(tids) == 1:
            return tids[0]
    return None


def record_command(perf, tid, output, control):
    return [perf, "record", "--no-buildid-cache", "--no-inherit", "--user-callchains",
            "--call-graph", "fp", "--clockid", "mono", "--period", "-c", str(PERIOD),
            "-e", EVENT, "-t", str(tid), "-D", "-1", f"--control=fd:{control}",
            "-o", str(output)]


def pipe(stack):
    reader, writer = os.pipe()
    return stack.enter_context(os.fdopen(reader, "rb", buffering=0)), stack.enter_context(
        os.fdopen(writer, "wb", buffering=0))


def control(proc, command, acknowledgements, verb):
    if proc.poll() is not None:
        raise RuntimeError(f"perf record exited {proc.returncode} before {verb}")
    command.write((verb+"\n").encode())
    ready, _, _ = select.select([acknowledgements], [], [], 10)
    reply = os.read(acknowledgements.fileno(), 128) if ready else b""
    if reply.strip(b"\x00\r\n ") != b"ack":
        raise RuntimeError(f"perf record did not acknowledge {verb}")


def record_sentence(root, perf, tid, lab, marker, app):
    output = root / "perf.data"
    with ExitStack() as stack:
        ctl_in, ctl_out = pipe(stack)
        ack_in, ack_out = pipe(stack)
        fds = ctl_in.fileno(), ack_out.fileno()
        argv = record_command(perf, tid, output, f"{fds[0]},{fds[1]}")
        (root / "record.command.json").write_text(json.dumps(argv) + "\n")
        proc = spawn(stack, argv, root, "perf-record", lab.env, pass_fds=fds)
        ctl_in.close()
        ack_out.close()
        control(proc, ctl_out, ack_in, "enable")
        keys = tap_trial(lab, marker, app, SENTENCE, time.monotonic_ns()+18_000_000)
        control(proc, ctl_out, ack_in, "disable")
        proc.send_signal(signal.SIGINT)
        # perf closes and writes the trace before re-raising SIGINT.
        if (status := proc.wait(timeout=12)) not in (0, -signal.SIGINT):
            raise RuntimeError(f"perf record exited {status}")
    return output, keys


def script_rows(lines):
    """Decode perf's nanosecond sample headers and leaf-first frame symbols."""
    header, symbols = None, []
    for line in lines:
        if not line.strip():
            continue
        if "PERF_RECORD_LOST" in line:
            raise ValueError("perf reported lost records")
        if match := SAMPLE.fullmatch(line):
            if header:
                yield Sample(*header, tuple(symbols))
            tid, sec, ns, period = map(int, match.groups())
            header, symbols = (tid, sec*1_000_000_000 + ns, period), []
        elif header and (frame := FRAME.fullmatch(line)):
            symbols.append(frame[1])
        else:
            raise ValueError(f"unrecognized perf script row {line.strip()[:120]!r}")
    if header:
        yield Sample(*header, tuple(symbols))


def decode(root, perf, output, env, tid):
    argv = [perf, "script", "--no-inline", "--ns", "--show-lost-events", "-i", str(output),
            "-F", "comm,tid,time,period,event,ip,sym,dso"]
    (root / "script.command.json").write_text(json.dumps(argv) + "\n")
    script = root / "perf-script.txt"
    with script.open("wb") as stdout, (root / "perf-script.stderr").open("wb") as stderr:
        subprocess.run(argv, env=env, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                       cwd=root, check=True, timeout=30)
    with script.open() as source:
        samples = list(script_rows(source))
    if any(s.tid != tid or s.period <= 0 for s in samples):
        raise ValueError("perf returned samples from another thread or with invalid weight")
    return samples


def key_windows(keys):
    windows = []
    for key in keys:
        stamps = key.get("receipts", ())
        if len(stamps) != 1 or stamps[0].get("key_to_drawn_ns") is None:
            raise ValueError("sentence lacks a unique ingress-to-drawn receipt for every key")
        stamp = stamps[0]["monotonic_ingress_ns"]
        windows.append((stamp, stamp+stamps[0]["key_to_drawn_ns"]))
    return windows


def summarize(samples, windows, classify):
    """Sum PMU periods once per in-window sample, using the closest known owner."""
    included = [s for s in samples if any(start <= s.ns <= end for start, end in windows)]
    total = sum(s.period for s in included)
    if not total:
        raise ValueError("no evaluator instruction samples inside the sentence key windows")
    evidence = dict(samples=len(included), outside_samples=len(samples)-len(included),
                    sampled_period=total, key_windows=windows)
    if classify is None:
        return evidence | dict(status="pending", reason="awaiting the census symbol classifier")
    buckets = dict.fromkeys(OWNERS, 0)
    for sample in included:
        owner = next((kind for symbol in sample.stack if (kind := classify(symbol))), "unclassified")
        buckets[owner] += sample.period
    return evidence | dict(status="sampled", periods=buckets,
                           shares={owner: weight/total for owner, weight in buckets.items()})


def sentence_profile(result, root, binary, perf, lab, marker, app, app_root):
    tid = wait(lambda: evaluator_tid(app, binary), "frame-pointer build's evaluator thread", 10, app)
    result["evaluator_tid"] = tid
    ensure_baseline(lab, marker, time.monotonic_ns())
    output, keys = record_sentence(root, perf, tid, lab, marker, app)
    result["keys"] = keys
    join(app_root / "app.stderr", {"sentence": keys})
    samples = decode(root, perf, output, lab.env, tid)
    result.update(summarize(samples, key_windows(keys), classify_symbol))
