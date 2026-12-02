#!/usr/bin/env python3
"""tools/git-setup, on a fixture repository: the retired merge drivers it
removes, and the hook that only moves beta forward and master at a release."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]


def run(root, *args, check=True, env=None):
    result = subprocess.run(args, cwd=root, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    if check and result.returncode:
        raise RuntimeError(f'{args!r}: {result.returncode}\n{result.stdout}')
    return result


def git(root, *args, **kwargs):
    return run(root, 'git', *args, **kwargs)


class GitSetupTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix='git-setup-test-', dir=os.environ.get('TMPDIR'))
        self.root = Path(self.tmp.name) / 'repo'
        self.root.mkdir()
        git(self.root, 'init', '-q')
        (self.root / 'tools').mkdir()
        shutil.copy2(ROOT / 'tools/git-setup', self.root / 'tools/git-setup')
        shutil.copytree(ROOT / 'tools/hooks', self.root / 'tools/hooks')
        for key, value in (('user.name', 'Setup fixture'), ('user.email', 'setup@example.invalid'),
                           ('commit.gpgsign', 'false')):
            git(self.root, 'config', '--local', key, value)
        git(self.root, 'add', '.')
        git(self.root, 'commit', '-qm', 'Fixture base')

    def tearDown(self):
        self.tmp.cleanup()

    def plain_session(self, *args, land=None):
        """git ARGS as a plain session, started orphaned (setsid -f), with
        ROMACS_LAND only as LAND says."""
        env = {k: v for k, v in os.environ.items() if k != 'ROMACS_LAND'}
        if land is not None:
            env['ROMACS_LAND'] = land
        out = Path(self.tmp.name) / 'plain'
        status, go = out.with_suffix('.status'), out.with_suffix('.go')
        status.unlink(missing_ok=True)
        go.unlink(missing_ok=True)
        # The child waits for GO, written once setsid has exited and so the child is reparented.
        script = 'until [ -e "$OUT.go" ]; do sleep 0.01; done; git "$@" > "$OUT" 2>&1; echo $? > "$OUT.status"'
        subprocess.run(['setsid', '-f', 'sh', '-c', script, 'sh', *args],
                       cwd=self.root, env={**env, 'OUT': str(out)}, check=True)
        go.touch()
        for _ in range(300):
            if status.exists() and status.read_text().endswith('\n'):
                return int(status.read_text()), out.read_text()
            time.sleep(0.05)
        self.fail(f'git {args} never finished')

    def test_setup_removes_the_retired_merge_drivers(self):
        retired = (('merge.romacs-derived.driver', 'python3 tools/derived driver %A %B'),
                   ('alias.merge-derived', '!python3 tools/derived merge'),
                   ('merge.romacs-floors.driver', 'python3 -B tools/lib/smells.py merge %O %A %B'),
                   ('merge.romacs-unsafe-floors.driver', 'python3 -B tools/lib/unsafe_census.py merge %O %A %B'))
        for key, value in retired:
            git(self.root, 'config', '--local', key, value)
        run(self.root, sys.executable, 'tools/git-setup')
        for key, _ in retired:
            self.assertNotEqual(git(self.root, 'config', '--local', key, check=False).returncode, 0, key)
        run(self.root, sys.executable, 'tools/git-setup')                 # once more: nothing left to remove

    def test_setup_installs_the_hook_that_moves_beta_only_forward(self):
        run(self.root, sys.executable, 'tools/git-setup', 'setup')
        base = git(self.root, 'rev-parse', 'HEAD').stdout.strip()
        self.assertEqual(self.plain_session('update-ref', 'refs/heads/beta', base)[0], 0)  # a new beta
        git(self.root, 'switch', '-q', '-c', 'work')
        git(self.root, 'commit', '-q', '--allow-empty', '-m', 'Next')
        head = git(self.root, 'rev-parse', 'HEAD').stdout.strip()
        self.assertEqual(self.plain_session('update-ref', 'refs/heads/beta', head, base)[0], 0)  # forward
        code, said = self.plain_session('update-ref', 'refs/heads/beta', base, head)  # back, verified
        self.assertNotEqual(code, 0)
        self.assertIn('beta only moves forward', said)
        code, said = self.plain_session('update-ref', '-d', 'refs/heads/beta')
        self.assertNotEqual(code, 0)
        self.assertIn('beta is never deleted', said)
        self.assertEqual(self.plain_session('update-ref', 'refs/heads/lane', base)[0], 0)  # any other branch moves
        code, said = self.plain_session('update-ref', 'refs/heads/master', head)
        self.assertNotEqual(code, 0)
        self.assertIn('master moves only at a release', said)
        self.assertEqual(self.plain_session('update-ref', 'refs/heads/master', head, land='1')[0], 0)
        self.assertEqual(self.plain_session('pack-refs', '--all')[0], 0)  # storage only
        self.assertEqual(self.plain_session('gc', '-q')[0], 0)
        self.assertEqual(git(self.root, 'rev-parse', 'beta').stdout.strip(), head)


if __name__ == '__main__':
    unittest.main()
