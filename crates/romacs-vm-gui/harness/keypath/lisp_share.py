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
import sys
import time

from lab import spawn, wait
from receipts import join
from trials import SENTENCE, ensure_baseline, tap_trial

PERIOD = 25_003
EVENT = "instructions:u"
SAMPLE = re.compile(r".*?\s+(\d+)\s+(\d+)\.(\d{9}):\s+(\d+)\s+instructions:u:\s*")


@dataclass(frozen=True)
class Sample:
    tid: int
    ns: int
    period: int
    text: str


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
    """Preserve sample blocks while decoding only their time, TID and weight."""
    header, block = None, []
    for line in lines:
        if not line.strip():
            continue
        if "PERF_RECORD_LOST" in line:
            raise ValueError("perf reported lost records")
        if match := SAMPLE.fullmatch(line):
            if header:
                yield Sample(*header, "".join(block))
            tid, sec, ns, period = map(int, match.groups())
            header = tid, sec*1_000_000_000 + ns, period
            block = [line]
        elif header and line.startswith((" ", "\t")):
            block.append(line)
        else:
            raise ValueError(f"unrecognized perf script row {line.strip()[:120]!r}")
    if header:
        yield Sample(*header, "".join(block))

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


def sentence_samples(samples, windows):
    """Select each sample once, even when two keys' drawn windows overlap."""
    return [s for s in samples if any(start <= s.ns <= end for start, end in windows)]


def classifier_line(path, script, root, env):
    argv = [sys.executable, "-I", str(path), str(script)]
    (root / "classifier.command.json").write_text(json.dumps(argv) + "\n")
    result = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                            env=env, cwd=root, check=False, timeout=30)
    (root / "classifier.stdout").write_text(result.stdout)
    (root / "classifier.stderr").write_text(result.stderr)
    if result.returncode:
        raise RuntimeError(f"Lisp share classifier exited {result.returncode}")
    lines = result.stdout.splitlines()
    if len(lines) != 1 or not lines[0].strip():
        raise ValueError("Lisp share classifier must print one nonempty line")
    return lines[0]


def sentence_profile(result, root, binary, perf, classifier, lab, marker, app, app_root):
    tid = wait(lambda: evaluator_tid(app, binary), "frame-pointer build's evaluator thread", 10, app)
    result["evaluator_tid"] = tid
    ensure_baseline(lab, marker, time.monotonic_ns())
    output, keys = record_sentence(root, perf, tid, lab, marker, app)
    result["keys"] = keys
    join(app_root / "app.stderr", {"sentence": keys})
    samples = decode(root, perf, output, lab.env, tid)
    windows = key_windows(keys)
    included = sentence_samples(samples, windows)
    if not included:
        raise ValueError("no evaluator instruction samples inside the sentence key windows")
    script = root / "sentence-perf-script.txt"
    script.write_text("".join(sample.text.rstrip("\n") + "\n\n" for sample in included))
    result.update(samples=len(included), outside_samples=len(samples)-len(included),
                  sampled_period=sum(sample.period for sample in included), key_windows=windows)
    if classifier:
        result.update(status="classified", classifier_line=classifier_line(classifier, script, root, lab.env))
    else:
        result.update(status="recorded", reason="no classifier supplied")
