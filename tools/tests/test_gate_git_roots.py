"""Rust tests that query the source checkout must work in a gate archive."""
from pathlib import Path
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]
GIT = r'\bCommand\s*::\s*new\s*\(\s*"git"\s*,?\s*\)'
GATE_ROOT = r'\bvar(?:_os)?\s*\(\s*"ROMACS_VACUITY_GIT_ROOT"\s*,?\s*\)'
FIXTURE = Path('crates/romacs-vm-gui/tests/isolates_gnu.rs')
# This invocation initializes and populates its own repository in scratch.
FIXTURE_GIT = GIT + r'\.arg\("-C"\)\.arg\(&project\)\.args\(args\)'


class GateGitRoots(unittest.TestCase):
    def test_git_uses_the_checkout_supplied_by_the_gate(self):
        offenders = []
        for path in sorted((ROOT / 'crates').rglob('*.rs')):
            relative = path.relative_to(ROOT)
            source = path.read_text()
            if 'tests' not in relative.parts and '#[test]' not in source:
                continue
            if relative == FIXTURE:
                source = re.sub(FIXTURE_GIT, '', source, count=1)
            if re.search(GIT, source) and not re.search(GATE_ROOT, source):
                offenders.append(f'{relative}: Git needs ROMACS_VACUITY_GIT_ROOT in an archive; '
                                 'fix: use it as the checkout for Git queries')
        self.assertFalse(offenders, '\n' + '\n'.join(offenders))
