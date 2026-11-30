"""Run one editor and report its Linux peak RSS in KiB, like time -f %M."""
import resource
import subprocess
import sys


if __name__ == '__main__':
    status = subprocess.call(sys.argv[1:])
    print(f'PERFBENCH_RSS {resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss}')
    sys.exit(status if status >= 0 else 128 - status)
