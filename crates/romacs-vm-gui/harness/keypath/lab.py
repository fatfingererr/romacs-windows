"""Private headless labwc, output tape, and virtual keyboard."""
from contextlib import ExitStack
import json
import mmap
import os
from pathlib import Path
import select
import signal
from struct import Struct
import subprocess
import tempfile
import time

from score import Frame

WIDTH, HEIGHT = 1280, 900
RATE, DELAY = 30, 300
SHIFT, CONTROL = 1, 2  # the virtual keyboard's modifier bits
HEADER = Struct("=IIIIQiiii")
REGION = Struct("=iiii")
# A sparse file. A timed 240 Hz session's letter rows write about 400 MB
# at the nominal 8 MB/s, its motion taps about 1.3 GB at 8-10 MB/s over
# some 150 s, and a held move down a few tens of MB; the rest holds over
# 12 s of calibration at up to 138 MB/s.
TAPE_BYTES = 4 * 1024**3
PRIVATE = dict(HOME="home", XDG_CONFIG_HOME="config", XDG_CACHE_HOME="cache",
               XDG_DATA_HOME="data", XDG_STATE_HOME="state", XDG_RUNTIME_DIR="rt", TMPDIR="tmp")


def private_env(root):
    root.mkdir(mode=0o700)
    env = {key: os.environ[key] for key in (
        "PATH", "LANG", "LC_ALL", "LD_LIBRARY_PATH", "XDG_DATA_DIRS",
        "FONTCONFIG_FILE", "FONTCONFIG_PATH", "XKB_CONFIG_ROOT", "SHELL") if key in os.environ}
    for key, name in PRIVATE.items():
        directory = root / name
        directory.mkdir(mode=0o700)
        env[key] = str(directory)
    env.update(LANG=env.get("LANG") or "C.UTF-8", GDK_BACKEND="wayland",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={root}/rt/no-bus",
               DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={root}/rt/no-bus")
    return env


def stop(proc):
    # Each child owns the new session created by spawn.
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(proc.pid, sig)
        except ProcessLookupError:
            break
        if sig == signal.SIGTERM:
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                pass
    proc.wait(timeout=3)


def spawn(stack, argv, root, name, env, *, stdin=subprocess.DEVNULL, stdout=None, **kwargs):
    if stdout is None:
        stdout = stack.enter_context((root / f"{name}.stdout").open("wb"))
    stderr = stack.enter_context((root / f"{name}.stderr").open("wb"))
    proc = subprocess.Popen(argv, env=env, cwd=root, start_new_session=True,
                            stdin=stdin, stdout=stdout, stderr=stderr, **kwargs)
    stack.callback(stop, proc)
    return proc


def wait(check, label, timeout=10, process=None):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if process is not None and process.poll() is not None:
            raise RuntimeError(f"{label}: process exited {process.returncode}")
        if value := check():
            return value
        time.sleep(.006)
    raise RuntimeError(f"timeout waiting for {label}")


def marker_text(path):
    try:
        return path.read_text().strip()
    except FileNotFoundError:
        return None


class Keys:
    def __init__(self, stack, native, root, env):
        self.proc = spawn(stack, [native / "keys"], root, "keys", env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        self.pending = bytearray()
        self.log = stack.enter_context((root / "injections.jsonl").open("w", buffering=1))
        self.seq = 0
        ready = self.read()
        if ready.get("type") != "ready" or ready.get("clock_id") != time.CLOCK_MONOTONIC:
            raise RuntimeError("keyboard did not establish CLOCK_MONOTONIC")
        if ready.get("modifiers") != SHIFT | CONTROL:
            raise RuntimeError("keyboard helper predates Shift and Control; rebuild it with build-native.sh")
        rate, delay = ready.get("repeat_rate"), ready.get("repeat_delay_ms")
        if (rate, delay) != (RATE, DELAY):
            raise RuntimeError(f"seat announced repeat {rate} Hz after {delay} ms, expected {RATE} / {DELAY}")
        self.repeat = dict(rate=rate, delay_ms=delay)

    def read(self):
        fd = self.proc.stdout.fileno()
        end = time.monotonic() + 5
        while b"\n" not in self.pending:
            if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
                raise RuntimeError("virtual keyboard reply timed out")
            data = os.read(fd, 4096)
            if not data:
                raise RuntimeError("virtual keyboard exited")
            self.pending.extend(data)
        line, _, self.pending = self.pending.partition(b"\n")
        print(line.decode(), file=self.log)
        return json.loads(line)

    def receipt(self, key_id):
        down, up = self.read(), self.read()
        if [(row["id"], row["type"]) for row in (down, up)] != [(key_id, "down"), (key_id, "up")]:
            raise RuntimeError("virtual keyboard replies out of order")
        return down | {"released_ns": up["sent_ns"]}

    def presses(self, keys, target, hold_ns=8_000_000, cadence_ns=0):
        first = self.seq+1
        commands = []
        for offset, (code, mods) in enumerate(keys):
            self.seq += 1
            when = target + offset*cadence_ns
            spacing = cadence_ns if offset else 0
            commands.append(f"{self.seq} {when} {code} {mods} {hold_ns} {spacing}\n")
        self.proc.stdin.write("".join(commands).encode())
        return [self.receipt(key_id) for key_id in range(first, self.seq+1)]

    def press(self, code, *, mods=0, target=None, hold_ns=8_000_000):
        when = time.monotonic_ns() if target is None else target
        return self.presses([(code, mods)], when, hold_ns)[0]


def tape_records(view, offset):
    # A writer publishes the header before copying the pixel payload. The
    # following header proves that the record before it was fully written.
    while offset + 2 * HEADER.size <= len(view):
        kind, size, seq, flags, ns, *box = HEADER.unpack_from(view, offset)
        if not kind or not size:
            return
        end = offset + size
        if kind not in range(1, 6) or size < HEADER.size or end > len(view):
            raise ValueError(f"invalid compositor tape at byte {offset}")
        if end + HEADER.size > len(view) or not HEADER.unpack_from(view, end)[0]:
            return
        if kind == 4 and size - HEADER.size != box[2]*box[3]*4:
            raise ValueError(f"invalid pixel payload at commit {seq}")
        pixels = view[offset+HEADER.size:end] if kind == 4 else None
        yield end, kind, seq, flags, ns, tuple(box), pixels
        offset = end


class Tape:
    def __init__(self, stack, path):
        source = stack.enter_context(path.open("rb"))
        self.view = stack.enter_context(mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ))
        self.offset = 0
        self.parts = {}

    def update(self):
        for end, kind, seq, flags, ns, box, pixels in tape_records(self.view, self.offset):
            self.offset = end
            if kind == 2:
                continue
            frame = self.parts.setdefault(seq, {})
            if kind == 5:
                frame.setdefault(5, []).append(flags)
            else:
                if kind in frame:
                    raise ValueError(f"duplicate tape event {kind} at commit {seq}")
                frame[kind] = ns, flags, box, pixels

    def frames(self, roi, begin=0, end=None):
        self.update()
        frames = []
        for seq, row in self.parts.items():
            ns, presented, _, _ = row.get(3, (0, 0, None, None))
            if not presented or ns < begin or end is not None and ns >= end:
                continue
            commit = row[1][0] if 1 in row else None
            _, _, box, pixels = row.get(4, (0, 0, None, None))
            frames.append(Frame(seq, ns, commit, roi, pixels if box == roi else None,
                                tuple(row.get(5, ()))))
        return sorted(frames, key=lambda frame: frame.ns)

    def discard_before(self, stamp):
        self.parts = {seq: row for seq, row in self.parts.items()
                      if 1 not in row or row[1][0] >= stamp}


def compositor_env(env, args):
    graphics = dict(WLR_BACKENDS="headless", WLR_RENDERER="gles2", WLR_HEADLESS_OUTPUTS="1",
                    WLR_LIBINPUT_NO_DEVICES="1", LIBSEAT_BACKEND="noop", RIG_OUTPUT_TAPE="1")
    if args.mesa:
        mesa = args.mesa
        graphics.update(__EGL_VENDOR_LIBRARY_FILENAMES=str(mesa / "share/glvnd/egl_vendor.d/50_mesa.json"),
                        GBM_BACKENDS_PATH=str(mesa / "lib/gbm"), LIBGL_DRIVERS_PATH=str(mesa / "lib/dri"))
    if args.render_node:
        graphics["WLR_RENDER_DRM_DEVICE"] = str(args.render_node)
    return env | graphics


def output_mode(args, env):
    command = [args.randr, "--output", "HEADLESS-1", "--custom-mode",
               f"{WIDTH}x{HEIGHT}@{args.refresh}Hz", "--scale", "1"]
    subprocess.run(command, env=env, check=True, timeout=12)
    modes = json.loads(subprocess.check_output([args.randr, "--json"], env=env, timeout=12))
    if len(modes) != 1 or modes[0]["name"] != "HEADLESS-1" or modes[0]["scale"] != 1 or not any(
        m["current"] and (m["width"], m["height"], m["refresh"]) == (WIDTH, HEIGHT, args.refresh)
        for m in modes[0]["modes"]
    ):
        raise RuntimeError(f"unexpected output mode {modes}")
    return modes[0]


class Lab:
    def __init__(self, stack: ExitStack, root: Path, args):
        env = private_env(root)
        # A socket's path must fit in 108 bytes, which a run directory's
        # need not: the compositor's runtime directory is a short one, in
        # the host's runtime directory, which the app's sandbox shows (its
        # /tmp is the run's own).
        env["XDG_RUNTIME_DIR"] = stack.enter_context(
            tempfile.TemporaryDirectory(prefix="keypath-", dir=os.environ["XDG_RUNTIME_DIR"]))
        self.region = root / "region"
        self.region.write_bytes(REGION.pack(0, 0, 0, 0))
        path = root / "output.tape"
        with path.open("wb") as tape:
            tape.truncate(TAPE_BYTES)
        self.tape = Tape(stack, path)
        config = Path(env["XDG_CONFIG_HOME"])
        (config / "rc.xml").write_text(f"""<labwc_config>
          <keyboard><repeatRate>{RATE}</repeatRate><repeatDelay>{DELAY}</repeatDelay></keyboard>
          <windowRules><windowRule identifier="*" serverDecoration="no"><action name="Maximize"/></windowRule></windowRules>
          </labwc_config>""")
        compositor = spawn(stack, ["sh", "-c", 'exec 8< "$1" 9<> "$2"; exec "$3" -d -C "$4"',
                                   "keypath", self.region, path, args.compositor, config],
                           root, "compositor", compositor_env(env, args))
        def socket():
            return next((p for p in Path(env["XDG_RUNTIME_DIR"]).glob("wayland-*") if p.is_socket()), None)
        self.env = env | {"WAYLAND_DISPLAY": str(wait(socket, "labwc socket", 45, compositor))}
        self.mode = output_mode(args, self.env)
        self.keys = Keys(stack, args.native, root, self.env)
        self.heartbeat = spawn(stack, [args.native / "flip"], root, "heartbeat", self.env)

    def capture(self, roi):
        with self.region.open("r+b", buffering=0) as stream:
            stream.write(REGION.pack(*roi))
        return time.monotonic_ns()
