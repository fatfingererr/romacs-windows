#!/usr/bin/env python3
"""Render a saved agentbench run's tables: the short wins table, for the
top-level README, and the full table (every arm, task and loss), for the
harness README.

usage: readme.py [RUN]   RUN: a results.json or its directory; by default
                         the newest run under OUT
       --wins | --full   one table alone
"""
import argparse
import json
import os
from pathlib import Path

import report


def newest(out):
    runs = sorted(Path(out).expanduser().glob('*/*/results.json'), key=lambda p: p.parent.name)
    if not runs:
        raise SystemExit(f'readme: no runs under {out}')
    return runs[-1]


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('run', nargs='?')
    p.add_argument('--out', default=os.environ.get('ROMACS_AGENTBENCH_OUT', '~/.cache/claude-scratch/agentbench'))
    which = p.add_mutually_exclusive_group()
    which.add_argument('--wins', action='store_true')
    which.add_argument('--full', action='store_true')
    args = p.parse_args(argv)
    path = Path(args.run).expanduser() if args.run else newest(args.out)
    data = json.loads((path / 'results.json' if path.is_dir() else path).read_text())
    if not args.full:
        print('\n'.join(report.header(data)) + '\n\n' + report.wins(data))
    if not args.wins:
        print(report.full(data))


if __name__ == '__main__':
    main()
