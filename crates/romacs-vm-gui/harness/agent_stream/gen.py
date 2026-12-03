#!/usr/bin/env python3
"""Synthetic agent stream, shaped like a Claude Code stream-json session
or a Codex app-server thread.

gen.py OUT [--harness claude|codex] [--turns N] [--seed S]: write OUT, the
supervisor's journal of such a session, one record a line as
romacs-agent-host writes them (`{"out":LINE,"seq":N,"t":T}', LINE compact
JSON as the harness wrote it; `{"in":...}' for what was written to it).
T is the record's time: the pacer (feed.py) keeps the gaps between them at
real pace.

Nothing in it is anyone's transcript: the task, its files and its text are
made up here from a seed.  Claude's shapes follow its decoder
(romacs-agent-claude.el) and fake_harness.py; partial-message events the
decoder ignores (content_block_start/stop, message_delta/stop,
input_json_delta) are written as Claude Code writes them with
--include-partial-messages, since their parse is part of the cost.
Codex's follow romacs-agent-codex.el: app-server notifications, keys
sorted as its journal keeps them, deltas per item, a command's output
streamed before its item completes.
"""
import argparse
import json
import random
import uuid

WORDS = ("the parser reads each line once and keeps the counts in a table so the report can sort them by "
         "frequency before it prints the result while the tests cover empty input long words and unicode "
         "text the flag changes only the output format and leaves the counting alone which keeps the change "
         "small and easy to review").split()
TERMS = ("`count_words`", "`--count`", "`Counter`", "`main()`", "`tests/test_cli.py`", "`README.md`",
         "**frequency**", "*stable sort*", "`argparse`", "`sys.stdin`")


def sentence(rng):
    n = rng.randint(8, 22)
    words = [rng.choice(WORDS) for _ in range(n)]
    for _ in range(rng.randint(0, 2)):
        words[rng.randrange(n)] = rng.choice(TERMS)
    return words[0].capitalize() + " " + " ".join(words[1:]) + "."


def paragraph(rng):
    return " ".join(sentence(rng) for _ in range(rng.randint(2, 5)))


def python_block(rng, lines):
    body = ["import argparse", "import sys", "from collections import Counter", "", ""]
    for i in range(lines):
        indent = "    " * rng.randint(0, 2)
        body.append(f"{indent}{rng.choice(['count', 'total', 'word', 'line'])}_{i} = "
                    f"{rng.choice(['len(line.split())', 'Counter()', 'sorted(items)', 'args.count', 'None'])}"
                    f"  # {rng.choice(WORDS)} {rng.choice(WORDS)}")
    return "\n".join(body)


def markdown_reply(rng, size):
    parts = []
    while sum(len(p) for p in parts) < size:
        kind = rng.random()
        if kind < 0.45:
            parts.append(paragraph(rng))
        elif kind < 0.60:
            parts.append(f"## {sentence(rng)[:40].rstrip('.')}")
        elif kind < 0.75:
            parts.append("\n".join(f"- {sentence(rng)}" for _ in range(rng.randint(3, 6))))
        elif kind < 0.90:
            parts.append(f"```python\n{python_block(rng, rng.randint(6, 18))}\n```")
        else:
            rows = ["| file | change | lines |", "|------|--------|------:|"]
            rows += [f"| `src/wc_{i}.py` | {sentence(rng)[:30]} | {rng.randint(1, 200)} |"
                     for i in range(rng.randint(3, 7))]
            parts.append("\n".join(rows))
    return "\n\n".join(parts)


def chunks(rng, text):
    """TEXT cut as a model streams it: a few tokens a delta."""
    at = 0
    while at < len(text):
        n = rng.randint(2, 28)
        yield text[at:at + n]
        at += n


def numbered(text):
    return "\n".join(f"{i + 1:6}→{line}" for i, line in enumerate(text.split("\n")))


TOOLS = ("Read", "Bash", "Grep", "Edit")


def tool_call(rng, i):
    name = TOOLS[i % len(TOOLS)]
    if name == "Read":
        return name, {"file_path": f"/tmp/wordfreq/src/wc_{i}.py"}, numbered(python_block(rng, rng.randint(80, 220)))
    if name == "Bash":
        out = [f"tests/test_cli.py::test_{rng.choice(WORDS)}_{k} PASSED" for k in range(rng.randint(20, 60))]
        return name, {"command": "python -m pytest -q", "description": "Run the tests"}, "\n".join(out + ["", f"{len(out)} passed in 0.{rng.randint(10, 99)}s"])
    if name == "Grep":
        out = [f"src/wc_{k}.py:{rng.randint(1, 300)}:    {rng.choice(WORDS)} = Counter()" for k in range(rng.randint(5, 30))]
        return name, {"pattern": "Counter", "path": "/tmp/wordfreq"}, "\n".join(out)
    old = python_block(rng, 4)
    return name, {"file_path": f"/tmp/wordfreq/src/wc_{i}.py", "old_string": old, "new_string": old.replace("None", "args.count")}, \
        f"The file /tmp/wordfreq/src/wc_{i}.py has been updated. Here's the result of running `cat -n` on a snippet:\n" + numbered(old)


class Journal:
    def __init__(self, out, session, sort=False):
        self.out, self.session, self.seq, self.t, self.sort = out, session, 0, 1_800_000_000.0, sort

    def write(self, kind, obj, gap):
        self.seq += 1
        self.t += gap
        line = json.dumps(obj, separators=(",", ":"), ensure_ascii=False, sort_keys=self.sort)
        self.out.write(f'{{"{kind}":{line},"seq":{self.seq},"t":{self.t:.3f}}}\n')

    def line(self, obj, gap):
        obj.setdefault("session_id", self.session)
        obj.setdefault("uuid", str(uuid.UUID(int=self.seq + 1, version=4)))
        self.write("out", obj, gap)

    def event(self, event, gap, parent=None):
        self.line({"type": "stream_event", "event": event, "parent_tool_use_id": parent}, gap)


def turn(j, rng, n, reply_size):
    prompt = f"Turn {n}: {sentence(rng)}"
    j.write("in", {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}}, 0.2)
    j.line({"type": "system", "subtype": "init", "cwd": "/tmp/wordfreq", "model": "claude-synthetic",
            "permissionMode": "default", "tools": list(TOOLS), "mcp_servers": []}, 0.3)
    for step in range(rng.randint(3, 5)):
        mid = f"msg_{n:02d}_{step:02d}"
        j.event({"type": "message_start", "message": {"id": mid, "type": "message", "role": "assistant",
                                                      "model": "claude-synthetic", "content": [],
                                                      "usage": {"input_tokens": 3, "cache_creation_input_tokens": 1200,
                                                                "cache_read_input_tokens": 40000 + 900 * step,
                                                                "output_tokens": 1}}}, rng.uniform(0.4, 1.5))
        blocks = []
        index = 0
        if step == 0:
            thought = paragraph(rng)
            j.event({"type": "content_block_start", "index": index, "content_block": {"type": "thinking", "thinking": ""}}, 0.05)
            for piece in chunks(rng, thought):
                j.event({"type": "content_block_delta", "index": index, "delta": {"type": "thinking_delta", "thinking": piece}},
                        rng.uniform(0.01, 0.05))
            j.event({"type": "content_block_stop", "index": index}, 0.01)
            blocks.append({"type": "thinking", "thinking": thought, "signature": "c3ludGhldGlj"})
            index += 1
        last = step == 3
        text = markdown_reply(rng, reply_size if last else rng.randint(150, 600))
        j.event({"type": "content_block_start", "index": index, "content_block": {"type": "text", "text": ""}}, 0.05)
        for piece in chunks(rng, text):
            j.event({"type": "content_block_delta", "index": index, "delta": {"type": "text_delta", "text": piece}},
                    rng.uniform(0.01, 0.05))
        j.event({"type": "content_block_stop", "index": index}, 0.01)
        blocks.append({"type": "text", "text": text})
        index += 1
        uses = [] if last else [tool_call(rng, n * 7 + step * 2 + k) for k in range(rng.randint(1, 2))]
        ids = []
        for name, args, _ in uses:
            use = f"toolu_{n:02d}{step:02d}{len(ids):02d}synthetic"
            ids.append(use)
            j.event({"type": "content_block_start", "index": index,
                     "content_block": {"type": "tool_use", "id": use, "name": name, "input": {}}}, 0.05)
            for piece in chunks(rng, json.dumps(args)):
                j.event({"type": "content_block_delta", "index": index,
                         "delta": {"type": "input_json_delta", "partial_json": piece}}, rng.uniform(0.005, 0.02))
            j.event({"type": "content_block_stop", "index": index}, 0.01)
            blocks.append({"type": "tool_use", "id": use, "name": name, "input": args})
            index += 1
        j.event({"type": "message_delta", "delta": {"stop_reason": "tool_use" if uses else "end_turn"},
                 "usage": {"output_tokens": 400}}, 0.02)
        j.event({"type": "message_stop"}, 0.005)
        # The whole message, after its stream (`assistant', as Claude Code
        # writes one per content block; one line here).
        j.line({"type": "assistant", "parent_tool_use_id": None,
                "message": {"id": mid, "type": "message", "role": "assistant", "model": "claude-synthetic",
                            "content": blocks, "usage": {"input_tokens": 3, "output_tokens": 400,
                                                         "cache_read_input_tokens": 40000}}}, 0.01)
        for use, (name, _, result) in zip(ids, uses):
            j.line({"type": "user", "parent_tool_use_id": None,
                    "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": use,
                                                             "content": result, "is_error": False}]},
                    "tool_use_result": {"stdout": result[:2000], "stderr": "", "interrupted": False}},
                   rng.uniform(0.2, 1.2))
        if last:
            break
    j.line({"type": "result", "subtype": "success", "is_error": False, "duration_ms": 41000, "num_turns": 4,
            "result": text, "total_cost_usd": 0.0, "usage": {"input_tokens": 12, "output_tokens": 1600},
            "modelUsage": {"claude-synthetic": {"contextWindow": 200000}}}, 0.3)


THREAD = "00000000-0000-4000-8000-0000000c0de5"


def codex_turn(j, rng, n, reply_size):
    """Turn N of a Codex app-server thread: its turn/start written, then
    reasoning, replies, commands and edits as items, each streamed."""
    turn_id = f"turn-{n:02d}"
    j.write("in", {"id": f"turn/start:{n}", "method": "turn/start",
                   "params": {"input": [{"type": "text", "text": f"Turn {n}: {sentence(rng)}"}], "threadId": THREAD}}, 0.2)
    note = lambda method, params, gap: j.write("out", {"method": method, "params": dict(params, threadId=THREAD, turnId=turn_id)}, gap)
    j.write("out", {"id": f"turn/start:{n}", "result": {"turn": {"id": turn_id, "items": [], "status": "inProgress"}}}, 0.05)
    note("turn/started", {"turn": {"id": turn_id, "items": [], "status": "inProgress"}}, 0.05)
    item = 0

    def started(kind, gap, **fields):
        nonlocal item
        item += 1
        body = dict(fields, id=f"item-{n:02d}-{item:03d}", type=kind)
        note("item/started", {"item": body}, gap)
        return body

    for step in range(rng.randint(3, 5)):
        if step == 0:
            thought = paragraph(rng)
            body = started("reasoning", rng.uniform(0.4, 1.5), summary=[], content=[])
            for piece in chunks(rng, thought):
                note("item/reasoning/summaryTextDelta", {"delta": piece, "itemId": body["id"], "summaryIndex": 0},
                     rng.uniform(0.01, 0.05))
            note("item/completed", {"item": dict(body, summary=[thought])}, 0.01)
        last = step == 3
        text = markdown_reply(rng, reply_size if last else rng.randint(150, 600))
        body = started("agentMessage", rng.uniform(0.2, 1.0), text="")
        for piece in chunks(rng, text):
            note("item/agentMessage/delta", {"delta": piece, "itemId": body["id"]}, rng.uniform(0.01, 0.05))
        note("item/completed", {"item": dict(body, text=text)}, 0.01)
        if last:
            break
        for k in range(rng.randint(1, 2)):
            name, args, result = tool_call(rng, n * 7 + step * 2 + k)
            if name == "Edit":
                change = {"path": args["file_path"], "kind": {"type": "update", "move_path": None},
                          "diff": "\n".join(f"-{a}\n+{b}" for a, b in zip(args["old_string"].split("\n"),
                                                                       args["new_string"].split("\n")))}
                body = started("fileChange", 0.05, changes=[change], status="inProgress")
                note("item/completed", {"item": dict(body, status="completed")}, rng.uniform(0.1, 0.4))
                continue
            command = args.get("command") or (f"cat {args['file_path']}" if name == "Read"
                                              else f"rg -n {args['pattern']} {args['path']}")
            body = started("commandExecution", 0.05, command=command, cwd="/tmp/wordfreq", status="inProgress",
                           aggregatedOutput=None, exitCode=None, durationMs=None)
            lines = result.splitlines(keepends=True)
            while lines:
                # As its pipe gives them: a few lines a read.
                take = rng.randint(4, 24)
                piece, lines = "".join(lines[:take]), lines[take:]
                note("item/commandExecution/outputDelta", {"delta": piece, "itemId": body["id"]},
                     rng.uniform(0.002, 0.01))
            note("item/completed", {"item": dict(body, status="completed", aggregatedOutput=result, exitCode=0,
                                                 durationMs=rng.randint(80, 900))}, 0.02)
        note("thread/tokenUsage/updated", {"tokenUsage": {"last": {"totalTokens": 41000 + 900 * step},
                                                          "total": {"totalTokens": 120000 + 9000 * n + 900 * step},
                                                          "modelContextWindow": 272000}}, 0.02)
    note("turn/completed", {"turn": {"id": turn_id, "items": [], "status": "completed", "error": None,
                                     "durationMs": 41000}}, 0.3)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("out")
    p.add_argument("--harness", choices=("claude", "codex"), default="claude")
    p.add_argument("--turns", type=int, default=6)
    p.add_argument("--reply", type=int, default=6000, help="characters of each turn's last reply")
    p.add_argument("--seed", type=int, default=20261203)
    a = p.parse_args()
    rng = random.Random(a.seed)
    with open(a.out, "w") as out:
        j = Journal(out, "00000000-0000-4000-8000-00000000a9e5", sort=a.harness == "codex")
        for n in range(a.turns):
            (codex_turn if a.harness == "codex" else turn)(j, rng, n + 1, a.reply)


if __name__ == "__main__":
    main()
