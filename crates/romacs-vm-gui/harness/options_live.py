#!/usr/bin/env python3
"""No route that once saved settings writes a file, in a real session.

A server session in a private headless labwc, HOME, XDG and TMPDIR
(parity_live.py), driven by real keys through wtype and read over MCP.  It
runs each route GNU saves settings from: `package-install' from a local
archive, `load-theme' answering its two questions, `customize-save-variable',
`customize-save-customized', a saved face, the `!' answer to unsafe local
variables, `disable-command', `enable-command', and the `y' answer to a
disabled command.  A custom.el planted beside the init signals an error and
leaves a mark if anything loads it: nothing may.  After each step the init's
and custom.el's SHA-256 must be what they were, and at the end the session holds every value: the live image
keeps settings, and the init its owner writes reproduces them.

  existing  an init the user wrote: it stays byte-identical.
  absent    no init yet: it stays absent, and custom.el unread.
  quick     -Q: nothing is written, and no ~/.emacs appears.
  named     an init that sets `custom-file' to a file that would signal: it
            is never read.
  agent     the option tools over MCP: search, describe, set and save, a value
            that does not fit refused, no file written, and set and save
            gone with `romacs-mcp-full-access' off.

ROMACS_HARNESS_WLR_ENV puts the private compositor on the real GPU.

usage: options_live.py --romacs BIN --output DIR [--workflow NAME]... [--tools DIR]
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import traceback

import parity_live
from romacs_mcp_client import RomacsMcp
from server_live import Server, lisp, until

INIT = ''';; -*- lexical-binding: t -*-
;; Written by hand.  Nothing may change this file.
(setq inhibit-startup-screen t initial-scratch-message nil)
'''
PACKAGE = ''';;; optest-pkg.el --- A package for the journey -*- lexical-binding: t -*-
;; Version: 0.1
;; Package-Requires: ((emacs "24.1"))
;;; Commentary:
;; Nothing.
;;; Code:
(provide 'optest-pkg)
;;; optest-pkg.el ends here
'''
THEME = ''';; -*- lexical-binding: t -*-
(deftheme optest "A theme the session has not seen.")
(custom-theme-set-variables 'optest '(optest-theme-mark t))
(provide-theme 'optest)
'''
LOCALS = '''-*- optest-unsafe-local: 42 -*-
A file with a local variable nothing has declared safe.
'''


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest() if path.exists() else 'absent'


class Journey:
    def __init__(self, args, base, name, init=INIT):
        self.server = Server(args, base, name)
        self.init = self.server.home / '.config/romacs/init.el'
        self.custom = self.server.home / '.config/romacs/custom.el'
        self.custom_loaded = self.server.root / 'work/custom-loaded'
        self.custom.write_text(f'(write-region "" nil {lisp(self.custom_loaded)})\n'
                               '(error "custom.el must not be loaded")\n')
        if init is None:
            self.init.unlink()
        else:
            self.init.write_text(init)
        self.before = sha(self.init)
        self.custom_before = sha(self.custom)
        self.steps = []
        self.archive = self.server.root / 'archive'
        self.archive.mkdir()
        (self.archive / 'optest-pkg-0.1.el').write_text(PACKAGE)
        (self.archive / 'archive-contents').write_text(
            '(1 (optest-pkg . [(0 1) ((emacs (24 1))) "A package for the journey" single nil]))\n')
        (self.server.home / '.config/romacs/optest-theme.el').write_text(THEME)
        self.locals = self.server.file('locals.txt', LOCALS)
        self.mcp = None

    def start(self):
        s = self.server
        s.client('-n')
        s.pid = int(s.eval('(emacs-pid)'))
        self.mcp = RomacsMcp.for_server(s, agent_tools=True)
        s.keyboard_ready()
        time.sleep(1)  # keyboard_ready's last C-g must not quit the next eval
        self.mcp.call('romacs_wait_idle')

    def stop(self):
        s = self.server
        pid = s.pid
        self.mcp.close()
        self.mcp = None
        s.client('--stop=none', check=False)
        until(lambda: not Path(f'/proc/{pid}').exists(), 15, 'server stopped')
        s.pid = None

    def eval(self, code):
        return self.mcp.call('romacs_eval', code=code)

    def keys(self, *groups):
        for group in groups:
            self.server.keys(*group)
            time.sleep(.15)

    def command(self, name):
        """M-x NAME RET, as typed."""
        self.keys(('-M', 'alt', '-k', 'x', '-m', 'alt'))
        self.prompt('M-x', name)

    def text(self, text):
        self.keys((text,), ('-k', 'Return'))

    def prompt(self, shown, text):
        self.wait_prompt(shown)
        self.text(text)

    def replace_value(self, shown, text):
        """At PROMPT showing the current value, clear it and enter TEXT."""
        self.wait_prompt(shown)
        self.keys(('-M', 'ctrl', '-k', 'a', '-k', 'k', '-m', 'ctrl'))
        self.text(text)

    def rows(self):
        observed = self.mcp.call('romacs_observe')
        return json.dumps(observed, ensure_ascii=False)

    def until(self, predicate, seconds, what):
        """Wait for PREDICATE; on a timeout, say what the session shows."""
        try:
            until(predicate, seconds, what)
        except RuntimeError as error:
            observed = self.mcp.call('romacs_observe')
            shown = {key: observed.get(key) for key in ('selectedBuffer', 'layers', 'minibuffer', 'echo')}
            messages = observed.get('messages', {}).get('lines', [])[-6:]
            raise RuntimeError(f'{error}; on screen: {json.dumps(shown, ensure_ascii=False)[:900]}; '
                               f'messages: {messages}') from None

    def wait_prompt(self, shown):
        self.until(lambda: shown in self.rows(), 20, f'prompt {shown}')

    def check(self, step):
        now, custom = sha(self.init), sha(self.custom)
        self.steps.append({'step': step, 'init_unchanged': now == self.before,
                           'custom_unchanged': custom == self.custom_before, 'init': now})
        if now != self.before or custom != self.custom_before:
            raise RuntimeError(f'{step} wrote the init or custom.el')

    def idle(self):
        self.mcp.call('romacs_wait_idle')

    def package(self):
        self.eval(f'(setq package-archives (list (cons "local" {lisp(str(self.archive) + "/")})) '
                  'package-check-signature nil package-native-compile nil)')
        self.command('package-refresh-contents')
        self.until(lambda: self.eval("(and (require 'package) (assq 'optest-pkg package-archive-contents) t)") == 't',
              30, 'the archive read')
        self.command('package-install')
        self.prompt('Install package', 'optest-pkg')
        self.until(lambda: self.eval("(and (memq 'optest-pkg package-selected-packages) t)") == 't', 60, 'package selected')
        self.check('package-install')

    def theme(self):
        self.command('load-theme')
        self.prompt('Load custom theme', 'optest')
        self.wait_prompt('Really load?')
        self.keys(('y',))
        self.wait_prompt('Treat this theme as safe')
        self.keys(('y',))
        self.until(lambda: self.eval('(and (stringp (car custom-safe-themes)) t)') == 't', 20, 'theme hash kept')
        self.check('load-theme safe answer')

    def options(self):
        self.command('customize-save-variable')
        self.prompt('Set variable', 'kill-ring-max')
        self.replace_value('value for kill-ring-max', '123')
        self.until(lambda: self.eval('(eql kill-ring-max 123)') == 't', 20, 'saved option')
        self.check('customize-save-variable')
        self.command('customize-set-variable')
        self.prompt('Set variable', 'mark-ring-max')
        self.replace_value('value for mark-ring-max', '33')
        self.until(lambda: self.eval('(eql mark-ring-max 33)') == 't', 20, 'set option')
        self.command('customize-save-customized')
        self.idle()
        self.check('customize-save-customized')

    def face(self):
        self.eval("""(progn (defface optest-face '((t :weight normal)) "A face." :group 'emacs)
                       (custom-push-theme 'theme-face 'optest-face 'user 'set '((t :weight bold)))
                       (face-spec-set 'optest-face '((t :weight bold)) 'saved-face)
                       (custom-save-all) t)""")
        self.check('saved face')

    def local_variables(self):
        self.keys(('-M', 'ctrl', '-k', 'x', '-k', 'f', '-m', 'ctrl'))
        self.prompt('Find file', str(self.locals))
        self.wait_prompt('Please type')
        self.keys(('!',))
        self.until(lambda: self.eval("(and (assq 'optest-unsafe-local safe-local-variable-values) t)") == 't',
              20, 'local variable marked safe')
        self.check('safe local variable')

    def commands(self):
        self.command('disable-command')
        self.prompt('Disable command', 'forward-word')
        self.until(lambda: self.eval("(get 'forward-word 'disabled)") == 't', 20, 'command disabled')
        self.check('disable-command')
        self.command('enable-command')
        self.prompt('Enable command', 'narrow-to-region')
        self.until(lambda: self.eval("(get 'narrow-to-region 'disabled)") == 'nil', 20, 'command enabled')
        self.check('enable-command')
        self.command('downcase-region')
        self.wait_prompt('Use this command')
        self.keys(('y',))
        self.until(lambda: self.eval("(get 'downcase-region 'disabled)") == 'nil', 20, 'answered y')
        self.check('disabled command, y')

    def everything(self):
        self.package()
        self.theme()
        self.options()
        self.face()
        self.local_variables()
        self.commands()

    def held(self):
        return {
            'kill-ring-max': self.eval('(eql kill-ring-max 123)') == 't',
            'mark-ring-max': self.eval('(eql mark-ring-max 33)') == 't',
            'package-selected-packages':
                self.eval("(progn (require 'package) (and (memq 'optest-pkg package-selected-packages) t))") == 't',
            'custom-safe-themes': self.eval('(and (stringp (car custom-safe-themes)) t)') == 't',
            'safe-local-variable-values':
                self.eval("(and (assq 'optest-unsafe-local safe-local-variable-values) t)") == 't',
            'saved-face': self.eval("(and (get 'optest-face 'saved-face) t)") == 't',
            'disabled': self.eval("(get 'forward-word 'disabled)") == 't',
            'enabled': self.eval("(get 'narrow-to-region 'disabled)") == 'nil',
            'answered-y': self.eval("(get 'downcase-region 'disabled)") == 'nil',
        }

    def close(self):
        if self.mcp:
            self.mcp.close()
        self.server.close()


def whole_journey(args, base, name, init):
    j = Journey(args, base, name, init)
    try:
        j.start()
        j.everything()
        held = j.held()
        libraries = j.eval("(list (featurep 'cus-edit) (featurep 'wid-edit))")
        loaded = j.custom_loaded.exists()
        return {'steps': j.steps, 'held': held, 'init': j.before, 'cus_edit_wid_edit': libraries,
                'custom_loaded': loaded,
                'ok': (all(held.values()) and not loaded
                       and all(s['init_unchanged'] and s['custom_unchanged'] for s in j.steps))}
    finally:
        j.close()


def existing(args, base):
    return whole_journey(args, base, 'ex', INIT)


def absent(args, base):
    report = whole_journey(args, base, 'ab', None)
    report['ok'] = report['ok'] and report['init'] == 'absent'
    return report


def quick(args, base):
    """-Q loads no saved settings, and `disable-command' run from the
    keyboard, which the probe records, writes no file."""
    j = Journey(args, base, 'qk')
    s = j.server
    ran, loaded = s.root / 'work/ran', j.custom_loaded
    saved = sha(j.custom)
    probe = s.root / 'work/probe.el'
    probe.write_text(f"""(advice-add 'disable-command :after
              (lambda (&rest _) (write-region "" nil {lisp(ran)} nil 'silent)))\n""")
    log = (s.root / 'quick.log').open('w')
    process = subprocess.Popen([args.romacs, '--loadup', '-Q', '-l', str(probe)], env=s.env, cwd=s.root / 'work',
                               stdin=subprocess.DEVNULL, stdout=log, stderr=log)

    def disabled():
        s.keys('-M', 'ctrl', '-k', 'g', '-m', 'ctrl')
        time.sleep(.3)
        s.keys('-M', 'alt', '-k', 'x', '-m', 'alt')
        time.sleep(1)
        s.keys('disable-command')
        s.keys('-k', 'Return')
        time.sleep(1)
        s.keys('forward-word')
        s.keys('-k', 'Return')
        time.sleep(1)
        return ran.exists()
    try:
        until(disabled, 60, 'disable-command ran under -Q')
        report = {'command_ran': True, 'dot_emacs': (s.home / '.emacs').exists(), 'custom_loaded': loaded.exists(),
                  'custom_unchanged': sha(j.custom) == saved, 'init_unchanged': sha(j.init) == j.before}
        report['ok'] = (report['init_unchanged'] and report['custom_unchanged']
                        and not report['dot_emacs'] and not report['custom_loaded'])
        return report
    finally:
        process.kill()
        process.wait()
        j.close()


def agent(args, base):
    j = Journey(args, base, 'ag')
    try:
        j.start()
        mcp = j.mcp
        instance = mcp.identity()

        def refused(tool, arguments):
            _, text, failed = mcp.tool(tool, {'instance': instance, **arguments})
            return failed, text

        def answer(tool, arguments):
            failed, text = refused(tool, arguments)
            if failed:
                raise RuntimeError(f'{tool}: {text}')
            return json.loads(text)
        found = answer('romacs_option_search', {'query': 'kill-ring-max'})
        described = answer('romacs_option_describe', {'name': 'kill-ring-max'})
        changed = answer('romacs_option_set', {'name': 'kill-ring-max', 'value': '61'})
        misfit = refused('romacs_option_set', {'name': 'kill-ring-max', 'value': '"text"'})
        trailing = refused('romacs_option_set', {'name': 'kill-ring-max', 'value': '61 62'})
        unknown = refused('romacs_option_describe', {'name': 'romacs-option-no-such'})
        face = refused('romacs_option_set', {'name': 'bold', 'value': '((t :weight bold))'})
        kept = j.eval('(eql kill-ring-max 61)') == 't'
        misspelled = refused('romacs_option_search', {'query': 'x', 'group': 'no-such-group'})
        wrong_kind = refused('romacs_option_search', {'query': 'x', 'kind': 'macro'})
        # A value past what a reply carries answers, without it.
        j.eval("""(defcustom optest-text "" "Text." :type 'string :group 'emacs)""")
        big = answer('romacs_option_set', {'name': 'optest-text', 'value': '"' + '\U0001F600' * 3000 + '"'})
        # A setter that waits for input ends at the budget, and the session goes on.
        j.eval("""(defcustom optest-asking nil "Asks." :type 'boolean :group 'emacs
                     :initialize #'custom-initialize-default
                     :set (lambda (symbol value) (y-or-n-p "Really? ") (set-default symbol value)))""")
        started = time.time()
        asked = refused('romacs_option_set', {'name': 'optest-asking', 'value': 't', 'budgetMs': 500})
        bounded = time.time() - started < 15
        j.mcp.call('romacs_wait_idle')
        saved = answer('romacs_option_save', {'name': 'kill-ring-max', 'value': '62'})
        j.check('romacs_option_save')
        told = j.eval('(with-current-buffer "*Messages*" (and (string-search "kill-ring-max: 62" (buffer-string)) t))') == 't'
        listed = mcp.tools()
        j.eval('(setq romacs-mcp-full-access nil)')
        limited = mcp.tools()
        checks = {
            'search': any(row['name'] == 'kill-ring-max' for row in found['options']) and found['scope'] == 'loaded',
            'describe': described['type'] == 'natnum' and described['state'] == 'standard',
            'set': changed['previous'] == described['value'] and changed['value'] == '61' and changed['state'] == 'set',
            'misfit': misfit[0] and ':type natnum' in misfit[1],
            'trailing': trailing[0], 'unknown': unknown[0], 'face': face[0] and 'read-only' in face[1],
            'refused-left-it': kept, 'misspelled-group': misspelled[0], 'wrong-kind': wrong_kind[0],
            'too-big-to-carry': big['value'] is None and big['state'] == 'set',
            'asking-setter-bounded': asked[0] and bounded,
            'save': saved['previous'] == '61' and saved['state'] == 'saved' and saved['persists'] == 'image',
            'told-the-user': told,
            'listed': 'romacs_option_set' in listed and 'romacs_option_save' in listed,
            'off': 'romacs_option_set' not in limited and 'romacs_option_save' not in limited
                   and 'romacs_option_search' in limited and 'romacs_option_describe' in limited,
        }
        return {'checks': checks, 'ok': all(checks.values())}
    finally:
        j.close()


def named(args, base):
    """An init that names its own `custom-file', a file that would signal:
    startup never reads it, and the variable keeps the init's value."""
    j = Journey(args, base, 'nm')
    mine = j.server.root / 'work/my-custom.el'
    mine.write_text(f'(write-region "" nil {lisp(j.custom_loaded)})\n(error "custom-file must not be loaded")\n')
    j.init.write_text(INIT + f'(setq custom-file {lisp(mine)})\n(setq optest-init-ran t)\n')
    try:
        j.start()
        report = {'init_ran': j.eval('(bound-and-true-p optest-init-ran)') == 't',
                  'custom_file': j.eval('custom-file'), 'custom_loaded': j.custom_loaded.exists()}
        report['ok'] = (report['init_ran'] and not report['custom_loaded']
                        and report['custom_file'] == str(mine))
        return report
    finally:
        j.close()


WORKFLOWS = {'agent': agent, 'existing': existing, 'absent': absent, 'quick': quick, 'named': named}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--romacs', required=True)
    parser.add_argument('--output', required=True)
    parser.add_argument('--tools', default=parity_live.TOOLS)
    parser.add_argument('--workflow', action='append', choices=sorted(WORKFLOWS))
    args = parser.parse_args()
    args.romacs = str(Path(args.romacs).resolve())
    output = Path(args.output).resolve()
    output.mkdir(parents=True)
    report = {'binary': args.romacs, 'gpu': bool(os.environ.get('ROMACS_HARNESS_WLR_ENV')), 'workflows': {}}
    failed = False
    with tempfile.TemporaryDirectory(prefix='options-live-', dir=os.environ.get('TMPDIR')) as temporary:
        for name in args.workflow or sorted(WORKFLOWS):
            try:
                result = WORKFLOWS[name](args, Path(temporary))
            except Exception as error:
                result = {'ok': False, 'error': f'{type(error).__name__}: {error}', 'trace': traceback.format_exc()}
            report['workflows'][name] = result
            failed = failed or not result.get('ok')
            print(name, 'ok' if result.get('ok') else f'FAIL {result.get("error", "")}', flush=True)
    report['status'] = 'FAIL' if failed else 'PASS'
    (output / 'report.json').write_text(json.dumps(report, indent=1, ensure_ascii=False))
    print(report['status'])
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
