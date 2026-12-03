#!/usr/bin/env python3
"""feed.py JOURNAL [--pace real|fast] [--limit K] [--loops L]: write
JOURNAL's records to stdout as a supervisor sends them to the editor:
at real pace the gaps between their times are kept, at fast as fast as
the pipe takes them.  --loops repeats it, seq continuing, for a stream
that outlasts a key trial."""
import argparse
import json
import sys
import time

p = argparse.ArgumentParser()
p.add_argument("journal")
p.add_argument("--pace", choices=("real", "fast"), default="fast")
p.add_argument("--limit", type=int)
p.add_argument("--loops", type=int, default=1)
p.add_argument("--start", type=float, default=0, help="seconds to wait first")
p.add_argument("--progress", help="write how far the feed got here when it ends")
p.add_argument("--wait-go", action="store_true", help="start once a line comes on stdin")
a = p.parse_args()
lines = open(a.journal, "rb").read().splitlines(keepends=True)[:a.limit]
out = sys.stdout.buffer
if a.wait_go:
    sys.stdin.readline()
time.sleep(a.start)
seq = 0
began = time.time()


def progress(how):
    if a.progress:
        with open(a.progress, "w") as f:
            f.write(json.dumps({"how": how, "seq": seq, "of": len(lines) * a.loops, "began": began, "ended": time.time()}) + "\n")


try:
  for loop in range(a.loops):
    last = None
    for line in lines:
        seq += 1
        t = float(line[line.rindex(b'"t":') + 4:line.rindex(b"}")])
        if a.pace == "real" and last is not None:
            time.sleep(t - last)
        last = t
        if loop:
            head, _, _ = line.rpartition(b',"seq":')
            line = head + b',"seq":%d,"t":%.3f}\n' % (seq, t)
        out.write(line)
        if a.pace == "real":
            out.flush()
  out.flush()
  progress("fed")
except (BrokenPipeError, OSError):
  progress("cut")
  sys.exit(0)
# Stay open as a supervisor does: the editor ends the connection.
sys.stdin.read()
