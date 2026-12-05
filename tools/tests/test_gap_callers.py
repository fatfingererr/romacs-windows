#!/usr/bin/env python3
"""tools/lib/gap_callers.py: what an unguarded call to a missing DEFUN is,
and how the gaps' `called:` lines are held to the tree."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'lib'))
import gap_callers as gc  # noqa: E402

NAMES = {'gone', 'other'}


def sites(text):
    """(name, caller) of each unguarded call in TEXT."""
    return [(c.name, c.caller) for c in gc.calls('lisp/x.el', text, NAMES)]


class CallsTest(unittest.TestCase):
    def test_a_call_and_a_function_quote_count_with_their_definition(self):
        self.assertEqual(sites("(defun f () (gone 1))\n(mapc #'gone l)\n"), [('gone', 'f'), ('gone', 'top-level')])

    def test_data_binding_names_and_arglists_are_no_calls(self):
        text = "(defun f (gone) (let ((gone 1)) '(gone) (cl-flet ((gone () 1)) (cond (gone 2)))))"
        self.assertEqual(sites(text), [])

    def test_a_test_of_the_same_name_guards_what_it_decides(self):
        text = """(defun f ()
  (when (fboundp 'gone) (setq x 1) (gone))
  (and (functionp #'gone) (gone))
  (when (fboundp (quote gone)) (gone))
  (if (not (fboundp 'gone)) nil (gone))
  (cond ((not (fboundp 'gone)) nil) ((gone))))"""
        self.assertEqual(sites(text), [])

    def test_a_test_guards_neither_another_name_nor_its_other_branch(self):
        text = "(defun f () (if (fboundp 'other) (gone) (other)) (unless (fboundp 'gone) (gone)))"
        self.assertEqual(sites(text), [('gone', 'f'), ('other', 'f'), ('gone', 'f')])

    def test_a_cond_clause_test_guards_its_body_only(self):
        text = "(defun f () (cond ((fboundp 'gone) (gone)) (t (gone))))"
        self.assertEqual(sites(text), [('gone', 'f')])


class ProblemsTest(unittest.TestCase):
    def known(self, *called):
        return {'gone': gc.Gap('pending', set(called)), 'other': gc.Gap('platform', set())}

    def test_a_listed_call_passes(self):
        found = [gc.Call('gone', 'lisp/x.el', 'f', 3), gc.Call('gone', 'lisp/x.el', 'f', 9)]
        self.assertEqual(gc.problems(found, self.known(('lisp/x.el', 'f'))), [])

    def test_an_unlisted_call_fails_with_its_fix(self):
        (line,) = gc.problems([gc.Call('gone', 'lisp/x.el', 'f', 3)], self.known())
        self.assertTrue(line.startswith('lisp/x.el:3: f calls gone, which Romacs lacks (pending)'), line)
        self.assertIn('`called: lisp/x.el f` to ledger/defun-gaps/gone', line)

    def test_a_listed_call_that_is_gone_fails(self):
        (line,) = gc.problems([], self.known(('lisp/x.el', 'f')))
        self.assertTrue(line.startswith('ledger/defun-gaps/gone: lists lisp/x.el f, which no longer calls'), line)

    def test_a_fragment_is_its_reason_then_its_calls(self):
        gap = gc.fragment('platform: X11 only\ncalled: lisp/x.el f\ncalled: lisp/y.el cl-m (t)\n')
        self.assertEqual(gap, gc.Gap('platform: X11 only', {('lisp/x.el', 'f'), ('lisp/y.el', 'cl-m (t)')}))


if __name__ == '__main__':
    unittest.main()
