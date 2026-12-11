#!/usr/bin/env python3
"""A static guard against the common path names Windows cannot hold: Git for
Windows refuses the whole checkout, a sparse one too, over one of them. It does
not prove a checkout works: it judges no path's length, link or contents."""
import os
from pathlib import Path
import re
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]
FORBIDDEN = re.compile(r'[<>:"\\|?*\x00-\x1f]')
# A device's name, whatever extension follows it.
DEVICE = re.compile(r'(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[1-9¹²³]) *(?:\..*)?', re.I)


def refused(path):
    """Why Windows cannot hold PATH, or None."""
    for part in path.split('/'):
        if FORBIDDEN.search(part):
            return f'{path}: {part!r} has a character Windows forbids; fix: rename it, or write the character %XX'
        if DEVICE.fullmatch(part):
            return f'{path}: {part!r} names a Windows device; fix: rename it'
        if part.endswith(('.', ' ')):
            return f'{path}: Windows drops the end of {part!r}; fix: rename it'
    return None


def clashes(paths):
    """A finding for each file or directory of PATHS that differs from another only by case."""
    entries = {prefix for path in paths for prefix in (path, *map(str, Path(path).parents))}
    first, found = {}, []
    for entry in sorted(entries):
        other = first.setdefault(entry.lower(), entry)
        if other != entry:
            found.append(f'{entry}: is {other} on Windows; fix: rename one')
    return found


class WindowsPaths(unittest.TestCase):
    def test_no_tracked_path_has_a_name_windows_is_known_to_refuse(self):
        listed = subprocess.check_output(['git', '-C', str(ROOT), 'ls-files', '-z'])
        paths = [os.fsdecode(path) for path in listed.split(b'\0') if path]
        self.assertTrue(paths)
        self.assertEqual([why for why in map(refused, paths) if why] + clashes(paths), [])

    def test_what_windows_cannot_hold_is_refused(self):
        for path in ('a/b->c', 'a:b', 'a/b*', 'a/b?', 'a/b|c', 'a/b\\c', 'a/"b"', 'a/b\tc', 'aux', 'a/Con.txt',
                     'nul/a', 'com1.el', 'a./b', 'a /b', 'a/b.'):
            self.assertIsNotNone(refused(path), path)

    def test_what_windows_can_hold_passes(self):
        for path in ('a/b-%3Ec', 'comp--#$', '.gitignore', 'a/b.c', 'a b/c', 'auxiliary.el', 'com10', 'console'):
            self.assertIsNone(refused(path), path)

    def test_names_that_differ_only_by_case_clash(self):
        self.assertEqual(clashes(['a/b', 'a/c', 'b/a']), [])
        self.assertEqual(clashes(['a/x', 'a/X']), ['a/x: is a/X on Windows; fix: rename one'])
        self.assertEqual(clashes(['A/x', 'a/y']), ['a: is A on Windows; fix: rename one'])


if __name__ == '__main__':
    unittest.main()
