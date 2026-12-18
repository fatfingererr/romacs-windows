#!/usr/bin/env python3
"""tools/lib/file_lock.py: an exclusive lock between real processes, held
for a block, released as it exits however it exits, and by the system when
its holder is killed; on Windows, the Win32 layer under it."""
import ctypes
import errno
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

LIB = Path(__file__).resolve().parents[1] / 'lib'
sys.path.insert(0, str(LIB))
import file_lock  # noqa: E402

# Long enough for a cold interpreter to start; a pass never waits for it.
TIMEOUT = 60
# How long a waiter must stay waiting to count as blocked.
BLOCKED = 1
# A process that locks PATH as HOW says and reports on stdout: `start`
# before it asks; `held` with the lock, or `busy`. `hold` keeps it until
# stdin ends, `take` leaves at once, `try` does not wait, `twice` asks again
# without waiting while it holds it, `count` adds one to the number in
# COUNTER N times, each under the lock.  A check that could hang if the
# lock were broken runs in one of these, which the test waits for with a
# timeout.
CHILD = r'''
import sys
sys.path.insert(0, sys.argv[1])
import file_lock
path, how = sys.argv[2], sys.argv[3]
if how == 'count':
    counter, times = sys.argv[4], int(sys.argv[5])
    for _ in range(times):
        with file_lock.exclusive(path):
            with open(counter, 'r+b') as f:
                number = int(f.read())
                f.seek(0)
                f.write(b'%d' % (number + 1))
                f.truncate()
    sys.exit(0)
print('start', flush=True)
try:
    with file_lock.exclusive(path, wait=how != 'try'):
        if how == 'twice':
            with file_lock.exclusive(path, wait=False):
                pass
        print('held', flush=True)
        if how == 'hold':
            sys.stdin.readline()
except file_lock.Busy:
    print('busy', flush=True)
'''


class ExclusiveTest(unittest.TestCase):
    """What a tool sees of the lock, the same on every system."""

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)
        self.path = self.dir / 'tree.lock'

    def child(self, how, *extra):
        """A process that locks the test's file as HOW (CHILD), ended with the test."""
        proc = subprocess.Popen([sys.executable, '-c', CHILD, str(LIB), str(self.path), how, *extra],
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.addCleanup(self.end, proc)
        return proc

    @staticmethod
    def end(proc):
        if proc.poll() is None:
            proc.kill()
        proc.communicate()

    def holder(self):
        """A process holding the lock until its stdin ends."""
        proc = self.child('hold')
        self.assertEqual([proc.stdout.readline(), proc.stdout.readline()], ['start\n', 'held\n'])
        return proc

    def waiter(self):
        """A process waiting for the lock, seen to wait BLOCKED seconds."""
        proc = self.child('take')
        self.assertEqual(proc.stdout.readline(), 'start\n')
        with self.assertRaises(subprocess.TimeoutExpired):
            proc.wait(timeout=BLOCKED)
        return proc

    def report(self, proc):
        """What PROC printed after `start`, once it ended; it must end well."""
        out, _ = proc.communicate(timeout=TIMEOUT)
        self.assertEqual(proc.returncode, 0)
        return out.removeprefix('start\n')

    def test_a_try_is_busy_while_another_process_holds_the_lock(self):
        holder = self.holder()
        self.assertEqual(self.report(self.child('try')), 'busy\n')
        with self.assertRaises(file_lock.Busy) as raised:
            with file_lock.exclusive(self.path, wait=False):
                self.fail('took a held lock')
        self.assertIsInstance(raised.exception, BlockingIOError)
        if os.name == 'nt':
            self.assertEqual(raised.exception.winerror, 33)
        else:
            self.assertEqual(raised.exception.errno, errno.EWOULDBLOCK)
        self.report(holder)
        self.assertEqual(self.report(self.child('try')), 'held\n')

    def test_a_wait_ends_when_the_holder_leaves_its_block(self):
        with file_lock.exclusive(self.path):
            waiter = self.waiter()
        self.assertEqual(self.report(waiter), 'held\n')

    def test_a_killed_holders_lock_passes_to_its_waiter(self):
        holder = self.holder()
        waiter = self.waiter()
        holder.kill()
        holder.wait(timeout=TIMEOUT)
        self.assertEqual(self.report(waiter), 'held\n')

    def test_a_block_that_raises_releases_the_lock_before_the_file_closes(self):
        seen = []
        release = file_lock._release

        def released(stream):
            release(stream)
            seen.append((stream.closed, self.report(self.child('try'))))
        with mock.patch.object(file_lock, '_release', released), self.assertRaises(ValueError):
            with file_lock.exclusive(self.path):
                raise ValueError('the block failed')
        self.assertEqual(seen, [(False, 'held\n')])

    def test_holders_take_turns(self):
        counter = self.dir / 'counter'
        counter.write_bytes(b'0')
        workers = [self.child('count', str(counter), '40') for _ in range(4)]
        for worker in workers:
            self.report(worker)
        self.assertEqual(counter.read_bytes(), b'160')

    def test_one_process_has_one_holder(self):
        self.assertEqual(self.report(self.child('twice')), 'busy\n')

    def test_the_file_is_made_and_keeps_its_bytes(self):
        with file_lock.exclusive(self.path, wait=False):
            pass
        self.assertEqual(self.path.read_bytes(), b'')
        self.path.write_bytes(b'kept')
        with file_lock.exclusive(self.path):
            pass
        self.assertEqual(self.path.read_bytes(), b'kept')


@unittest.skipUnless(os.name == 'nt', 'the Win32 layer')
class WindowsTest(unittest.TestCase):
    """The ctypes declarations and the system's own error codes."""

    def test_overlapped_has_the_layout_of_minwinbase_h(self):
        # Each field's offset, then the size: 64-bit, then 32-bit Windows.
        expected = {8: ([0, 8, 16, 24], 32), 4: ([0, 4, 8, 16], 20)}
        overlapped = file_lock.OVERLAPPED
        self.assertEqual(([overlapped.Internal.offset, overlapped.InternalHigh.offset,
                           overlapped.position.offset, overlapped.hEvent.offset], ctypes.sizeof(overlapped)),
                         expected[ctypes.sizeof(ctypes.c_void_p)])
        position = overlapped.position.offset
        self.assertEqual([overlapped.Offset.offset, overlapped.OffsetHigh.offset, overlapped.Pointer.offset],
                         [position, position + 4, position])

    def test_the_lock_takes_the_range_rusts_file_lock_takes(self):
        # library/std/src/sys/fs/windows.rs: LockFileEx(handle, flags, 0,
        # u32::MAX, u32::MAX, ...) from a zeroed OVERLAPPED's offset 0.
        self.assertEqual(file_lock.RANGE, (0xFFFFFFFF, 0xFFFFFFFF))
        place = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, place)
        path = place / 'kept.lock'
        path.write_bytes(b'0123456789')
        with file_lock.exclusive(path), open(path, 'rb', buffering=0) as other:
            for offset in (0, 9):
                other.seek(offset)
                with self.assertRaises(PermissionError, msg=f'byte {offset} read through another handle'):
                    other.read(1)

    def test_a_failure_other_than_contention_keeps_its_code(self):
        read, write = os.pipe()
        os.close(write)
        with open(read, 'rb', buffering=0) as pipe:
            for wait in (False, True):
                with self.assertRaises(OSError) as raised:
                    file_lock._acquire(pipe, wait)
                self.assertNotIsInstance(raised.exception, file_lock.Busy)
                self.assertEqual(raised.exception.winerror, 1)    # ERROR_INVALID_FUNCTION


if __name__ == '__main__':
    unittest.main()
