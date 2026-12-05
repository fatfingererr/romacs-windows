#!/usr/bin/env python3
"""Native commands move point and the window as pinned GNU does.

Pinned GNU pgtk and `romacs-vm-gui --loadup', each in its own isolated
session (private HOME/XDG/TMPDIR, headless labwc, keys typed with wtype
into that compositor only) on the same grid and font, visit one buffer of
long continued lines, short and empty lines and non-ASCII text.  Two phases:
- `scroll-conservatively' 0: far jumps (> window height: M->, M-<, goto-line,
  isearch, split-window goto-line) check centring against pinned GNU;
- `scroll-conservatively' 101: near C-n/C-p/C-v/M-v and split-window C-n
  after C-x 2 check just-visible scrolling against pinned GNU.
A `post-command-hook' records the command, point, window start, and selected
window index, and Romacs's records must match GNU's (or --base's).

usage: native_commands_live.py --binary PATH --output DIR [--base PATH] [--gnu PATH] [--tools DIR] [--timeout S]
"""

import argparse
import json
import os
from pathlib import Path
import sys
import time

import parity_live
from parity_live import C, K, M, T, lisp_string, private_tree, gnu_engine, romacs_engine

COMMANDS = ('next-line', 'previous-line', 'other-window', 'keyboard-quit')


def text():
    """Lines of every kind a vertical motion meets."""
    lines = []
    for i in range(160):
        kind = i % 7
        if kind == 0:
            lines.append(f'{i} ' + ' '.join(f'word{j}' for j in range(60)))
        elif kind == 1:
            lines.append('')
        elif kind == 2:
            lines.append(f'{i} short')
        elif kind == 3:
            lines.append(f'{i} café naïve résumé ' * 3)
        elif kind == 4:
            lines.append(f'{i} ' + 'x' * (115 + i % 10))
        else:
            lines.append(f'{i} an ordinary line of prose, of about the usual length for text')
    return '\n'.join(lines) + '\n'


SCENES = r'''
(defvar nc-log nil)
(defun nc-record ()
  (unless (minibufferp)
    (push (list this-command (point) (window-start) (cl-position (selected-window) (window-list nil 'no (frame-first-window)))) nc-log)))
(add-hook 'post-command-hook #'nc-record)
(defun nc-begin (file conservative)
  (delete-other-windows)
  (find-file file)
  (fundamental-mode)
  (goto-char (point-min))
  (set-window-start nil (point-min))
  (setq scroll-conservatively conservative scroll-margin 0 nc-log nil)
  (redisplay)
  (list (window-body-width) (window-body-height) (count-lines (point-min) (point-max))))
'''

CX = lambda key: C('x') + K(key)
GOTO = lambda line: M('g') + K('g') + T(str(line)) + K('Return')
# Far jumps (> window height) check centring under scroll-conservatively 0:
# M->/M-< in the root window, then goto-line and isearch (down/up) in an
# even-height split window (avoiding GNU's odd-height logical-line overshoot).
# C-n/C-p after M-< stay inside the window, so only point is compared there:
# GNU's C-n at 0 takes line-move-partial's path (near moves that scroll
# differ by design, DESIGN.md slice 2).
SCRIPT_0 = [M('>'), M('<')] + [C('n')] * 10 + [C('p')] * 4 + [CX('2'), CX('o'), GOTO(120), GOTO(40),
            C('s') + T('142 short') + K('Return'), C('r') + T('23 short') + K('Return'), M('>'), M('<')]
# Near scrolling and split-window C-n after C-x 2 check just-visible under scroll-conservatively 101.
SCRIPT_101 = ([C('n')] * 40 + [C('p')] * 12 + [C('v')] * 3 + [M('v')] * 2 + [C('n')] * 6
              + [M('<'), CX('2'), CX('o')] + [C('n')] * 30 + [C('v')] * 2 + [CX('o'), C('n'), CX('o'), CX('o'), C('p')]
              + [C('v')] * 6 + [M('v')] * 8 + [C('p')] * 30)
PHASES = ((0, SCRIPT_0), (101, SCRIPT_101))


def init_source():
    return f''';; -*- lexical-binding: t -*-
(require 'cl-lib)
(setq inhibit-startup-screen t initial-scratch-message nil)
{parity_live.ROMACS_DEFAULTS_OFF}
{SCENES}
(load {lisp_string(str(parity_live.PROBE))} nil t)
(with-temp-file (expand-file-name "alive" parity-probe-dir) (insert (number-to-string (float-time))))
'''


def session(name, binary, args, base, file):
    root, home, env = private_tree(f'native-commands-{name}', base, args.tools)
    engine = (gnu_engine(root, home, env, init_source(), None, args.timeout, args.tools) if binary is None
              else romacs_engine(str(binary.resolve()), root, home, env, init_source(), None, args.timeout, args.tools))
    runs, natives = [], None
    try:
        engine.fit_grid()
        if binary and engine.ask("(if (fboundp 'romacs--native-command) 1 0)") == 1:
            natives = engine.ask("(mapcar (lambda (c) (and (romacs--native-command c) t)) '%s)" % ('(' + ' '.join(COMMANDS) + ')'))
        for conservative, script in PHASES:
            setup = engine.ask(f'(nc-begin {lisp_string(str(file))} {conservative})', timeout=60)
            time.sleep(.3)
            for group in script:
                engine.press(group)
            runs.append({'conservative': conservative, 'setup': setup, 'log': engine.ask('(prog1 (reverse nc-log) (setq nc-log nil))')})
    finally:
        engine.stop()
    return runs, natives


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--binary', '--romacs', dest='romacs', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--base', type=Path, help='a build without the twins, whose own differences are known')
    parser.add_argument('--tools', default=parity_live.TOOLS)
    parser.add_argument('--gnu', default=os.environ.get('ROMACS_GNU_ORACLE'))
    parser.add_argument('--timeout', type=float, default=60)
    args = parser.parse_args()
    parity_live.GNU = args.gnu
    args.output.mkdir(parents=True, exist_ok=True)
    file = args.output / 'nc.txt'
    file.write_text(text())
    base = Path(os.environ.get('TMPDIR', '/tmp'))
    gnu, _ = session('gnu', None, args, base, file)
    romacs, natives = session('romacs', args.romacs, args, base, file)
    olds = session('base', args.base, args, base, file)[0] if args.base else [None] * len(romacs)
    report = {'romacs': str(args.romacs), 'base': args.base and str(args.base), 'natives': dict(zip(COMMANDS, natives or [])), 'runs': []}
    for g, r, b in zip(gnu, romacs, olds):
        differ = [{'key': i, 'gnu': x, 'romacs': y} for i, (x, y) in enumerate(zip(g['log'], r['log'])) if x != y]
        known = bool(differ) and b is not None and b['log'] == r['log']
        report['runs'].append({'conservative': r['conservative'], 'setup': [g['setup'], r['setup']],
                               'commands': [len(g['log']), len(r['log'])], 'differ': differ, 'known': known,
                               'starts': len({entry[2] for entry in r['log']}), 'gnu': g['log'], 'romacs': r['log'],
                               'base': b and b['log']})
    ok = len(report['runs']) == len(PHASES) and all(
        run['setup'][0] == run['setup'][1] and run['commands'][0] == run['commands'][1]
        and (not run['differ'] or run['known']) and run['starts'] > 4
        for run in report['runs'])
    report['status'] = 'PASS' if ok else 'FAIL'
    (args.output / 'report.json').write_text(json.dumps(report, indent=1))
    print(report['status'], json.dumps(report['natives']),
          json.dumps([{k: run[k] for k in ('conservative', 'setup', 'commands', 'starts', 'known')} | {'differ': run['differ'][:5]}
                      for run in report['runs']]))
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    sys.exit(main())
