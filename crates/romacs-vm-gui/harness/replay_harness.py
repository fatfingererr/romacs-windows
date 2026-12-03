#!/usr/bin/env python3
"""A harness that replays a generated session (harness_logs.py's stream
file) as its harness printed it, and exits once every turn is out.

Each line read on stdin is a prompt, or for a JSON-RPC harness (Codex's
app-server) a request: a `turn/start' gets its answer and the next turn's
lines, another request its answer from the stream's {"answers"} line and
the lines that follow it, a notification nothing.  Any other line is a
prompt: the next turn's lines.

The stream is REPLAY_HARNESS_STREAM when set (so Romacs can run this as
its Claude program, with Claude's arguments, ignored), else the first
argument.  REPLAY_HARNESS_PACE, seconds, spaces the lines out as a live
harness streams them; by default they come at once.

usage: replay_harness.py STREAM
"""
import json
import os
import sys
import time


def main(argv):
    with open(os.environ.get('REPLAY_HARNESS_STREAM') or argv[1]) as stream:
        rows = [json.loads(line) for line in stream]
    pace = float(os.environ.get('REPLAY_HARNESS_PACE') or 0)
    answers = rows.pop(0)['answers'] if rows and 'answers' in rows[0] else {}
    turns = iter(rows)
    left = len(rows)
    while left and (line := sys.stdin.readline()):
        message = json.loads(line) if line.strip() else {}
        method = message.get('method')
        if method and method != 'turn/start':
            if 'id' in message:
                answer = answers.get(method, {})
                print(json.dumps({'id': message['id'], 'result': answer.get('result', {})}))
                print(''.join(then + '\n' for then in answer.get('then', [])), end='')
                sys.stdout.flush()
            continue
        turn = next(turns)
        left -= 1
        if method:
            print(json.dumps({'id': message['id'], 'result': turn['answer']}))
        for out in turn['lines']:
            sys.stdout.write(out + '\n')
            if pace:
                sys.stdout.flush()
                time.sleep(pace)
        sys.stdout.flush()
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv))
