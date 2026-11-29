#!/usr/bin/env python3
"""Record pointer semantics from the pinned X11 GNU Emacs in a private Xvfb."""

import argparse
from contextlib import ExitStack
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time

HERE = Path(__file__).resolve().parent
SITES = ("plain", "past-eol", "tab", "wide", "invisible", "wrapped")
LAYOUTS = ("single", "below", "right")

ORACLE_INIT = r"""
(defun wheel-oracle-raw (file count ready)
  (with-temp-file ready (insert "ready"))
  (let ((events (cl-loop repeat count collect (read-event nil nil .65))))
    (with-temp-file file
      (insert (prin1-to-string
               (mapcar (lambda (ev) (and ev (list ev (wheel-fixture-event ev))))
                       events))))))
"""

def wait_for(predicate):
    for _ in range(300):
        if value := predicate():
            return value
        time.sleep(.05)
    raise RuntimeError("private GNU GUI did not answer")


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


class XTest:
    def __init__(self, display):
        self.x11 = c.CDLL("libX11.so.6")
        self.xtst = c.CDLL("libXtst.so.6")
        signatures = {
            "XOpenDisplay": ([c.c_char_p], c.c_void_p),
            "XCloseDisplay": ([c.c_void_p], c.c_int),
            "XDefaultRootWindow": ([c.c_void_p], c.c_ulong),
            "XQueryTree": ([c.c_void_p, c.c_ulong, c.POINTER(c.c_ulong), c.POINTER(c.c_ulong),
                            c.POINTER(c.POINTER(c.c_ulong)), c.POINTER(c.c_uint)], c.c_int),
            "XFetchName": ([c.c_void_p, c.c_ulong, c.POINTER(c.c_char_p)], c.c_int),
            "XFree": ([c.c_void_p], c.c_int),
            "XSetInputFocus": ([c.c_void_p, c.c_ulong, c.c_int, c.c_ulong], c.c_int),
            "XSync": ([c.c_void_p, c.c_int], c.c_int),
            "XStringToKeysym": ([c.c_char_p], c.c_ulong),
            "XKeysymToKeycode": ([c.c_void_p, c.c_ulong], c.c_uint),
        }
        for name, (argtypes, restype) in signatures.items():
            function = getattr(self.x11, name)
            function.argtypes, function.restype = argtypes, restype
        for name in ("Key", "Button"):
            getattr(self.xtst, f"XTestFake{name}Event").argtypes = [c.c_void_p, c.c_uint, c.c_int, c.c_ulong]
        self.xtst.XTestFakeMotionEvent.argtypes = [c.c_void_p, c.c_int, c.c_int, c.c_int, c.c_ulong]
        self.display = self.x11.XOpenDisplay(display.encode())
        if not self.display:
            raise RuntimeError("cannot connect to private Xvfb")

    def close(self):
        self.x11.XCloseDisplay(self.display)

    def focus(self):
        root = self.x11.XDefaultRootWindow(self.display)
        current, parent, count = c.c_ulong(), c.c_ulong(), c.c_uint()
        children = c.POINTER(c.c_ulong)()
        self.x11.XQueryTree(self.display, root, c.byref(current), c.byref(parent),
                            c.byref(children), c.byref(count))
        try:
            for i in range(count.value):
                name = c.c_char_p()
                if self.x11.XFetchName(self.display, children[i], c.byref(name)):
                    title = name.value
                    self.x11.XFree(name)
                    if title and b"wheel-oracle" in title:
                        self.x11.XSetInputFocus(self.display, children[i], 2, 0)
                        self.x11.XSync(self.display, 0)
                        return True
        finally:
            if children:
                self.x11.XFree(children)

    def send(self, xy, button, repeat, modifiers):
        self.xtst.XTestFakeMotionEvent(self.display, -1, *xy, 0)
        codes = [
            self.x11.XKeysymToKeycode(self.display, self.x11.XStringToKeysym(name.encode()))
            for name in modifiers
        ]
        if not all(codes):
            raise RuntimeError(f"unknown X modifiers {modifiers}")
        for code in codes:
            self.xtst.XTestFakeKeyEvent(self.display, code, 1, 0)
        for _ in range(repeat):
            self.xtst.XTestFakeButtonEvent(self.display, button, 1, 0)
            self.xtst.XTestFakeButtonEvent(self.display, button, 0, 0)
            self.x11.XSync(self.display, 0)
            time.sleep(.035)
        for code in reversed(codes):
            self.xtst.XTestFakeKeyEvent(self.display, code, 0, 0)
        self.x11.XSync(self.display, 0)


class Oracle:
    def __init__(self, args, root, stack):
        self.root = root
        self.last_injected = None
        self.binary = Path(args.emacs).resolve()
        for folder in ("home", "config", "cache", "server"):
            (root / folder).mkdir(mode=0o700)
        env = {key: value for key, value in os.environ.items()
               if key not in ("XAUTHORITY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS")}
        self.env = env | {
            "HOME": str(root / "home"), "XDG_CONFIG_HOME": str(root / "config"),
            "XDG_CACHE_HOME": str(root / "cache"), "DISPLAY": ":91",
            "FONTCONFIG_FILE": os.environ["ROMACS_GNU_GUI_FONTCONFIG"],
        }
        log = stack.enter_context((root / "gnu.log").open("w"))
        server = subprocess.Popen(
            [args.xvfb, ":91", "-screen", "0", "1600x1000x24", "-noreset", "-nolisten", "tcp", "-ac"],
            cwd=root, env=self.env, stdout=log, stderr=log,
        )
        stack.callback(stop, server)
        wait_for(lambda: Path("/tmp/.X11-unix/X91").is_socket())
        self.x = XTest(":91")
        stack.callback(self.x.close)
        (root / "init.el").write_text(f"""
(condition-case err
  (progn
(setq inhibit-startup-screen t frame-title-format "wheel-oracle")
(setq server-socket-dir {json.dumps(str(root / "server"))})
(require 'server)
(require 'cl-lib)
(scroll-bar-mode -1)
(tool-bar-mode -1)
(menu-bar-mode -1)
(load {json.dumps(str(HERE / "wheel_fixture.el"))} nil t)
{ORACLE_INIT}
(server-start))
  (error (with-temp-file {json.dumps(str(root / "init-error"))} (prin1 err (current-buffer)))))
""")
        emacs = subprocess.Popen(
            [args.emacs, "-Q", "--geometry", "90x38+40+40", "-fn", "DejaVu Sans Mono-12",
             "--load", str(root / "init.el")],
            cwd=root, env=self.env, stdout=log, stderr=log,
        )
        stack.callback(stop, emacs)
        socket = root / "server/server"
        def ready():
            error = root / "init-error"
            if error.exists():
                raise RuntimeError(error.read_text())
            return socket.is_socket()
        wait_for(ready)
        self.client = [str(Path(args.emacs).with_name("emacsclient")), "-s", str(socket), "-e"]
        wait_for(self.x.focus)

    def eval(self, form):
        return subprocess.check_output(self.client + [form], env=self.env, cwd=self.root,
                                       text=True, timeout=10).strip()

    def point(self, site):
        x, y = map(int, self.eval(f"(wheel-fixture-coordinates '{site})")[1:-1].split())
        frame_x, frame_y = map(int, self.eval("(let ((p (cdr (assq 'outer-position (frame-geometry))))) (list (car p) (cdr p)))")[1:-1].split())
        return x + frame_x, y + frame_y

    def raw(self, layout, site, button, repeat=1, modifiers=()):
        self.eval(f"(wheel-fixture-setup '{layout})")
        xy = self.point(site)
        time.sleep(.55)
        ready, out = self.root / "ready", self.root / "raw"
        ready.unlink(missing_ok=True)
        out.unlink(missing_ok=True)
        count = 2 * repeat if button == 1 else repeat
        self.eval(f"(progn (run-at-time .05 nil #'wheel-oracle-raw \"{out}\" {count} \"{ready}\") t)")
        wait_for(ready.exists)
        self.x.send(xy, button, repeat, modifiers)
        wait_for(lambda: out.exists() and out.stat().st_size)
        return out.read_text()

    def command(self, layout, site, button, expected_logs=0, repeat=1, modifiers=(), lines=None):
        self.eval(f"(wheel-fixture-setup '{layout})")
        xy = self.point(site)
        if expected_logs:
            self.eval("(wheel-fixture-bind-log)")
        before = self.eval("(wheel-fixture-state)")
        time.sleep(.55)
        if lines is None:
            self.x.send(xy, button, repeat, modifiers)
        else:
            # Core XTest emits separate detents. Exercise GNU's explicit
            # line-count wire form through the ordinary Lisp command reader.
            self.last_injected = self.eval(f"""(pcase-let ((`(,x ,y) (wheel-fixture-coordinates '{site})))
                           (let* ((position (posn-at-x-y x y (selected-frame)))
                                  (event (list 'wheel-down position 1 {lines})))
                             (setq unread-command-events (list (cons t event)))
                             (list event (wheel-fixture-event event))))""")
        if expected_logs:
            wait_for(lambda: int(self.eval("(length wheel-fixture-events)")) == expected_logs)
        else:
            wait_for(lambda: self.eval("(wheel-fixture-state)") != before)
        return " ".join(self.eval("(wheel-fixture-result)").split())


def record(oracle):
    data = {
        "gnu": oracle.eval("(list emacs-version emacs-repository-version window-system)"),
        "binary_sha256": hashlib.sha256(oracle.binary.read_bytes()).hexdigest(),
        "hits": {},
        "commands": {},
        "raw": {},
    }
    for layout in LAYOUTS:
        for button, name in ((1, "click"), (5, "wheel-down")):
            data["commands"][f"{layout}/{name}"] = oracle.command(layout, "plain", button)
        oracle.eval(f"(wheel-fixture-setup '{layout})")
        data["hits"][layout] = {
            site: oracle.eval(f"(wheel-fixture-hit '{site})") for site in SITES
        }
    data["commands"]["single/three-lines"] = oracle.command("single", "plain", 5, lines=3)
    raw = data["raw"]
    raw["explicit-lines/5"] = oracle.last_injected
    for site in ("plain", "past-eol", "fringe", "mode-line", "scroll-bar"):
        if site == "scroll-bar":
            oracle.eval("(set-frame-parameter nil 'vertical-scroll-bars 'right)")
            oracle.eval("(wheel-fixture-setup 'single)")
            data["scroll_bar"] = oracle.eval(
                "(list (frame-parameter nil 'vertical-scroll-bars) (window-scroll-bars)"
                " (wheel-fixture-coordinates 'scroll-bar)"
                " (wheel-fixture-hit 'scroll-bar))")
            if not "right" in data["scroll_bar"]:
                raise RuntimeError(f"GNU scrollbar fixture: {data['scroll_bar']}")
        for button in (1, 4, 5):
            raw[f"single/{site}/{button}"] = oracle.raw("single", site, button)
    oracle.eval("(scroll-bar-mode -1)")
    for name, keys in (
        ("S", ("Shift_L",)), ("C", ("Control_L",)), ("M", ("Alt_L",)),
        ("C-M-S", ("Control_L", "Alt_L", "Shift_L")),
    ):
        for button in (1, 5):
            raw[f"{name}/{button}"] = oracle.raw("single", "plain", button, modifiers=keys)
    for repeat in (2, 3):
        for button in (1, 5):
            raw[f"{repeat}x/{button}"] = oracle.raw("single", "plain", button, repeat)
    for button in (6, 7):
        raw[f"single/plain/{button}"] = oracle.raw("single", "plain", button)
    for layout in ("below", "right"):
        for button in (1, 5):
            raw[f"{layout}/plain/{button}"] = oracle.raw(layout, "plain", button)
    for site, button, logs in (("fringe", 1, 2), ("mode-line", 1, 2), ("plain", 4, 1)):
        data["commands"][f"logged/{site}/{button}"] = oracle.command("single", site, button, logs)
    data["commands"]["logged/double-click"] = oracle.command("single", "plain", 1, 4, 2)
    data["commands"]["logged/three-lines"] = oracle.command(
        "single", "plain", 5, 1, lines=3,
    )
    keys = ("Control_L", "Alt_L", "Shift_L")
    data["commands"]["logged/C-M-S-click"] = oracle.command("single", "plain", 1, 2, modifiers=keys)
    data["commands"]["logged/C-M-S-wheel"] = oracle.command("single", "plain", 5, 1, modifiers=keys)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--emacs", default=os.environ.get("ROMACS_GNU_GUI_BINARY"))
    parser.add_argument("--xvfb", default=str(Path(os.environ["ROMACS_DISPLAY_TOOLS"]) / "Xvfb"))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not Path("/tmp/.motion-private").is_file():
        parser.error("mount a private /tmp with .X11-unix and .motion-private using bwrap")
    with ExitStack() as stack:
        root = Path(tempfile.mkdtemp(prefix="xo-"))
        data = record(Oracle(args, root, stack))
        args.output.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")


if __name__ == "__main__":
    main()
