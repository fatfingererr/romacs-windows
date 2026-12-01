"""Each app as shipped: the sandbox, Romacs's installation, and what still differs."""
from hashlib import file_digest
import json
import os
from pathlib import Path
import shutil
import subprocess

from apps import FIXTURES
from lab import private_env

# In-namespace names. Short paths keep Zed's and the agent host's Unix
# socket names within sockaddr_un, whatever --output's length.
ALIAS = Path("/mnt")
INSTALL = Path("/keypath")
EXECUTABLE = "romacs-vm-gui"

EXPLICIT_ROWS = ("Explicit-mode rows ("
                 + ", ".join(f"{name}: `{fixture.mode}`" for name, fixture in FIXTURES.items() if fixture.explicit)
                 + ") call their mode; the others visit the file as a user does.")
# Only what makes the comparison possible, one line each; everything else is
# the app as it ships. The report's header prints these.
COMMON = (
    "Private headless labwc, the window maximized without decorations; no network, no session D-Bus.",
    "Fresh private HOME, XDG directories and TMPDIR: no user configuration exists.",
)
DIFFERENCES = {
    "romacs": (
        "Launched as `romacs-vm-gui --loadup` itself, not through the server-first launcher.",
        "`--trace-latency` writes input and settlement receipts to stderr.",
        "Installed as an installer does: Lisp compiled ahead of use and the world built beside the executable.",
        "Harness `--load` file: Iosevka 12 pt, the fixture's foreground and background, a magenta caret.",
        "Harness `--load` file: the caret neither blinks nor animates (no glide, trail, morph or colour cycle).",
        "Harness `--load` file: no startup screen; it visits the fixture and indents the insertion line.",
        "Harness `--load` file: F8 is the warm barrier.",
        EXPLICIT_ROWS,
        "Chat fixture: the composer, against a local fake Codex, shows no mode line.",
    ),
    "gnu": (
        "No -Q: the pinned build has no site-start or default library.",
        "Harness `--load` file: Iosevka 12 pt, the fixture's foreground and background, a magenta caret.",
        "Harness `--load` file: the caret does not blink.",
        "Harness `--load` file: no startup screen; it visits the fixture and indents the insertion line.",
        "Harness `--load` file: F8 is the warm barrier.",
        EXPLICIT_ROWS,
    ),
    "zed": (
        "Settings: Iosevka 16 px, a theme of the fixture's colours with a magenta caret, the caret does not blink.",
        "Theme: the active line, highlighted line and gutter take the background colour (no current-line highlight).",
        "Launched with `--foreground` and a private `--user-data-dir`.",
        "Settings: no language servers (the sandbox has no network to fetch them), no update check, no telemetry.",
        "Settings: no restored session, worktrees trusted without a prompt; the fixture opens at its insertion column.",
    ),
    "romacs-term": (
        "Romacs as in its editor rows; the harness `--load` file opens `romacs-term` on the raw cat fixture.",
        "The terminal buffer shows no mode line; `ROMACS_PRESENT_TRACE` records its native presents.",
    ),
    "ghostty": (
        "Config: Iosevka 12 pt without contextual alternates, the fixture's colours, a steady magenta block caret.",
        "Config: no window decoration or padding, no shell integration, no single instance.",
    ),
    "alacritty": (
        "Config: Iosevka 12 pt, the fixture's colours, a steady magenta block caret, maximized, no decorations.",
    ),
}


def root_binds(entries):
    """Bubblewrap options that rebuild the host root's ENTRIES, (name,
    symlink target or None) pairs, on the sandbox's own root.  That root is
    a tmpfs the user owns, as Romacs's world store asks of `/`: binding the
    host's `/` itself would show it owned by an unmapped user."""
    options = []
    for name, target in sorted(entries):
        if name in ("proc", "tmp", ALIAS.name, INSTALL.name):
            continue
        path = f"/{name}"
        options += ["--symlink", target, path] if target is not None else ["--dev-bind", path, path]
    return options


def host_root():
    """The host root's entries for `root_binds`."""
    return [(entry.name, os.readlink(entry.path) if entry.is_symlink() else None)
            for entry in os.scandir("/") if entry.is_symlink() or entry.is_dir()]


def sandbox(bwrap, argv, env, root, install=None):
    """ARGV and ENV inside a sandbox whose private ROOT is ALIAS and whose
    INSTALL directory, when given, is the staged Romacs installation."""
    names = {str(root): str(ALIAS)} | ({str(install): str(INSTALL)} if install else {})
    def inside(value):
        value = str(value)
        for outside, alias in names.items():
            value = value.replace(outside, alias)
        return value
    options = ["--unshare-net", "--unshare-pid", "--die-with-parent", *root_binds(host_root()),
               "--proc", "/proc", "--bind", root, ALIAS, "--bind", root / "tmp", "/tmp", "--chdir", ALIAS]
    if install:
        options += ["--bind", install, INSTALL]
    return ([bwrap, *map(str, options), "--", *map(inside, argv)],
            {key: inside(value) for key, value in env.items()})


def world(stderr):
    """How a Romacs session booted, from its `romacs-world:` lines: the last
    one that names a mode, with `installed_refused` saying why the
    installation's world was not used when a line says so; or None."""
    lines = stderr.read_text(errors="replace").splitlines() if stderr.is_file() else []
    reports = [json.loads(line.partition(": ")[2]) for line in lines
               if line.startswith("romacs-world: {")]
    modes = [report for report in reports if "mode" in report]
    if not modes:
        return None
    refused = [report["reason"] for report in reports
               if "mode" not in report and "installed" in report and "reason" in report]
    return modes[-1] | ({"installed_refused": refused[-1]} if refused else {})


def restored(report):
    """Whether REPORT (`world`) restored the installation's world: a world
    the launch built into the user's cache instead is not what ships."""
    return bool(report) and report.get("mode") == "restored" and report.get("installed") is True


def prepared(text):
    """The `prepared` reports of a --world-build's output TEXT; an error when
    it reported Lisp errors or nothing prepared."""
    reports = []
    for line in text.splitlines():
        if line.startswith("romacs-world: {"):
            report = json.loads(line.partition(": ")[2])
            if report.get("lisp_errors"):
                raise RuntimeError(f"--world-build reported Lisp errors: {report['lisp_errors']}")
            if report.get("mode") == "prepared":
                reports.append(report)
    if not reports:
        raise RuntimeError("--world-build did not report a prepared world")
    return reports


def install(args, binary, env_for):
    """Stage BINARY as an installation under --output, as an installer
    makes one: its Lisp compiled ahead of use, then the world its launches
    restore built beside it (EXECUTABLE.worlds). Both run in the sandbox the
    sessions use, so the world's key is theirs; both are quick once current.
    ENV_FOR adds Romacs's runtime to an environment. The staged executable."""
    with open(binary, "rb") as source:
        digest = file_digest(source, "sha256").hexdigest()
    stage = args.output / "install" / digest[:16]
    staged = stage / EXECUTABLE
    if not staged.is_file():
        # Copied whole, then renamed, so an interrupted copy leaves no
        # truncated executable to be taken for a staged one.
        stage.mkdir(mode=0o700, parents=True, exist_ok=True)
        partial = stage / f".{EXECUTABLE}.partial"
        shutil.copy2(binary, partial)
        partial.replace(staged)
    work = stage / "prepare"
    if work.exists():
        shutil.rmtree(work)
    env = env_for(private_env(work))
    for name, command, accept in (
        ("compile-lisp", [INSTALL / EXECUTABLE, "--compile-lisp-tree", "--jobs", "4"], (0, 2)),
        ("world-build", [INSTALL / EXECUTABLE, "-Q", "--loadup", "--world-store",
                         INSTALL / f"{EXECUTABLE}.worlds", "--world-build"], (0,)),
    ):
        argv, inner = sandbox(args.bwrap, command, env, work, stage)
        done = subprocess.run(argv, env=inner, cwd=work, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL, timeout=3600)
        (stage / f"{name}.log").write_text(done.stdout + done.stderr)
        if done.returncode not in accept:
            raise RuntimeError(f"{name} exited {done.returncode}; see {stage / f'{name}.log'}")
    prepared(done.stdout + done.stderr)
    return staged
