#!/usr/bin/env python3
"""The ERT cost list names existing tests and covers instruction measurements."""
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / 'tools/lib/nonincremental_ert.txt'
COUNTER = 'romacs-instructions'
sys.path.insert(0, str(ROOT / 'tools/lib'))
import lisp_functions as lisp  # noqa: E402


def definitions(nodes):
    for node in nodes:
        if node.kind != 'list' or lisp.literal(node):
            continue
        kind = lisp.head(node)
        if kind in ('ert-deftest', 'defun', 'defmacro', 'cl-defun', 'cl-defmacro'):
            yield kind, node.kids[1].text, node.kids[3:]
        else:
            yield from definitions(node.kids)


def symbols(nodes):
    for node in nodes:
        if node.kind == 'atom':
            yield node.text
        yield from symbols(node.kids)


def tests_using_counter(tests, helpers):
    """Find counter references in tests and the local helpers they reference."""
    measuring = {COUNTER}
    while added := {name for name, refs in helpers.items() if refs & measuring} - measuring:
        measuring.update(added)
    return {name for name, refs in tests.items() if refs & measuring}


class NonincrementalErt(unittest.TestCase):
    def test_list_matches_existing_tests_and_covers_the_instruction_counter(self):
        listed = set()
        for number, line in enumerate(MANIFEST.read_text().splitlines(), 1):
            names, _, reason = line.partition('#')
            if not names.strip():
                continue
            fields = names.split()
            self.assertTrue(len(fields) == 2 and reason.strip(),
                            f'{MANIFEST}:{number}: expected FILE TEST # reason')
            entry = tuple(fields)
            self.assertNotIn(entry, listed, f'{entry} is listed twice')
            listed.add(entry)

        listed_paths = {path for path, _ in listed}
        existing, measuring = set(), set()
        for path in (ROOT / 'test').rglob('*.el'):
            name = path.relative_to(ROOT).as_posix()
            source = path.read_text(encoding='utf-8', errors='replace')
            if name not in listed_paths and COUNTER not in source:
                continue
            tests, helpers = {}, {}
            for kind, symbol, body in definitions(lisp.read(source)):
                (tests if kind == 'ert-deftest' else helpers)[symbol] = set(symbols(body))
            existing.update((name, test) for test in tests)
            measuring.update((name, test) for test in tests_using_counter(tests, helpers))

        self.assertEqual(listed - existing, set(), 'listed ERT tests must exist')
        self.assertEqual(measuring - listed, set(), f'list missing tests in {MANIFEST.relative_to(ROOT)}')
