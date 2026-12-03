"""App fixtures, isolated configuration, launch and identity receipts."""
from dataclasses import dataclass
from hashlib import file_digest
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from lab import private_env

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO / "tools/lib"))
import treesit_grammars  # noqa: E402
FONT = "Iosevka"
FG, BG, CARET = "#e0e0e0", "#181818", "#ff00ff"
TERMINALS = ("romacs-term", "ghostty", "alacritty")
APPS = ("romacs", "gnu", "zed", *TERMINALS)
INIT = HERE / "init.el"
# The composer fixtures: CHATS[name] synthetic sessions stream beside it.
CHATS = {"chat": 0, "chat-streams": 3}
LINE = 51
GAP = 32  # blank cells between the caret and the line's existing text


@dataclass(frozen=True)
class Fixture:
    suffix: str
    # The mode an EXPLICIT row's Emacsen call. Any other row visits its file
    # as a user does, and the app picks the mode (auto-mode-alist and
    # major-mode-remap-alist); MODE then only names the row.
    mode: str
    line: str
    # Zed's caret column. The Emacsen take the mode's indentation, except
    # that a fixture at column 0 starts there in every app.
    column: int = 4
    explicit: bool = False
    # Blank cells between the caret and the line's existing text.
    gap: int = GAP


FIXTURES = {
    "text": Fixture("txt", "text-mode", "Synthetic text fixture, line {i}."),
    "markdown": Fixture("md", "markdown-mode", "Paragraph **{i}** and `code`.", column=0),
    "elisp": Fixture("el", "emacs-lisp-mode", '(message "fixture {i}")'),
    "c-ts": Fixture("c", "c-ts-mode", "int value_{i} = {i};", explicit=True),
    # GNU's CC Mode, a reference: most GNU users run it. Romacs's c-mode is
    # c-ts-mode, measured by "c-ts", the comparison.
    "cc-mode-reference": Fixture("c", "c-mode", "int value_{i} = {i};", explicit=True),
    "rust": Fixture("rs", "rust-ts-mode", "const VALUE_{i}: u32 = {i};", explicit=True),
    "python": Fixture("py", "python-mode", "value_{i} = {i}"),
    "org": Fixture("org", "org-mode", "* Heading {i}"),
    # One long line, at column 0, for moving down a line that wraps. One
    # blank cell before its text: an app that indents a continuation to the
    # line's leading blanks keeps the caret's column.
    "wrap": Fixture("txt", "text-mode", "Synthetic text fixture, line {i}.", column=0, gap=1),
}
# The wrapped line runs past every screen row a held key reaches, and the
# line after it is blank: ink on the row below the caret is a continuation.
WRAPPED = "Wrapped words fill one long line. " * 100


def make_fixture(root, name):
    fixture = FIXTURES[name]
    lines = [fixture.line.format(i=i) for i in range(1, 101)]
    # Keep the insertion line inside a real body, with blank cells before
    # its existing text. The Emacs fixture computes its own indentation.
    body = {
        "c-ts": ("void keypath_fixture(void)", "{", "/* sentence */", "}"),
        "cc-mode-reference": ("void keypath_fixture(void)", "{", "/* sentence */", "}"),
        "rust": ("fn keypath_fixture() {", "    // fixture body", "// sentence", "}"),
        "python": ("def keypath_fixture():", "    value = 0", "# sentence", ""),
        "elisp": ("(progn", "  (ignore)", ";; sentence", ")"),
    }.get(name)
    if body:
        opening, prior, suffix, closing = body
        lines[LINE-3:LINE+1] = [opening, prior, " "*(fixture.column+fixture.gap)+suffix, closing]
    elif name == "wrap":
        lines[LINE-1:LINE+1] = [" "*fixture.gap + WRAPPED.strip(), ""]
    else:
        lines[LINE-1] = " "*(fixture.column+fixture.gap) + lines[LINE-1]
    path = root / f"fixture.{fixture.suffix}"
    path.write_text("\n".join(lines) + "\n")
    return path


def lookup(command):
    found = shutil.which(command) if command else None
    return str(Path(found).absolute()) if found else None


def row_availability(app, fixture):
    if fixture == "cc-mode-reference" and app != "gnu":
        return "n/a", "GNU cc-mode (reference); Romacs's c-mode is c-ts-mode, the c-ts row"
    if app == "zed" and fixture in ("elisp", "org"):
        return "n/a", "Zed has no corresponding bundled mode"
    if fixture in CHATS and app != "romacs":
        return "n/a", "Romacs agent composer"
    return None


def make_zed(root):
    data = root / "data" / "zed"
    config = data / "config"
    themes = config / "themes"
    themes.mkdir(parents=True)
    # As Zed ships, but for the shared font, colours and steady caret, and
    # what the offline sandbox cannot use (shipped.DIFFERENCES).
    settings = {
        "theme": "Keypath", "buffer_font_family": FONT, "buffer_font_size": 16, "cursor_blink": False,
        "enable_language_server": False, "auto_update": False, "restore_on_startup": "none",
        "session": {"trust_all_worktrees": True, "restore_unsaved_buffers": False},
        "telemetry": {"diagnostics": False, "metrics": False},
    }
    styles = {"editor.background": BG, "background": BG, "text": FG,
              "editor.foreground": FG, "editor.gutter.background": BG,
              "editor.active_line.background": BG, "editor.highlighted_line.background": BG,
              "players": [{"cursor": CARET, "background": CARET, "selection": "#ff00ff44"}]}
    (config / "settings.json").write_text(json.dumps(settings))
    theme = {"name": "Keypath", "appearance": "dark", "style": styles}
    (themes / "keypath.json").write_text(json.dumps({"name": "Keypath", "author": "Romacs",
                                                     "themes": [theme]}))
    return data


def make_ghostty(root):
    config = root / "config" / "ghostty"
    config.mkdir()
    settings = {
        "font-family": FONT, "font-size": "12", "background": BG, "foreground": FG,
        "cursor-color": CARET, "cursor-style": "block", "cursor-style-blink": "false",
        "font-feature": "-calt", "window-decoration": "false", "window-padding-x": "0",
        "window-padding-y": "0", "shell-integration": "none", "gtk-single-instance": "false",
        "confirm-close-surface": "false",
    }
    (config / "config").write_text("".join(f"{name} = {value}\n" for name, value in settings.items()))


def make_alacritty(root):
    config = root / "config" / "alacritty.toml"
    config.write_text(f"""[general]
ipc_socket = false
[window]
decorations = "None"
startup_mode = "Maximized"
[font]
normal.family = "{FONT}"
size = 12.0
[colors.primary]
foreground = "{FG}"
background = "{BG}"
[colors.cursor]
cursor = "{CARET}"
text = "{BG}"
[cursor.style]
shape = "Block"
blinking = "Never"
""")
    return config


def romacs_env(env, args):
    """ENV with the Romacs runtime of ARGS and the shared font."""
    env.update(ROMACS_GUI_FONT=FONT, ROMACS_GUI_FONT_SIZE="12",
               ROMACS_RUNTIME_ROOT=str(args.runtime))
    if args.lisp:
        env["ROMACS_LISP_DIR"] = str(args.lisp)
    return env


def emacs_command(app, binary, env, args):
    # Each Emacs as shipped: no -Q, and a fresh HOME with no init file.
    if args.grammars:
        env["KEYPATH_GRAMMARS"] = str(args.grammars)
    if app == "gnu":
        return [binary, "--load", INIT]
    romacs_env(env, args)
    return [binary, "--loadup", "--trace-latency", "--load", INIT]


def prepare(root, app, fixture, binary, wayland, args):
    env = private_env(root) | {"WAYLAND_DISPLAY": wayland, "KEYPATH_ROOT": str(root)}
    if app in TERMINALS:
        env["KEYPATH_CAT"] = lookup("cat") or "/bin/cat"
        env["KEYPATH_PTY"] = str(HERE / "pty.py")
        pty = [sys.executable, "-B", env["KEYPATH_PTY"]]
        if app == "ghostty":
            make_ghostty(root)
            return [binary, "-e", *pty], env
        if app == "alacritty":
            config = make_alacritty(root)
            return [binary, "-v", "--config-file", config, "-e", *pty], env
        env["ROMACS_PRESENT_TRACE"] = str(root / "present.jsonl")
        return emacs_command(app, binary, env, args), env
    if fixture in CHATS:
        if args.agent_bin_dir:
            env["PATH"] = f"{args.agent_bin_dir}{os.pathsep}{env.get('PATH', '')}"
        (root / "provider").mkdir()
        (root / "claude").mkdir()  # init.el's Claude provider's config directory
        env["KEYPATH_PROVIDER"] = str(HERE / "fake_codex.py")
        if CHATS[fixture]:
            env.update(KEYPATH_STREAMS=str(CHATS[fixture]), KEYPATH_HARNESS=str(HERE.parent / "fake_harness.py"))
        if args.usage_log:
            # The evaluator's `main' records, which init.el flushes each second.
            env["ROMACS_USAGE_LOG"] = str(root / "usage.jsonl")
        return emacs_command(app, binary, env, args), env
    path = make_fixture(root, fixture)
    if app == "zed":
        data = make_zed(root)
        return [binary, "--foreground", "--user-data-dir", data, f"{path}:{LINE}:{FIXTURES[fixture].column+1}"], env
    env.update(KEYPATH_FILE=str(path), KEYPATH_MODE=FIXTURES[fixture].mode)
    if app == "romacs" and getattr(args, "agent_stream", None):
        env.update(KEYPATH_AGENT_STREAM=str(args.agent_stream), KEYPATH_AGENT_STREAM_PACE=args.agent_stream_pace,
                   KEYPATH_AGENT_STREAM_EL=str(HERE.parent / "agent_stream/stream.el"))
        if args.usage_log:
            env["ROMACS_USAGE_LOG"] = str(root / "usage.jsonl")
    if FIXTURES[fixture].explicit:
        env["KEYPATH_EXPLICIT"] = "1"
    if FIXTURES[fixture].column == 0:
        env["KEYPATH_COLUMN"] = "0"
    env["KEYPATH_GAP"] = str(FIXTURES[fixture].gap)
    return emacs_command(app, binary, env, args), env


def version(binary, app, env, args):
    if not binary:
        return {"error": "executable unavailable"}
    with open(binary, "rb") as source:
        digest = file_digest(source, "sha256").hexdigest()
    argv = [binary, "--version"]
    if app.startswith("romacs"):
        env = romacs_env(env.copy(), args)
        # The GUI has no --version option. Identify its executable by digest
        # and record the emulated Emacs version from its matching runtime.
        argv = [binary, "--batch", "-Q", "--eval", '(princ emacs-version)']
    if app == "gnu":
        argv = [binary, "-Q", "--batch", "--eval",
                '(prin1 (list emacs-version emacs-repository-version system-configuration-options))']
    try:
        result = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=10)
        description = (result.stdout or result.stderr).strip()
        return dict(path=binary, sha256=digest, version=description, exit=result.returncode)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return dict(path=binary, sha256=digest, error=str(exc))


def pinned_grammars(args):
    """The grammars Romacs links for the C and Rust rows, built for GNU
    under --output; None where they cannot be built."""
    try:
        directory, args.grammar_commits = treesit_grammars.pinned(REPO, args.output / "grammars", ["c", "rust"])
        return directory
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        print(f"keypath: no pinned grammars for GNU ({exc}); GNU loads its own", file=sys.stderr)
        return None


def c_grammar(binary, app, env, args):
    """The C grammar APP loads with init.el's grammar directory."""
    if not binary:
        return "executable unavailable"
    if app.startswith("romacs"):
        env = romacs_env(env.copy(), args)
    argv = [binary, "-Q", "--batch"]
    if args.grammars:
        argv += ["--eval", f"(push {json.dumps(str(args.grammars))} treesit-extra-load-path)"]
    argv += ["--eval", treesit_grammars.PROBE.format(language="c")]
    try:
        out = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=30).stdout
    except (OSError, subprocess.TimeoutExpired) as exc:
        out = str(exc)
    commits = getattr(args, "grammar_commits", {})
    return treesit_grammars.describe(out, "c", args.grammars if commits else None, commits.get("c"))


def graphics(root, app):
    logs = [root / "app.stderr", root / "app.stdout", root / "display"]
    if app == "zed":
        logs.extend((root / "data" / "zed").rglob("Zed.log"))
    lines = [line for path in logs if path.is_file()
             for line in path.read_text(errors="replace").splitlines()]
    evidence = [line.strip() for line in lines if re.search(
        r"romacs: gpu|adapter info|gpu adapter|using GPU|OpenGL renderer|"
        r"GL renderer|OpenGL.*renderer|renderer=|initialized.*renderer|window-system=|present.mode", line, re.I)]
    present = next((match[1] for line in evidence
                    if (match := re.search(r"present.mode[=: ]+([A-Za-z]+)", line, re.I))), None)
    backend = next((match[1] for line in evidence
                    if (match := re.search(r"\b(?:backend|window-system)[=: ]+([A-Za-z0-9_]+)", line, re.I))), None)
    if app == "zed":
        backend = next((line.rsplit("(", 1)[-1].rstrip(")") for line in evidence
                        if "Selected GPU adapter" in line), None)
    if (backend is None or backend == "io") and any("OpenGL" in line for line in evidence):
        backend = "OpenGL"
    return dict(backend=backend, present_mode=present, evidence=evidence)
