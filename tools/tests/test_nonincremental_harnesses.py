#!/usr/bin/env python3
"""The live harness list covers every instruction budget."""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HARNESS = ROOT / 'crates/romacs-vm-gui/harness'
MANIFEST = ROOT / 'tools/lib/nonincremental_harnesses.txt'

# Instruction limits come from CLI bars, budgets or slack, or a probe's slope.
LIMIT = re.compile(r"add_argument\('--(?:bars|budget|slack)'|probe\['slope'\]")
INSTRUCTIONS = re.compile(r'\binstructions?\b', re.IGNORECASE)


class NonincrementalHarnesses(unittest.TestCase):
    def test_list_matches_harnesses_with_instruction_limits(self):
        listed = set()
        for line in MANIFEST.read_text().splitlines():
            name, _, reason = line.partition('#')
            name = name.strip()
            if name:
                self.assertTrue(reason.strip(), f'{name} needs a reason')
                self.assertNotIn(name, listed, f'{name} is listed twice')
                listed.add(name)

        judging = set()
        for script in HARNESS.glob('*_live.py'):
            if script.name.startswith('test_'):
                continue
            source = script.read_text()
            if LIMIT.search(source) and INSTRUCTIONS.search(source):
                judging.add(script.stem.removesuffix('_live'))

        self.assertSetEqual(listed, judging, f'update {MANIFEST.relative_to(ROOT)}')


if __name__ == '__main__':
    unittest.main()
