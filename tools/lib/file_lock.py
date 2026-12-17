"""A file's exclusive lock between processes, for the tools here.

`with exclusive(PATH):` holds PATH's lock for the block, waiting while
another process holds it; `exclusive(PATH, wait=False)` raises `Busy` then
instead.  The file is made when missing and never truncated, deleted or
replaced, so every process locks the same one.  The lock is released as the
block exits, by an exception too, and by the system when the process ends
first, however it ends.  Each `exclusive` opens the file anew, so a second
one of PATH in a process that holds it is Busy, or waits for ever, on every
system.

POSIX systems take flock(2), advisory: the file's bytes stay open to all.
Windows takes LockFileEx, exclusive, over the range Rust's
`std::fs::File::lock` takes there, and so Romacs's own store locks
(crates/romacs-vm/src/host/store_windows.rs): from offset 0, 2**64 - 1
bytes.  A tool and a Romacs process that lock one file exclude each other.
Where Windows differs:

- The lock is mandatory: while it is held no other handle reads or writes
  the file's bytes.  Lock a file kept for locking, as every caller here does.
- Truncating through another handle is not fenced off, hence no truncation.
- Ctrl-C does not end a wait: its KeyboardInterrupt comes once the lock is
  taken, and closing the file lets the lock go.  Ctrl-Break ends the
  process.  The handle is synchronous; nothing else wakes the call.
- The system releases an ended process's lock as it closes the process's
  handles, which Windows's documentation allows to take a moment.
"""
from contextlib import contextmanager
import os


class Busy(BlockingIOError):
    """The lock is held, through another open file, and the caller would not
    wait.  Its errno is the system's: EWOULDBLOCK from flock(2); on Windows,
    EACCES, which Python makes of its `winerror` ERROR_LOCK_VIOLATION (33)."""


@contextmanager
def exclusive(path, *, wait=True):
    """Hold PATH's exclusive lock for the block, opening PATH for appending
    (made if missing, never truncated): waiting for another holder, or
    raising `Busy` when WAIT is false.  Released explicitly as the block
    exits, then the file is closed."""
    with open(path, 'ab', buffering=0) as stream:
        _acquire(stream, wait)
        try:
            yield
        finally:
            _release(stream)


if os.name == 'nt':
    import ctypes
    from ctypes import wintypes
    import msvcrt

    class _Offset(ctypes.Structure):
        _fields_ = (('Offset', wintypes.DWORD), ('OffsetHigh', wintypes.DWORD))

    class _OffsetOrPointer(ctypes.Union):
        _anonymous_ = ('offset',)
        _fields_ = (('offset', _Offset), ('Pointer', ctypes.c_void_p))

    class OVERLAPPED(ctypes.Structure):
        """minwinbase.h's OVERLAPPED: ULONG_PTR is pointer-sized, as size_t."""
        _anonymous_ = ('position',)
        _fields_ = (('Internal', ctypes.c_size_t), ('InternalHigh', ctypes.c_size_t),
                    ('position', _OffsetOrPointer), ('hEvent', wintypes.HANDLE))

    LOCKFILE_FAIL_IMMEDIATELY = 0x1
    LOCKFILE_EXCLUSIVE_LOCK = 0x2
    ERROR_LOCK_VIOLATION = 33
    # The low and high halves of the range's length; it starts at 0, the
    # OVERLAPPED's offset.
    RANGE = (0xFFFFFFFF, 0xFFFFFFFF)

    _kernel32 = ctypes.WinDLL('kernel32', use_last_error=True)
    _LockFileEx = _kernel32.LockFileEx
    _LockFileEx.argtypes = (wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD,
                            wintypes.DWORD, ctypes.POINTER(OVERLAPPED))
    _LockFileEx.restype = wintypes.BOOL
    _UnlockFileEx = _kernel32.UnlockFileEx
    _UnlockFileEx.argtypes = (wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD, wintypes.DWORD,
                              ctypes.POINTER(OVERLAPPED))
    _UnlockFileEx.restype = wintypes.BOOL

    def _handle(stream):
        """STREAM's Windows handle: the C runtime's, closed with STREAM."""
        return msvcrt.get_osfhandle(stream.fileno())

    def _acquire(stream, wait):
        """Lock RANGE of STREAM's file exclusively, waiting unless WAIT is
        false.  STREAM's handle is synchronous (`open`), so the call returns
        only with the lock or an error and the OVERLAPPED is not kept."""
        flags = LOCKFILE_EXCLUSIVE_LOCK | (0 if wait else LOCKFILE_FAIL_IMMEDIATELY)
        if not _LockFileEx(_handle(stream), flags, 0, *RANGE, ctypes.byref(OVERLAPPED())):
            code = ctypes.get_last_error()
            if code == ERROR_LOCK_VIOLATION and not wait:
                raise Busy(None, ctypes.FormatError(code).strip(), None, code)
            raise ctypes.WinError(code)

    def _release(stream):
        """Unlock RANGE of STREAM's file, which this handle locked."""
        if not _UnlockFileEx(_handle(stream), 0, *RANGE, ctypes.byref(OVERLAPPED())):
            raise ctypes.WinError(ctypes.get_last_error())
else:
    import fcntl

    def _acquire(stream, wait):
        """flock(2) STREAM's file exclusively, waiting unless WAIT is false."""
        try:
            fcntl.flock(stream, fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        except BlockingIOError as error:
            raise Busy(error.errno, error.strerror) from error

    def _release(stream):
        """Unlock STREAM's file."""
        fcntl.flock(stream, fcntl.LOCK_UN)
