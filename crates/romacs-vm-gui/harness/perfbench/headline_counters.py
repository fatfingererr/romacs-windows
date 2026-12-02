"""Paired GUI counters and the CPU-based settle rule for headline streams."""
from collections import deque
from contextlib import contextmanager, ExitStack, suppress
import ctypes
import fcntl
import os
from pathlib import Path
import platform
import signal
from statistics import median
import struct
import time
from typing import NamedTuple

SETTLE_WINDOW = .5
SETTLE_WINDOWS = 4
SETTLE_TIMEOUT = 30
ARM_SETTLE_MIN = 6
IDLE_SECONDS = 2
MAX_IDLE_SHARE = .25

# Linux perf_event.h. Read each event's fd separately so exited threads can
# return their own counts even when a group read fails in perf stat.
PERF_EVENT_OPEN = {'x86_64': 298, 'aarch64': 241}
PERF_ATTR = struct.Struct('=IIQQQQQIIQ')
PERF_VALUE = struct.Struct('=QQQ')
PERF_USER_THREADS = (1 << 1) | (1 << 5) | (1 << 6) | (1 << 35)
PERF_ENABLE, PERF_DISABLE, PERF_GROUP = 0x2400, 0x2401, 1
TASK_CLOCK = (1, 1)
INSTRUCTIONS = (0, 1)


class Window(NamedTuple):
    elapsed: float
    task_clock: float
    instructions: int


def cpu_ticks(path):
    command, _, fields = path.read_text().rpartition(')')
    return command.partition('(')[2], sum(map(int, fields.split()[11:13]))


def cpu_seconds(pid):
    """Group CPU includes threads that have exited, less live software GL."""
    root = Path(f'/proc/{pid}')
    _, total = cpu_ticks(root / 'stat')
    for task in (root / 'task').iterdir():
        try:
            command, ticks = cpu_ticks(task / 'stat')
        except FileNotFoundError:
            continue
        if command.startswith('llvmpipe'):
            total -= ticks
    return total / os.sysconf('SC_CLK_TCK')


def settle(cpu, idle=None, *, minimum=0, timeout=SETTLE_TIMEOUT):
    """Wait for four half-second CPU samples in the same idle band.

    With IDLE given, the samples must be at or below that rate's upper
    bound. Otherwise they must cluster around their own median.
    """
    began = previous = time.monotonic()
    deadline, consumed = began + timeout, cpu()
    rates = deque(maxlen=SETTLE_WINDOWS)
    while (remaining := deadline - time.monotonic()) >= SETTLE_WINDOW:
        time.sleep(SETTLE_WINDOW)
        now, current = time.monotonic(), cpu()
        if now > deadline:
            break
        rates.append((current - consumed) / (now - previous))
        previous, consumed = now, current
        if len(rates) == SETTLE_WINDOWS and now - began >= minimum:
            middle = median(rates)
            target = middle if idle is None else idle
            margin = max(.06, target * .30)
            if max(rates) <= target + margin and (idle is not None or min(rates) >= target - margin):
                return middle
    raise TimeoutError(f'chat did not settle within {timeout:g}s (CPU rates {list(rates)})')


def open_event(event, tid, leader, system_call, syscall):
    event_type, config = event
    flags = PERF_USER_THREADS | int(leader == -1)  # Only the group leader starts disabled.
    # Read value plus enabled and running times. Inherit only editor threads.
    attr = PERF_ATTR.pack(event_type, PERF_ATTR.size, config, 0, 0, 3, flags, 0, 0, 0)
    fd = system_call(syscall, attr, tid, -1, leader, 8)  # Any CPU, close on exec.
    if fd < 0:
        error = ctypes.get_errno()
        raise OSError(error, f'perf event {event} on thread {tid}: {os.strerror(error)}')
    return fd


def open_pairs(pid, stack):
    syscall = PERF_EVENT_OPEN.get(platform.machine())
    if syscall is None:
        raise RuntimeError(f'paired perf counters are unavailable on {platform.machine()}')
    system_call = ctypes.CDLL(None, use_errno=True).syscall
    system_call.restype = ctypes.c_long
    pairs = {}
    for task in Path(f'/proc/{pid}/task').iterdir():
        if (task / 'comm').read_text().startswith('llvmpipe'):
            continue
        tid = int(task.name)
        clock = open_event(TASK_CLOCK, tid, -1, system_call, syscall)
        stack.callback(os.close, clock)
        instructions = open_event(INSTRUCTIONS, tid, clock, system_call, syscall)
        stack.callback(os.close, instructions)
        pairs[tid] = (clock, instructions)
    return pairs


def read_event(fd):
    data = os.read(fd, PERF_VALUE.size)
    if len(data) != PERF_VALUE.size:
        raise RuntimeError('perf returned an incomplete event reading')
    return PERF_VALUE.unpack(data)


def read_window(pairs, pid, elapsed, *, allow_idle=False):
    task_clock = instructions = 0
    for tid, pair in pairs.items():
        clock, cpu_enabled, cpu_running = read_event(pair[0])
        ops, ops_enabled, ops_running = read_event(pair[1])
        if not cpu_enabled == cpu_running == ops_enabled == ops_running:
            raise RuntimeError(f'perf did not fully schedule the paired counters on thread {tid}')
        task_clock += clock
        instructions += ops
    # Romacs runs Lisp on its evaluator thread. The process leader can sleep.
    if pid not in pairs or (not allow_idle and not (task_clock and instructions)):
        raise RuntimeError('perf did not count the live editor process')
    return Window(elapsed, task_clock / 1e9, instructions)


@contextmanager
def stopped(pid):
    """Keep the private GUI's thread list stable only while perf opens events."""
    os.kill(pid, signal.SIGSTOP)
    try:
        deadline = time.monotonic() + 5
        while not os.waitid(os.P_PID, pid, os.WSTOPPED | os.WNOHANG):
            if time.monotonic() >= deadline:
                raise TimeoutError('editor did not stop for perf attachment')
            time.sleep(.005)
        yield
    finally:
        with suppress(ProcessLookupError):
            os.kill(pid, signal.SIGCONT)


def counted(pid, action, *, allow_idle=False):
    """Enable and disable both events as one group before and after ACTION."""
    with ExitStack() as stack:
        with stopped(pid):
            pairs = open_pairs(pid, stack)
        # Allow main-loop ticks to resume before starting either counter.
        time.sleep(.05)
        for clock, _ in pairs.values():
            fcntl.ioctl(clock, PERF_ENABLE, PERF_GROUP)
        started = time.monotonic()
        action()
        elapsed = time.monotonic() - started
        for clock, _ in pairs.values():
            fcntl.ioctl(clock, PERF_DISABLE, PERF_GROUP)
        return read_window(pairs, pid, elapsed, allow_idle=allow_idle)


def cost(work, idle, chunks, *, net=False):
    """Keep gross counts and qualify each idle-corrected metric before reporting it."""
    scale = work.elapsed / idle.elapsed
    idle_cpu, idle_ops = idle.task_clock * scale, idle.instructions * scale
    net_cpu = (work.task_clock - idle_cpu) / chunks
    net_ops = (work.instructions - idle_ops) / chunks
    figures = {'wall': work.task_clock / chunks, 'instructions': work.instructions / chunks,
               'counted_seconds': work.elapsed, 'process_task_clock': work.task_clock,
               'process_instructions': work.instructions,
               'armed_idle': idle._asdict(), 'idle_task_clock': idle_cpu, 'idle_instructions': idle_ops,
               'estimated_net_task_clock': net_cpu, 'estimated_net_instructions': net_ops}
    if net:
        for metric, gross, idle_count, value in (('wall', work.task_clock, idle_cpu, net_cpu),
                                                  ('instructions', work.instructions, idle_ops, net_ops)):
            if value <= 0 or idle_count > gross * MAX_IDLE_SHARE:
                figures.setdefault('unresolved', {})[metric] = idle_count / gross
                figures[metric] = None
            else:
                figures[metric] = value
    return figures
