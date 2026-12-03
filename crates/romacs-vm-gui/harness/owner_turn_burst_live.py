#!/usr/bin/env python3
"""Compare type-ahead during a synchronous child with the beta host's type-ahead."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile

import perkey_live as pk


BURST_PREFIX = ['-M', 'ctrl', 'u', '-m', 'ctrl', '4x',
                '-M', 'ctrl', 'kkyxf', '-m', 'ctrl']
BURST_TAIL = ['-k', 'Return', 'done']


def setup(directory):
    marker, state = (json.dumps(str(directory / name)) for name in ('started', 'state.el'))
    return f'''(progn
      (switch-to-buffer (get-buffer-create "owner-burst"))
      (insert "killed\\nretained\\n") (goto-char (point-min)) (setq kill-ring nil)
      (global-set-key [f7]
        (lambda () (interactive)
          (with-temp-file {marker} (insert "started"))
          (call-process "sleep" nil nil nil "1")))
      (global-set-key [f8]
        (lambda () (interactive)
          (let ((events (reverse (append (recent-keys) nil))) suffix)
            (while (and events (not (eq (car events) 'f7)))
              (push (pop events) suffix))
            (let ((state (list (buffer-string) kill-ring suffix buffer-file-name
                               (with-current-buffer "owner-burst" (buffer-string)))))
              (with-temp-file {state} (prin1 state (current-buffer))))))))'''


def command_rows(session):
    return [row for row in pk.records(session.stdout) if row.get('native_command')]


def exercise(session, directory, file, burst):
    marker, state = (directory / name for name in ('started', 'state.el'))
    marker.unlink(missing_ok=True)
    state.unlink(missing_ok=True)
    before = len(command_rows(session))
    session.type(['-k', 'F7'])
    session.wait(marker.exists, 5, 'the waiting command reached its child')
    try:
        if burst:
            session.type(BURST_PREFIX + [str(file)] + BURST_TAIL)
        else:
            session.wait(lambda: len(command_rows(session)) > before, 5, 'the idle child returned')
        session.type(['-k', 'F8'])
        session.wait(state.exists, 5, 'the burst state')
        return {'state': state.read_text(), 'error': None}
    except pk.Invalid as failure:
        return {'state': None, 'error': str(failure)}


def sample(session, directory, file):
    idle_count, idle_seconds, idle = session.counted(lambda: exercise(session, directory, file, False))
    burst_count, burst_seconds, burst = session.counted(lambda: exercise(session, directory, file, True))
    key_count = 1 + 2 + 5 + len(str(file)) + 1 + len('done')
    complete = idle['error'] is None and burst['error'] is None
    delta = (burst_count - idle_count) / key_count if complete and None not in (burst_count, idle_count) else None
    return {'idle': idle, 'burst': burst, 'idle_instructions': idle_count, 'burst_instructions': burst_count,
            'key_count': key_count, 'added_instructions_per_key': delta,
            'idle_seconds': idle_seconds, 'burst_seconds': burst_seconds}


def run(binary, arm, args, directory, file):
    target = args.output / arm
    target.mkdir()
    flags = pk.arguments(['--binary', str(binary), '--output', str(target), '--tools', args.tools,
                          '--settle', '2', '--lines', '20', '--setup', setup(directory)])
    with tempfile.TemporaryDirectory(prefix='s1burst-') as name:
        session = pk.Session(flags, Path(name), latency=False)
        try:
            session.start()
            result = sample(session, directory, file)
            for receipt in session.root.glob('perf-*.txt'):
                shutil.copyfile(receipt, target / receipt.name)
            return result
        finally:
            session.stop()
            for receipt in (session.stdout, session.stderr):
                shutil.copyfile(receipt, target / receipt.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', required=True, type=Path)
    parser.add_argument('--binary', required=True, type=Path)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--tools', required=True)
    args = parser.parse_args()
    args.output.mkdir()
    with tempfile.TemporaryDirectory(prefix='s1-burst-f-') as name:
        directory = Path(name)
        file = directory / 'visited.txt'
        file.write_text('file body\n')
        arms = {arm: run(binary, arm, args, directory, file)
                for arm, binary in [('base', args.base), ('candidate', args.binary)]}
    (args.output / 'report.json').write_text(json.dumps(arms, indent=2) + '\n')
    expected, actual = (arms[arm]['burst'] for arm in ('base', 'candidate'))
    assert expected['error'] is None, expected
    assert 'donefile body\n' in expected['state'], expected
    assert actual == expected, arms


if __name__ == '__main__':
    main()
