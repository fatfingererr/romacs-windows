"""The compatibility journeys (ROOT-REDESIGN-METHOD A2, and A1's package journeys).

A journey is a dict:
  name     its name, unique
  visit    a file to visit first, relative to ~/j (fixtures/ is copied there)
  setup    Lisp evaluated once the session is up, before any key
  steps    what is typed: a string of keys (`keys' below) typed group by
           group, each once the one before has run; {'raw': KEYS} for keys a
           running command reads itself (`read-key', `read-event'), typed
           waiting only until they are read; {'send': KEYS} for keys typed with no wait at all; {'eval': FORM}; {'sleep': S};
           {'until': FORM} to wait for FORM to hold in the selected window's buffer; {'paste': True} reads the
           clipboard from another program, {'copy': TEXT} sets it from one.
  displays the displays it runs on, when not every one (the clipboard
           round trip needs wl-clipboard: Wayland only)
  package  the external unit it belongs to, for a package journey (its
           `load' directories go on `load-path')
  prepare  a function of HOME making its fixtures there before the session
           starts, returning (ENV, INIT): variables for the session and Lisp
           its init evaluates after the probe loads (packages.py)
Keys are GNU `kbd' notation: `C-x 2', `M-x', `RET', `<f3>', `S-<right>'; a
word is typed as its letters, and \"quoted text\" as written, spaces too.
Key events go through the private compositor (wtype on Wayland, XTest on X11).
"""

TEXT = 'text.txt'
LIST = 'list.txt'
DEFINE = '''(progn
  (defun compat-pick () (interactive)
    (insert (completing-read "Pick: " (lambda (s p a) (complete-with-action a '("alpha" "beta" "gamma") s p)))))
  (defun compat-show () (interactive)
    (display-buffer (get-buffer-create "*compat-shown*")))
  (defun compat-macro () (interactive)
    (execute-kbd-macro (kbd "C-a x C-e y")))
  t)'''


def j(name, steps, visit=TEXT, setup=None, **extra):
    return dict(name=name, steps=steps, visit=visit, setup=setup, **extra)


INTERFACE = [
    # Keys
    j('type-text', ['M->', '"Hello world"', 'RET', '"second line"']),
    j('char-motion', ['C-f C-f C-f C-b C-n C-n C-p']),
    j('word-motion', ['M-f M-f M-f M-b C-n M-f']),
    j('line-motion', ['C-e C-n C-n C-a M-m C-e']),
    j('buffer-motion', ['M-> M-< C-n M->']),
    j('scroll-pages', ['C-v C-v M-v C-v']),
    j('recenter', ['C-n C-n C-n C-n C-n C-n C-n C-n C-n C-n C-n C-n', 'C-l', 'C-l', 'C-l']),
    j('prefix-arg', ['C-u 3 C-f', 'C-u C-u a', 'M-5 b', 'M-2 C-b']),
    j('quoted-insert', [{'raw': 'C-q C-a'}, {'raw': 'C-q TAB'}, '"z"']),
    j('function-keys', ['<down> <down> <right> <right> <end> <home> <next> <prior> <up>']),
    # The minibuffer and completion
    j('mx-command', ['M-x', '"what-line"', 'RET']),
    j('mx-tab-complete', ['M-x', '"forward-cha"', 'TAB', 'RET']),
    j('mx-history', ['M-x', '"what-line"', 'RET', 'C-n C-n', 'M-x', 'M-p', 'RET']),
    j('find-file-complete', ['C-x C-f', 'C-a C-k', '"~/j/li"', 'TAB', 'RET']),
    j('switch-buffer', ['C-x b', '"*scratch*"', 'RET', 'C-x b', 'RET']),
    j('recursive-minibuffer', ['M-x', '"forw"', 'C-x b', 'C-g', 'C-g'],
      setup='(setq enable-recursive-minibuffers t)'),
    j('minibuffer-quit', ['M-x', '"abc"', 'C-g']),
    j('completing-read-function', ['M-x', '"compat-pick"', 'RET', '"be"', 'TAB', 'RET'], setup=DEFINE),
    # Help
    j('help-function-rust', ['C-h f', '"forward-char"', 'RET']),
    j('help-function-lisp', ['C-h f', '"count-words"', 'RET']),
    j('help-variable', ['C-h v', '"fill-column"', 'RET']),
    j('help-key-rust', [{'raw': 'C-h k C-f'}]),
    j('help-key-lisp', [{'raw': 'C-h k C-x C-f'}]),
    j('help-mode', ['C-h m']),
    j('help-source-link', ['C-h f', '"forward-char"', 'RET', 'C-x o', 'TAB', 'RET']),
    # Windows
    j('split-below', ['C-x 2']),
    j('split-right', ['C-x 3']),
    j('delete-window', ['C-x 2', 'C-x 3', 'C-x 0']),
    j('delete-other-windows', ['C-x 2', 'C-x 3', 'C-x o', 'C-x 1']),
    j('other-window', ['C-x 2', 'C-x 3', 'C-x o', 'C-x o', 'C-n']),
    j('other-window-buffer', ['C-x 4 b', '"*scratch*"', 'RET']),
    j('display-buffer-lisp', ['M-x', '"compat-show"', 'RET'], setup=DEFINE),
    j('window-register', ['C-x 2', 'C-x 3', 'C-x r', {'raw': 'w a'}, 'C-x 1', 'C-x r', {'raw': 'j a'}]),
    j('balance-windows', ['C-x 2', 'C-x 2', 'C-x o', 'C-x 3', 'C-x +']),
    # Kill and yank
    j('kill-line-append', ['C-k C-k C-k', 'M->', 'C-y']),
    j('kill-region', ['C-SPC M-f M-f C-w', 'C-e', 'C-y']),
    j('copy-region', ['C-SPC C-n M-w', 'M->', 'C-y']),
    j('yank-pop', ['M-d', 'C-n M-d', 'M->', 'C-y', 'M-y']),
    j('kill-word', ['M-d M-d', 'C-e M-DEL']),
    j('clipboard-round-trip', ['C-SPC C-e M-w', {'paste': True}, 'M->', {'copy': 'from outside'}, 'C-y'],
      displays=('wayland',)),
    # Undo
    j('undo-series', ['M->', '"abc"', 'RET', '"def"', 'C-/', 'C-/', 'C-/']),
    j('undo-in-region', ['M->', '"one"', 'RET', '"two"', 'RET', 'C-p C-p C-SPC C-e', 'C-/']),
    j('undo-after-yank', ['C-k', 'C-y', 'C-y', 'C-/']),
    j('undo-redo', ['M->', '"xyz"', 'C-/', 'C-g', 'M-x', '"undo-redo"', 'RET']),
    j('undo-timer-edit', [{'eval': '(run-with-timer 0.05 nil (lambda () (with-current-buffer "text.txt"'
                                   ' (save-excursion (goto-char (point-min)) (insert "timer\\n")))))'},
                          {'sleep': .5}, '"k"', 'C-/', 'C-/']),
    # The mark and region
    j('mark-exchange', ['C-SPC C-n C-n M-f', 'C-x C-x']),
    j('shift-select', ['S-<right> S-<right> S-<right> S-<down>', 'C-w']),
    j('mark-pop', ['C-SPC C-n C-n C-SPC C-n C-n', 'C-u C-SPC', 'C-u C-SPC']),
    j('region-sort', ['C-SPC M->', 'M-x', '"sort-lines"', 'RET'], visit=LIST),
    j('region-count', ['C-SPC C-n C-n C-n', 'M-x', '"count-words-region"', 'RET']),
    # Keyboard macros
    j('kmacro-mixed', ['<f3>', 'C-a', '"> "', 'C-e', 'M-b', 'M-u', 'C-n', '<f4>', '<f4>', '<f4>']),
    j('kmacro-counter', ['M->', '<f3>', '<f3>', 'RET', '<f4>', '<f4>', '<f4>']),
    j('kmacro-region-lines', ['<f3>', 'C-a', '"* "', '<f4>', 'C-n C-SPC C-n C-n C-n',
                              'C-x C-k r'], visit=LIST),
    j('kmacro-from-lisp', ['M-x', '"compat-macro"', 'RET'], setup=DEFINE),
    # Customize
    j('customize-variable-set', ['M-x', '"customize-variable"', 'RET', '"fill-column"', 'RET',
                                 'C-s', '"Fill Column: "', 'RET', 'C-k', '"72"', 'C-c C-c']),
    j('customize-variable-save', ['M-x', '"customize-variable"', 'RET', '"fill-column"', 'RET',
                                  'C-s', '"Fill Column: "', 'RET', 'C-k', '"73"', 'C-x C-s']),
    j('customize-face', ['M-x', '"customize-face"', 'RET', '"bold"', 'RET']),
    j('customize-group', ['M-x', '"customize-group"', 'RET', '"fill"', 'RET']),
    # Search
    j('isearch-forward', ['C-s', '"foo"', 'C-s', 'C-s', 'RET']),
    j('isearch-backward', ['M->', 'C-r', '"river"', 'C-r', 'RET']),
    j('isearch-yank-word', ['C-n', 'C-s', 'C-w', 'C-w', 'C-s', 'RET']),
    j('isearch-edit', ['C-s', '"riv"', 'M-e', '"er"', 'RET', 'C-s', 'RET']),
    j('isearch-quit', ['C-n C-n', 'C-s', '"lazy"', 'C-s', 'C-g', 'C-g']),
    j('isearch-lazy-highlight', ['C-s', '"the"', {'sleep': 1.0}], setup='(setq lazy-highlight-initial-delay 0)'),
    j('query-replace', ['M-%', '"foo"', 'RET', '"FOO"', {'raw': 'RET y n y !'}]),
]

import packages  # noqa: E402

ALL = INTERFACE + packages.JOURNEYS
