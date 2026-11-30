#!/usr/bin/env python3
"""Raw PTY cat and an out-of-band reset of the terminal's insertion line."""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tty

# A reset between trials does not generate a terminal key or a cat byte.
RESET = b"\x1b[?12l\x1b[2 q\x1b]12;#ff00ff\x1b\\\x1b[1;1H\x1b[2K\x1b[5G"


def main():
    root = Path(os.environ["KEYPATH_ROOT"])
    os.chdir(root)
    tty.setraw(sys.stdin.fileno())
    with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as control:
        control.bind("pty-control")
        control.settimeout(.2)
        os.write(sys.stdout.fileno(), RESET)
        (root / "pty-ready").write_text(str(os.getpid()))
        child = subprocess.Popen([os.environ["KEYPATH_CAT"]])
        try:
            while child.poll() is None:
                try:
                    if control.recv(1) == b"r":
                        os.write(sys.stdout.fileno(), RESET)
                except TimeoutError:
                    pass
        finally:
            if child.poll() is None:
                child.terminate()
            child.wait()


if __name__ == "__main__":
    main()
