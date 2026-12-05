#!/usr/bin/env python3
"""The Lisp calls to GNU DEFUNs Romacs leaves undefined, held to their gaps.

`ledger/defun-gaps/NAME` holds why the GUI world lacks GNU's DEFUN NAME
(crates/romacs-vm-gui/src/defun_census.rs keeps that set true). Its first line
is the reason; each further line `called: FILE FUNCTION` names a place under
lisp/ that calls NAME unguarded, so that call signals `void-function` when it
runs. FUNCTION is the definition around the call, `top-level` outside one.

A call is `(NAME ...)` or `#'NAME` in code, outside quoted data, binding
names and argument lists; a symbol quoted as data (`'NAME`) is none. It is
guarded where a test of the same name decides that it runs: the part of an
`if`, `when`, `and` or `cond` clause after a test that asks `(fboundp 'NAME)`
or `(functionp 'NAME)`, and the else-part of an `if`, or a later `cond`
clause, after one that asks `(not (fboundp 'NAME))`.

`check` fails on an unguarded call its gap does not list and on a listed call
that is gone; `report` prints every gap with its reason and its calls.

usage: gap_callers.py check|report [--root ROOT]
"""
import argparse
import re
import sys
from collections import namedtuple
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lisp_functions as lf  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
GAPS = 'ledger/defun-gaps'
CALLED = 'called: '
TOP = 'top-level'
# Forms whose second element is a test: an `if' guards its then-part, the
# rest every form after the test.
THEN_ONLY = ('if', 'if-let', 'if-let*')
TESTED = THEN_ONLY + ('when', 'when-let', 'when-let*', 'and-let*', 'while')
GUARDS = ('fboundp', 'functionp')
NEGATIONS = ('not', 'null')
BINDERS = ('let', 'let*', 'letrec', 'dlet', 'if-let', 'when-let', 'if-let*', 'when-let*', 'and-let*',
           'while-let', 'pcase-let', 'pcase-let*', 'cl-letf', 'cl-letf*')
LOCAL_FUNCTIONS = ('cl-flet', 'cl-flet*', 'cl-labels', 'cl-macrolet')
# Definers whose third element is no argument list.
NO_ARGLIST = ('define-minor-mode', 'define-globalized-minor-mode', 'define-derived-mode')
# What may head a call or follow `#'': a cheap test before a file is read.
HEADS = re.compile(r"(?:\(|#')([^\s()\[\]\";']+)")
CLAUSES = ('cond', 'pcase', 'pcase-exhaustive', 'cl-case', 'cl-ecase', 'cl-typecase', 'cl-etypecase')

Gap = namedtuple('Gap', 'reason called')
Call = namedtuple('Call', 'name file caller line')


def fragment(text):
    """Gap of a fragment's TEXT: its reason line and its {(file, function)} calls."""
    lines = text.splitlines()
    called = {tuple(line[len(CALLED):].split(' ', 1)) for line in lines[1:] if line.startswith(CALLED)}
    return Gap(lines[0].strip() if lines else '', called)


def gaps(root):
    """{name: Gap} of ROOT's defun gaps."""
    return {path.name: fragment(path.read_text()) for path in sorted((Path(root) / GAPS).iterdir())}


def sources(root):
    """(path, text) of each Lisp file git has, or would have, under ROOT's lisp/."""
    names = lf.git(root, 'ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', 'lisp').split('\0')
    paths = [(name, Path(root) / name) for name in names if name.endswith('.el')]
    return [(name, lf.read_file(path)) for name, path in paths if path.is_file()]


def quoted_symbol(node):
    """The symbol NODE quotes: `'S', `#'S', `(quote S)' or `(function S)'; else None."""
    if node.kind == 'atom' and node.prefix in ("'", "#'"):
        return node.text
    if lf.head(node) in ('quote', 'function') and len(node.kids) == 2 and node.kids[1].kind == 'atom':
        return node.kids[1].text
    return None


def guard_tests(test):
    """(ASKED, DENIED): the names TEST asks `fboundp' or `functionp' of, and
    those it asks under a `not' or `null'."""
    asked, denied, pending = set(), set(), [(test, False)]
    while pending:
        node, negated = pending.pop()
        if node.kind != 'list':
            continue
        h = lf.head(node)
        if h in GUARDS and len(node.kids) == 2 and quoted_symbol(node.kids[1]):
            (denied if negated else asked).add(quoted_symbol(node.kids[1]))
        pending.extend((kid, negated != (h in NEGATIONS)) for kid in node.kids)
    return asked, denied


def guarded_kids(node):
    """[(kid, names the kid runs guarded by)] of NODE, a list: an `and''s
    earlier tests guard its later forms, an `if''s test its then-part (and
    what it denies its else-part), another test form's its body."""
    h, kids = lf.head(node), node.kids
    if h == 'and':
        names, out = set(), []
        for kid in kids:
            out.append((kid, frozenset(names)))
            names |= guard_tests(kid)[0]
        return out
    if h in TESTED and len(kids) > 2:
        asked, denied = map(frozenset, guard_tests(kids[1]))
        if h in THEN_ONLY:
            return [(k, asked if i == 2 else denied if i > 2 else frozenset()) for i, k in enumerate(kids)]
        return [(k, asked if i >= 2 else frozenset()) for i, k in enumerate(kids)]
    return [(kid, frozenset()) for kid in kids]


def evaluated(node):
    """[(kid, names it is guarded by)] of NODE's kids that are code, binding
    names, argument lists, clause patterns and what a guard asks of left out."""
    h, kids = lf.head(node), node.kids
    if h in GUARDS:
        return []
    if h in lf.DEFINERS and h not in NO_ARGLIST:
        return [(k, frozenset()) for i, k in enumerate(kids) if i != 2 or k.kind != 'list']
    if h == 'lambda':
        return [(k, frozenset()) for k in kids[2:]]
    if h in BINDERS and len(kids) > 1 and kids[1].kind == 'list':
        values = [v for b in kids[1].kids if b.kind == 'list' for v in b.kids[1:]]
        return [(k, frozenset()) for k in values + kids[2:]]
    if h in LOCAL_FUNCTIONS and len(kids) > 1:
        bodies = [v for b in kids[1].kids if b.kind == 'list' for v in b.kids[2:]]
        return [(k, frozenset()) for k in bodies + kids[2:]]
    if h == 'condition-case':
        handlers = [v for c in kids[3:] if c.kind == 'list' for v in c.kids[1:]]
        return [(k, frozenset()) for k in kids[2:3] + handlers]
    if h in CLAUSES:
        return clause_kids(node)
    return guarded_kids(node)


def clause_kids(node):
    """[(kid, guard names)] of a `cond' or `pcase'-like NODE.  A `cond'
    clause's body is guarded by what its test asks and what an earlier
    clause's test denies; other clauses' patterns are no code."""
    if lf.head(node) != 'cond':
        return [(k, frozenset()) for k in node.kids[1:2]] + \
            [(k, frozenset()) for c in node.kids[2:] if c.kind == 'list' for k in c.kids[1:]]
    out, denied = [], frozenset()
    for clause in node.kids[1:]:
        if clause.kind != 'list' or not clause.kids:
            continue
        asked, more = guard_tests(clause.kids[0])
        out += [(clause.kids[0], denied)] + [(k, denied | asked) for k in clause.kids[1:]]
        denied |= more
    return out


def calls(path, text, names):
    """[Call] of each unguarded call in TEXT, the file PATH, to one of NAMES."""
    line_of, out = lf.line_index(text), []

    def visit(node, caller, guarded):
        if node.kind == 'atom' and node.prefix == "#'" and node.text in names and node.text not in guarded:
            out.append(Call(node.text, path, caller, line_of(node.start)))
        if node.kind != 'list' or lf.literal(node):
            return
        h = lf.head(node)
        if h in names and h not in guarded:
            out.append(Call(h, path, caller, line_of(node.start)))
        inner = lf.name_of(node) if h in lf.DEFINERS else caller
        for kid, more in evaluated(node):
            visit(kid, inner, guarded | more)

    for form in lf.read(text):
        visit(form, TOP, frozenset())
    return out


def tree_calls(root, names):
    """([Call] under ROOT's lisp/ to NAMES, [files that do not read])."""
    found, errors = [], []
    for path, text in sources(root):
        if names.isdisjoint(HEADS.findall(text)):
            continue
        try:
            found += calls(path, text, names)
        except lf.ReadError as exc:
            errors.append(f'{path}: does not read ({exc}); fix: balance it, or teach tools/lib/lisp_functions.py its syntax')
    return found, errors


def problems(found, known):
    """Why FOUND, the tree's calls, disagree with KNOWN, the gaps' listed ones."""
    sites = {(c.name, c.file, c.caller): c for c in found}
    out = [f'{c.file}:{c.line}: {c.caller} calls {c.name}, which Romacs lacks ({known[c.name].reason}); '
           f'fix: define {c.name}, guard the call with (fboundp \'{c.name}), or add '
           f'`{CALLED}{c.file} {c.caller}` to {GAPS}/{c.name}'
           for (name, file, caller), c in sorted(sites.items()) if (file, caller) not in known[name].called]
    for name, gap in sorted(known.items()):
        out += [f'{GAPS}/{name}: lists {file} {caller}, which no longer calls {name} unguarded; '
                f'fix: remove that line' for file, caller in sorted(gap.called) if (name, file, caller) not in sites]
    return out


def report(found, known):
    """Each gap with an unguarded call: its reason, then its calls."""
    by_name = {}
    for c in sorted(found, key=lambda c: (c.file, c.line)):
        by_name.setdefault(c.name, []).append(f'  {c.file}:{c.line} {c.caller}')
    return '\n'.join(f'{name}: {known[name].reason}\n' + '\n'.join(lines)
                     for name, lines in sorted(by_name.items(), key=lambda item: (known[item[0]].reason, item[0])))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=['check', 'report'])
    parser.add_argument('--root', type=Path, default=ROOT)
    args = parser.parse_args()
    known = gaps(args.root)
    found, errors = tree_calls(args.root, set(known))
    for line in errors:
        print(line, file=sys.stderr)
    if args.command == 'report':
        print(report(found, known))
        return 1 if errors else 0
    wrong = problems(found, known)
    for line in wrong:
        print(line, file=sys.stderr)
    return 1 if wrong or errors else 0


if __name__ == '__main__':
    sys.exit(main())
