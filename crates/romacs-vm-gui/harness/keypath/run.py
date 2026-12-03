#!/usr/bin/env python3
"""Measure injected key to the first headless present of its settled ink."""
from argparse import ArgumentParser
from collections import Counter, namedtuple
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
from random import Random
import signal
import subprocess
from tempfile import mkdtemp
import time

import apps
import lisp_share
import motion
import shipped
from lab import Lab, marker_text, private_env, spawn, wait
from receipts import join, repeats, sentence_trains
from score import held_summary, latency_summary, refresh_summary
from trials import PHASES, Row, calibrate, observe_refresh, phase, warmup

HERE = Path(__file__).resolve().parent
FIXTURES = (*apps.FIXTURES, *apps.CHATS, "terminal")
# A timed session that starts or ends with the 1-minute load average above
# this is labelled SMOKE: its latencies are not a quiet host's.
SMOKE_LOAD = 8
Opened = namedtuple("Opened", "lab marker app root")


def args_for(argv=None):
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("smoke", "timed"))
    parser.add_argument("--refresh", type=int, choices=(120, 240), default=120)
    parser.add_argument("--seed", type=int, default=741)
    parser.add_argument("--app", choices=apps.APPS, action="append")
    parser.add_argument("--fixture", choices=FIXTURES, action="append")
    parser.add_argument("--workloads", choices=("all", "letters", "motion"), default="all",
                        help="the letter rows, the motion rows, or both")
    parser.add_argument("--romacs", default=os.environ.get("ROMACS_KEYPATH_BINARY"))
    parser.add_argument("--lisp-share", metavar="BINARY_FP",
                        help="profile the sentence in separate untimed Romacs sessions")
    parser.add_argument("--lisp-share-classifier", type=Path, metavar="PATH",
                        help="run an external classifier on each sentence profile")
    parser.add_argument("--gnu", default=os.environ.get("ROMACS_GNU_ORACLE"))
    for app in ("zed", "ghostty", "alacritty"):
        parser.add_argument(f"--{app}", default="zeditor" if app == "zed" else app)
    parser.add_argument("--compositor", default=os.environ.get("ROMACS_KEYPATH_LABWC"))
    parser.add_argument("--randr", default=os.environ.get("ROMACS_KEYPATH_RANDR", "wlr-randr"))
    parser.add_argument("--mesa", type=Path, default=os.environ.get("ROMACS_DISPLAY_MESA"))
    parser.add_argument("--render-node", type=Path)
    parser.add_argument("--runtime", type=Path, default=os.environ.get("ROMACS_RUNTIME_ROOT", HERE.parents[3]))
    parser.add_argument("--lisp", type=Path, default=os.environ.get("ROMACS_LISP_DIR"))
    parser.add_argument("--agent-bin-dir", type=Path, help="agent host and MCP companions for chat")
    parser.add_argument("--agent-stream", type=Path, metavar="JOURNAL",
                        help="in Romacs editor fixtures, agent_stream/'s chat streams JOURNAL beside the typed buffer")
    parser.add_argument("--agent-stream-pace", choices=("real", "fast", "none"), default="real",
                        help="its feed's pace from the first key; none shows the chat idle (the control)")
    parser.add_argument("--usage-log", action="store_true",
                        help="in the chat fixtures, Romacs logs its usage to app/usage.jsonl, flushed each second")
    parser.add_argument("--grammars", type=Path,
                        help="Emacs tree-sitter grammar directory (default: the grammars Romacs links, built)")
    parser.add_argument("--native", type=Path, required=True, help="directory from build-native.sh")
    parser.add_argument("--output", type=Path, default=Path.home() / ".cache/romacs/keypath")
    args = parser.parse_args(argv)
    if args.lisp_share_classifier and not args.lisp_share:
        parser.error("--lisp-share-classifier requires --lisp-share")
    args.bwrap = apps.lookup("bwrap")
    if not args.bwrap:
        parser.error("bubblewrap is required to isolate app instances")
    for attr in ("compositor", "randr"):
        command = apps.lookup(getattr(args, attr))
        if command is None:
            parser.error(f"supply --{attr} with an executable path")
        setattr(args, attr, command)
    for attr in ("native", "output", "runtime", "lisp", "mesa", "grammars", "lisp_share_classifier", "agent_bin_dir",
                 "agent_stream"):
        value = getattr(args, attr)
        if value is not None:
            setattr(args, attr, value.expanduser().resolve())
    return args


def plan(args):
    for fixture in args.fixture or FIXTURES:
        for app in args.app or apps.APPS:
            row = Row(app, fixture, args.refresh, args.mode == "smoke")
            if (fixture == "terminal") == (app in apps.TERMINALS) and workloads(row, args.workloads):
                yield row


def readiness(spec, root, app):
    if spec.terminal:
        wait((root / "pty-ready").is_file, "raw PTY cat", 55, app)
    if spec.app in ("gnu", "romacs", "romacs-term"):
        ready = root / "ready"
        text = wait(lambda: marker_text(ready), "Emacs fixture startup", 45, app)
        status, _, detail = text.partition(" ")
        if status != "ready":
            return status, detail
    return None


def workloads(spec, selection="all"):
    """The workloads a session drives: letters, then cursor motion, except
    in the composer (letters only) and on the wrapped line (motion down);
    only those SELECTION keeps ("letters", "motion" or "all")."""
    if spec.fixture == "wrap":
        rows = motion.DOWN
    else:
        rows = PHASES if spec.fixture in apps.CHATS else PHASES + motion.PHASES
    keep = {"all": PHASES + motion.PHASES, "letters": PHASES, "motion": motion.PHASES}[selection]
    return tuple(name for name in rows if name in keep)


def drive(result, lab, marker, app, app_root, spec, args):
    seed = Random(args.seed)
    for name in result["workloads"]:
        keys = result["phases"][name] = []
        try:
            driver = phase if name in PHASES else motion.phase
            keys.extend(driver(lab, marker, app, app_root, spec, name, seed))
        except (RuntimeError, OSError, ValueError) as exc:
            result["errors"][name] = str(exc)
            if not keys:
                break
        if name == "sentence":
            result["sentence_input"] = held_summary([
                stamp for train in sentence_trains(keys) for stamp in (*[key["t0_ns"] for key in train], None)])
        # Assess cadence within each trial, excluding idle reset time between trials.
        gaps = {(a["present_ns"], b["present_ns"]) for key in keys
                for a, b in zip(key["presents"], key["presents"][1:])}
        offsets = [0]
        for a, b in sorted(gaps):
            offsets.append(offsets[-1] + b-a)
        observed = refresh_summary(offsets, spec.refresh)
        result["phase_refresh"][name] = observed
        if name in result["errors"]:
            break
        if not (spec.smoke or observed["verified"]):
            result["errors"][name] = "compositor cadence drifted during workload"
    return None


@contextmanager
def open_session(result, root, spec, args, binary):
    app_root = root / "app"
    with ExitStack() as stack:
        lab = Lab(stack, root, args)
        result["mode"] = lab.mode
        result["repeat"] = lab.keys.repeat
        result["heartbeat_only"] = observe_refresh(lab, (0, 0, 0, 0), spec.refresh)
        argv, env = apps.prepare(app_root, spec.app, spec.fixture, binary, lab.env["WAYLAND_DISPLAY"], args)
        romacs = spec.app.startswith("romacs")
        launch, env = shipped.sandbox(args.bwrap, argv, env, app_root, Path(binary).parent if romacs else None)
        started = time.monotonic_ns()
        app = spawn(stack, launch, app_root, "app", env)
        if status := readiness(spec, app_root, app):
            yield status
            return
        if spec.app in ("gnu", "romacs", "romacs-term"):
            result["major_mode"] = marker_text(app_root / "ready").partition(" ")[2]
        if romacs:
            result["world"] = shipped.world(app_root / "app.stderr")
            if not shipped.restored(result["world"]):
                yield "refused", f"Romacs did not restore its installed world: {result['world']}"
                return
        if spec.app == "gnu" and (app_root / "display").read_text().strip() != "window-system=pgtk":
            yield "refused", "GNU oracle did not open a native pgtk Wayland frame"
            return
        if spec.fixture in apps.CHATS:
            wait((app_root / "provider" / "provider-ready").is_file, "synthetic Codex handshake", 40, app)
        log = root / "compositor.stderr"
        wait(lambda: "[map] identifier=" in log.read_text(errors="replace"), "mapped application surface", 55, app)
        result["startup_ready_ms"] = (time.monotonic_ns() - started)/1e6
        marker = calibrate(lab, app, app_root, spec.terminal, centered=not spec.terminal and spec.fixture not in apps.CHATS)
        warmup(lab, marker, app, app_root, spec)
        result["startup_through_calibration_ms"] = (time.monotonic_ns() - started)/1e6
        result["marker"] = dict(caret=marker.caret, pitch=marker.pitch, roi=marker.roi)
        yield Opened(lab, marker, app, app_root)


def session(result, root, spec, args, binary):
    with open_session(result, root, spec, args, binary) as opened:
        if not isinstance(opened, Opened):
            return opened
        lab, marker, app, app_root = opened
        result["refresh"] = observed = observe_refresh(lab, marker.roi, spec.refresh)
        if not spec.smoke and (observed["problem"] or not observed["verified"]):
            return "refused", "compositor cadence or pixel coverage unverified"
        status = drive(result, lab, marker, app, app_root, spec, args)
        if spec.app.startswith("romacs"):
            surface = app_root / "present.jsonl" if spec.terminal else None
            result["receipt_problem"] = join(app_root / "app.stderr", result["phases"], surface)
        return status


def run_session(run, spec, args, binary):
    root = run / f"{spec.app}-{spec.fixture}"
    result = dict(app=spec.app, fixture=spec.fixture, label=args.mode.upper(), phases={}, errors={}, phase_refresh={},
                  workloads=list(workloads(spec, args.workloads)))
    result["load"] = [os.getloadavg()[0]]
    status = apps.row_availability(spec.app, spec.fixture)
    if not status and not binary:
        status = "refused", "app executable unavailable"
    if not status:
        try:
            status = session(result, root, spec, args, binary)
        except (RuntimeError, OSError, ValueError, subprocess.SubprocessError) as exc:
            status = "refused", str(exc)
        result["graphics"] = apps.graphics(root / "app", spec.app)
        tape = root / "output.tape"
        if tape.is_file() and "rig tape full" in (root / "compositor.stderr").read_text(errors="replace"):
            status = "refused", "output tape filled"
        # The JSON retains the per-key output evidence. Keep raw pixels only
        # when startup or calibration failed and needs investigation.
        if tape.is_file() and result["phases"]:
            tape.unlink()
    if status:
        result["status"], result["reason"] = status
    result["load"].append(os.getloadavg()[0])
    if max(result["load"]) > SMOKE_LOAD:
        result["label"] = "SMOKE"
    result["key_accounting"] = {name: refusals(result, name) for name in result["workloads"]}
    return result


def profile_session(run, spec, args, binary, perf):
    root = run / f"share-{spec.fixture}"
    result = dict(app="romacs", fixture=spec.fixture, label="UNTIMED", load_before=os.getloadavg())
    try:
        if not binary or not perf:
            raise RuntimeError("frame-pointer Romacs executable or perf unavailable")
        with open_session(result, root, spec, args, binary) as opened:
            if not isinstance(opened, Opened):
                raise RuntimeError(opened[1])
            lisp_share.sentence_profile(result, root, binary, perf, args.lisp_share_classifier, *opened)
        (root / "output.tape").unlink()
    except (RuntimeError, OSError, ValueError, subprocess.SubprocessError) as exc:
        result.update(status="refused", reason=str(exc))
    result["load_after"] = os.getloadavg()
    return result


def profiles(run, data, specs, args, env):
    binary = apps.lookup(args.lisp_share)
    perf = apps.lookup("perf")
    data["lisp_share"] = dict(binary=apps.version(binary, "romacs", env, args), sessions=[],
                              classifier=str(args.lisp_share_classifier) if args.lisp_share_classifier else None)
    if binary:
        binary = install(args, binary)
    for spec in specs:
        if spec.app != "romacs":
            continue
        print(f"UNTIMED lisp share / {spec.fixture}", flush=True)
        data["lisp_share"]["sessions"].append(profile_session(run, spec, args, binary, perf))
        write(run, data)


def install(args, binary):
    """BINARY staged as an installation (`shipped.install`), or the run ends."""
    print(f"installing {binary}", flush=True)
    try:
        return shipped.install(args, binary, lambda env: apps.romacs_env(env, args))
    except (RuntimeError, OSError, subprocess.SubprocessError) as exc:
        raise SystemExit(f"Romacs installation failed: {exc}") from exc


def display(value, fraction=False):
    if value is None:
        return "—"
    return f"{value:.1%}" if fraction else f"{value:.2f}"


def refusals(result, name):
    keys = result["phases"].get(name, [])
    physical = keys[0] if name.endswith("held") and keys else None
    samples = (repeats(physical) or keys) if physical else keys
    bad = Counter(key["reason"] for key in samples if key.get("reason"))
    n = sum(bad.values())
    reason = (result.get("reason") or result["errors"].get(name)
              or (physical and physical["reason"]) or ("phase not reached" if not samples else None))
    status = result.get("status") or ("refused" if reason or n*20 > len(samples) else "joined")
    return dict(status=status, attempted=len(samples), refused=n, reason=reason, reasons=dict(bad))


def phase_report(result, name):
    keys = result["phases"].get(name, [])
    counts = result["key_accounting"][name]
    details = [counts["reason"]] if counts["reason"] else []
    details.extend(f"{count} × {cause}" for cause, count in counts["reasons"].items()
                   if cause != counts["reason"])
    summary = latency_summary([key for key in keys if not key.get("reason")])
    if name == "sentence" and keys:
        details.append(placement(keys))
    if name == "down" and result["fixture"] == "wrap" and keys:
        inked = sum(bool(key.get("destination_row_ink")) for key in keys)
        details.append(f"{inked}/{len(keys)} landed on a continuation row")
    if name.endswith("held") and keys:
        held = keys[0]["held"]
        details.append("p50/p95/max ms " + "/".join(display(held[k]) for k in ("p50_ms", "p95_ms", "max_ms"))
                       + f", CV {display(held['cv'])}")
        details.append(f"first repeat {display(keys[0]['repeat_present_delay_ms'])} ms, "
                       f"steady p50 {display(keys[0]['repeat_steady']['p50_ms'])} ms")
        summary |= {key: None for key in ("first", "two", "p50_ms", "p99_ms")}
        summary["n"] = held["n"]
    if problem := next((key["receipt_problem"] for key in keys if key.get("receipt_problem")), None):
        details.append(problem)
    if name == "sentence" and (cadence := result.get("sentence_input")):
        details.append(f"physical key gap p50/max {display(cadence['p50_ms'])}/{display(cadence['max_ms'])} ms")
    if load := result.get("load"):
        details.append(f"1-min load {display(load[0])}→{display(load[-1])}"
                       + (f" (SMOKE: above {SMOKE_LOAD})" if max(load) > SMOKE_LOAD else ""))
    drawn = f"{summary['drawn_n']} / {display(summary['drawn_p50_ms'])} / {display(summary['drawn_p99_ms'])}"
    return [result["app"], result["fixture"], name, counts["status"], str(summary["n"]),
            f"{counts['refused']}/{counts['attempted']}",
            display(summary["first"], True), display(summary["two"], True),
            display(summary["p50_ms"]), display(summary["p99_ms"]), drawn, " · ".join(details)]


def placement(keys):
    """How many KEYS were scored in a shifted cell, and how many over the
    ink of a closer an electric pair had put there."""
    shifted = sum(any(key.get("cell_shift_px") or ()) for key in keys)
    paired = sum(bool(key.get("over_ink")) for key in keys)
    return f"{shifted} shifted, {paired} over a paired closer"


def world_note(row):
    """What a Romacs session's world report says, for the header."""
    world = row.get("world")
    if not row["app"].startswith("romacs"):
        return ""
    if world is None:
        return ", no world report (no session)"
    if shipped.restored(world):
        return ", world restored" + (" (installed)" if world.get("installed") else "")
    return f", world NOT restored: {json.dumps(world)}"


def shipped_report(apps_run):
    lines = ["", "## As shipped, except", "", *(f"- {line}" for line in shipped.COMMON)]
    for app in apps_run:
        lines += [f"- {app}: {line}" for line in shipped.DIFFERENCES[app]]
    return lines


def table_row(cells):
    return "| " + " | ".join(cell.replace("|", r"\|").replace("\n", " ") for cell in cells) + " |"


def share_report(profile):
    binary = profile["binary"]
    lines = ["", "## UNTIMED Lisp share", "",
             f"Frame-pointer Romacs SHA-256 {binary.get('sha256', 'unavailable')}.",
             "The external classifier reports interpreter-leaf share and the on-stack upper bound.", "",
             "| Mode | Status | Samples in key windows | Sampled period | Classifier output |",
             "| --- | --- | ---: | ---: | --- |"]
    for row in profile["sessions"]:
        lines.append(table_row([row["fixture"], row["status"], str(row.get("samples", "—")),
                                str(row.get("sampled_period", "—")),
                                row.get("classifier_line") or row.get("reason", "")]))
    return lines


def report(data):
    lines = [f"# {data['label']} key to first letter present", "",
             "Presentation timestamps are from the private headless compositor.",
             f"Output 1280×900 at scale 1, requested {data['refresh']} Hz. Font Iosevka 12 pt / 16 px.",
             "Each app runs as shipped, except for the lines under \"As shipped, except\".",
             ("Motion rows press C-f or C-n in the Emacsen and Right or Down elsewhere; "
              "their endpoint is the first present showing the caret at its destination."),
             f"Host load averages before {data['load_before']} and after {data['load_after']}.",
             f"Compositor {str(data['compositor'].get('version') or data['compositor']['path']).splitlines()[0]}.",
             f"{data['planned_sessions']} planned app/fixture entries.", ""]
    if data["label"] == "SMOKE":
        lines += ["SMOKE validates the joins: its counts are not a timed run's.", ""]
    else:
        lines += [f"A timed session whose 1-minute load was above {SMOKE_LOAD} at its start or end "
                  "is marked SMOKE in its rows' detail.", ""]
    for app, identity in data["versions"].items():
        version = identity.get("version") or identity.get("error") or identity.get("path")
        lines.append(f"- {app} — {str(version).splitlines()[0]}")
    for app, grammar in data.get("c_grammar", {}).items():
        lines.append(f"- {app} C grammar — {grammar}")
    lines += ["", "c-ts compares the Emacsen like for like: c-ts-mode on the grammars above. "
              "cc-mode-reference is GNU cc-mode (reference), what most GNU users run; Romacs's c-mode is c-ts-mode."]
    for row in data["sessions"]:
        if gfx := row.get("graphics"):
            cadence = row.get("refresh", {})
            lines.append(f"- {row['app']} / {row['fixture']} — backend {gfx['backend'] or 'unreported'}, "
                         f"present mode {gfx['present_mode'] or 'unreported'}, "
                         f"{display(cadence.get('median_hz'))} Hz median / {display(cadence.get('mean_hz'))} Hz mean"
                         + (" (verified)" if cadence.get("verified") and not cadence.get("problem")
                            else " (unverified)")
                         + f", heartbeat only {display(row.get('heartbeat_only', {}).get('mean_hz'))} Hz mean"
                         + (f", seat repeat {row['repeat']['rate']} Hz after {row['repeat']['delay_ms']} ms"
                            if row.get("repeat") else "")
                         + (f", major mode {row['major_mode']}" if row.get("major_mode") else "")
                         + world_note(row))
    lines += shipped_report(data["versions"])
    lines += ["", "| App | Fixture | Workload | Status | n | Refused / attempted | First | Within two | p50 ms | p99 ms | Romacs drawn n / p50 / p99 ms | Detail |",
              "| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |"]
    for result in data["sessions"]:
        for name in result["workloads"]:
            row = phase_report(result, name)
            if cadence := result.get("phase_refresh", {}).get(name):
                row[-1] += f" · presents {display(cadence['mean_hz'])} Hz mean"
                if not cadence["verified"]:
                    row[-1] += " (unverified)"
            lines.append(table_row(row))
    if "lisp_share" in data:
        lines.extend(share_report(data["lisp_share"]))
    return "\n".join(lines) + "\n"


def write(run, data):
    for name, contents in (("report.json", json.dumps(data, indent=2)+"\n"), ("report.md", report(data))):
        pending = run / (name + ".new")
        pending.write_text(contents)
        pending.replace(run / name)


def main():
    args = args_for()
    signal.signal(signal.SIGTERM, exit_on_signal)
    args.output.mkdir(parents=True, exist_ok=True)
    if args.grammars is None:
        args.grammars = apps.pinned_grammars(args)
    specs = list(plan(args))
    if not specs:
        raise SystemExit("no app/fixture sessions selected")
    run = Path(mkdtemp(prefix=f"{args.mode}-{args.refresh}-", dir=args.output))
    env = private_env(run / "versions")
    versions = {app: apps.lookup(getattr(args, "romacs" if app == "romacs-term" else app))
                for app in (args.app or apps.APPS)}
    romacs = versions.get("romacs") or versions.get("romacs-term")
    staged = install(args, romacs) if romacs else None
    binaries = {app: staged if app.startswith("romacs") else path for app, path in versions.items()}
    data = dict(label=args.mode.upper(), refresh=args.refresh, seed=args.seed, load_before=os.getloadavg(),
                versions={app: apps.version(path, app, env, args) for app, path in versions.items()},
                compositor=apps.version(args.compositor, "compositor", env, args),
                c_grammar={app: apps.c_grammar(path, app, env, args) for app, path in versions.items()
                           if app in ("gnu", "romacs")},
                runtime=str(args.runtime), grammars=str(args.grammars) if args.grammars else None,
                installed=str(staged) if staged else None, planned_sessions=len(specs), sessions=[])
    print(f"{data['label']} {run}", flush=True)
    for spec in specs:
        print(f"{data['label']} {spec.app} / {spec.fixture}", flush=True)
        data["sessions"].append(run_session(run, spec, args, binaries[spec.app]))
        data["load_after"] = os.getloadavg()
        write(run, data)
    if args.lisp_share:
        profiles(run, data, specs, args, env)
    pixel_refused = any(phase_report(row, name)[3] == "refused"
                        for row in data["sessions"] for name in row["workloads"])
    profile_refused = any(row["status"] == "refused" for row in data.get("lisp_share", {}).get("sessions", []))
    return int(pixel_refused or profile_refused)


def exit_on_signal(_signum, _frame):
    raise SystemExit(143)


if __name__ == "__main__":
    raise SystemExit(main())
