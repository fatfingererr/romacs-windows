#!/usr/bin/env python3
"""Bundled package autoloads in a native --loadup session, in a private compositor.

The session launches with no font override, visiting an Emacs Lisp file.  A
private init.el records, when init runs, whether `gnosis-dashboard' is
still an unloaded autoload and the interactive session's runtime-dependent
settings.  The default face must
render at a readable size.  Real keys then run M-x romacs-live-elisp-state,
which records the file's buffer as visited and after an explicit
`font-lock-ensure', and M-x gnosis-dashboard, which must load the package
and show its buffer.  The echo area after each command
is recorded.  labwc, wlr-randr, wtype and grim come from PATH (the gate's
headless tools).
"""
import argparse
import hashlib
import json
import re
from pathlib import Path
import subprocess
import time

import fileio_live as fio
import find_file_live as ff
import live_oracle as live

INIT = live.WRITE_WHOLE + '''(live-write-whole
 (prin1-to-string
  (mapcar (lambda (name)
            (list name (autoloadp (symbol-function name)) (commandp name) (featurep name)))
          '(gnosis-dashboard)))
 {state})
(live-write-whole
 (prin1-to-string
  (list global-font-lock-mode (expand-file-name abbrev-file-name)
        auto-save-list-file-prefix user-emacs-directory))
 {session})
(defun romacs-live-elisp-state ()
  "Record the visited Lisp file's buffer, then fontify it explicitly."
  (interactive)
  (with-current-buffer (get-file-buffer {sample})
    (let ((faces (lambda ()
                   (let ((pos (point-min)) seen)
                     (while (setq pos (next-single-property-change pos 'face))
                       (let ((face (get-text-property pos 'face)))
                         (unless (member face seen) (push face seen))))
                     (nreverse seen)))))
      (let ((visited (funcall faces)))
        (font-lock-ensure)
        (live-write-whole
         (prin1-to-string
          (list major-mode font-lock-mode
                (and (memq 'jit-lock-function fontification-functions) t)
                visited (funcall faces)))
         {elisp})))))
'''


SAMPLE = ''';;; sample.el --- A visited Lisp file  -*- lexical-binding: t -*-
;; A comment line.
(defun sample-greet (name)
  "Greet NAME."
  (message "Hello, %s" name))
'''


def scene_rows(text, role):
    """Rows of the last submitted scene's glyphs in ROLE (Text or ModeLine)."""
    scene = fio.last_scene(text)
    by_y = {}
    for glyph in (scene or {}).get('glyphs', []):
        if glyph['role'] == role:
            by_y.setdefault(glyph['y'], []).append((glyph['x'], glyph['char']))
    return [''.join(c for _, c in sorted(row)) for _, row in sorted(by_y.items())]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', required=True)
    parser.add_argument('--output', required=True)
    parser.add_argument('--timeout', type=float, default=120)
    args = parser.parse_args()
    binary = Path(args.binary).resolve()
    output = Path(args.output).resolve()
    output.mkdir(parents=True, exist_ok=True)
    report = {'binary': str(binary), 'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
              'status': 'FAIL', 'captures': [], 'checks': []}
    paths = {}

    def prepare(s):
        paths.update(state=s.work / 'init-state.el', session=s.work / 'session-state.el', elisp=s.work / 'elisp-state.el',
                     sample=s.work / 'sample.el')
        paths['sample'].write_text(SAMPLE)
        (s.home / 'config/romacs/init.el').write_text(INIT.format(**{name: json.dumps(str(path)) for name, path in paths.items()}))

    with live.session(binary, output, prefix='autoloads-live-', args=('--loadup', '--trace-scene', 'sample.el'), prepare=prepare, report=report) as live_session:
        process, env, log_path, root, work, home = (live_session.process, live_session.env, live_session.log, live_session.root,
                                                    live_session.work, live_session.home)
        state, session, elisp, sample = paths['state'], paths['session'], paths['elisp'], paths['sample']
        # Only the private compositor: no X display, no launch font.
        assert not any(key in env for key in ('DISPLAY', 'ROMACS_GUI_FONT', 'ROMACS_GUI_FONT_SIZE')), env
        report['display'] = {'WAYLAND_DISPLAY': env['WAYLAND_DISPLAY'], 'socket_in_private_root':
                             (root / env['WAYLAND_DISPLAY']).is_socket()}

        def rows():
            return ff.current_rows(log_path.read_text(errors='replace'))

        def keys(*parts):
            subprocess.run(['wtype', '-d', '40', *parts], env=env, check=True, timeout=20)
            time.sleep(.15)

        def mode_lines():
            # Each pane's header on a window system (VM2-PANE-HEADER);
            # a GNU band where a window has one.
            text = log_path.read_text(errors='replace')
            return scene_rows(text, 'TabLine') + scene_rows(text, 'ModeLine')

        def shown(buffer, text):
            """BUFFER names a window's mode line and TEXT is in a window."""
            fio.wait(lambda: any(buffer in row for row in mode_lines()) and any(text in row for row in rows()),
                     args.timeout, f'{buffer} showing {text}', process)

        def run(command, buffer, text):
            keys('-M', 'alt', 'x', '-m', 'alt')
            fio.wait(lambda: ff.prompt_shown(rows(), 'M-x '), args.timeout, 'M-x prompt', process)
            keys(command, '-k', 'Return')
            try:
                shown(buffer, text)
            finally:
                time.sleep(1)
                report['captures'].append({'name': command, 'rows': rows(), 'mode_lines': mode_lines()})
                fio.shot(output / f'{command}.png', env, report)
            echo = scene_rows(log_path.read_text(errors='replace'), 'Text')[-1:]
            report['checks'].append({'command': command, 'shown': buffer, 'echo': echo})

        fio.wait(state.exists, args.timeout, 'init.el after --loadup', process)
        at_init = state.read_text()
        report['checks'].append({'init_state': at_init})
        expected = '((gnosis-dashboard t t nil))'
        if at_init != expected:
            raise AssertionError(f'at init: {at_init}, expected {expected}')
        fio.wait(session.exists, args.timeout, 'session state after init', process)
        at_init = session.read_text()
        report['checks'].append({'session_state': at_init})
        config_dir = f'{home}/config/romacs/'
        expected = f'(t "{config_dir}abbrev_defs" "{config_dir}auto-save-list/.saves-" "{config_dir}")'
        if at_init != expected:
            raise AssertionError(f'session at init: {at_init}, expected {expected}')
        fio.wait(rows, args.timeout, 'first frame', process)
        fio.shot(output / 'started.png', env, report)
        report['captures'].append({'name': 'started', 'rows': rows()})
        # The launch font: no override, so the frame's own default.
        # A size in points is a fractional number of pixels (14 points: 18.67).
        font = re.findall(r'^romacs: font family=(.*) pixels=([\d.]+)$', log_path.read_text(errors='replace'), re.M)
        report['checks'].append({'default_font': font})
        if not font or float(font[-1][1]) < 10:
            raise AssertionError(f'default face font {font}: not a readable size')
        run('romacs-live-elisp-state', 'sample.el', '(defun sample-greet')
        fio.wait(elisp.exists, args.timeout, 'Lisp buffer state', process)
        fontified = elisp.read_text()
        report['checks'].append({'elisp_state': fontified})
        if not fontified.startswith('(emacs-lisp-mode t t ') or 'font-lock-keyword-face' not in fontified:
            raise AssertionError(f'Lisp buffer: {fontified}')
        run('gnosis-dashboard', '*Gnosis Dashboard*', 'Gnosis Dashboard')
        report['status'] = 'PASS'
    print(report['status'])
    return 0 if report['status'] == 'PASS' else 1


if __name__ == '__main__':
    raise SystemExit(main())
