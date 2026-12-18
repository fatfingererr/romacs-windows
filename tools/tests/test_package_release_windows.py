"""package-release-windows: what is linked in, whose notices go with it, and what keeps a release from being made."""
import importlib.machinery
import importlib.util
import os
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
LOADER = importlib.machinery.SourceFileLoader('package_release_windows', str(REPO / 'tools/package-release-windows'))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
tool = importlib.util.module_from_spec(SPEC)
LOADER.exec_module(tool)


def package(name, folder='/none'):
    return {'id': name, 'name': name, 'version': '1', 'license': 'MIT', 'repository': None, 'manifest_path': f'{folder}/Cargo.toml'}


class Package(unittest.TestCase):
    def test_the_packages_are_read_from_cargo_s_tree(self):
        tree = 'romacs-mcp v0.1.2 (R:\\crates\\romacs-mcp)\nserde_json v1.0.154\nserde_json v1.0.154 (*)\n\nwinit v0.31.0-beta.2 (https://x/winit?rev=68#68848)\n'
        self.assertEqual(tool.named(tree), {('romacs-mcp', '0.1.2'), ('serde_json', '1.0.154'), ('winit', '0.31.0-beta.2')})

    def test_a_licence_text_is_given_once_with_all_who_carry_it(self):
        # A text deeper in a package is the code's it carries, never the
        # package's own: one with no other has none, unless it was fetched.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name, path, text in (('a', 'COPYING', 'one'), ('b', 'COPYING', 'one\r\n'), ('c', 'c-source/COPYING', 'two'),
                                     ('d', 'c-source/COPYING', 'two'), ('tree-sitter-x', 'src/x.c', ''), ('e', 'README', '')):
                (root / name / path).parent.mkdir(parents=True, exist_ok=True)
                (root / name / path).write_text(text, newline='')
            (root / 'supplied').mkdir()
            (root / 'supplied/d-1.LICENSE-MIT').write_text('three')
            (root / 'grammars').mkdir()
            (root / 'grammars/tree-sitter-x.LICENSE').write_text('x')
            old = tool.SUPPLIED, tool.GRAMMARS
            tool.SUPPLIED, tool.GRAMMARS = root / 'supplied', root / 'grammars'
            try:
                rows, texts, grammars, bare = tool.third_party([package(name, f'{folder}/{name}') for name in ('a', 'b', 'c', 'd', 'tree-sitter-x', 'e')])
            finally:
                tool.SUPPLIED, tool.GRAMMARS = old
        self.assertEqual(len(rows), 6)
        self.assertEqual(texts, {'one': ['a 1 (COPYING)', 'b 1 (COPYING)'], 'two': ['code c 1 carries (c-source/COPYING)', 'code d 1 carries (c-source/COPYING)'],
                                 'three': ['d 1 (d-1.LICENSE-MIT)']})
        self.assertEqual((grammars, bare), (['tree-sitter-x 1'], ['c 1', 'e 1']))

    def test_a_licence_is_known_by_its_name_or_its_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in ('LGPL-3.0-or-later.txt', 'MPL-2.0.txt', 'docs/FTL.TXT', 'LICENSES/MIT.txt', 'license.rs', 'README.md', 'oflags.txt',
                         'src/polyfill/once_cell/LICENSE-APACHE'):
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(name)
            own, carried = tool.licence_files(package('a', folder))
        self.assertEqual(sorted(path.name for path in own), ['LGPL-3.0-or-later.txt', 'MIT.txt', 'MPL-2.0.txt'])
        self.assertEqual(sorted(path.name for path in carried), ['FTL.TXT', 'LICENSE-APACHE'])

    def test_a_file_naming_the_builder_s_home_is_found_however_it_is_written(self):
        with tempfile.TemporaryDirectory() as folder:
            stage = Path(folder)
            (stage / 'clean').write_bytes(b'cargo/registry C:/Users/someone-else/x')
            for name, data in (('slash', b'\0C:/Users/Me/x'), ('back', b'c:\\users\\me\\.cargo'), ('double', b'C:\\\\Users\\\\Me')):
                (stage / name).write_bytes(data)
            self.assertEqual([path.name for path in tool.named_home(stage, r'C:\Users\Me')], ['back', 'double', 'slash'])

    @unittest.skipUnless(os.name == 'nt', "cmd.exe's own rules")
    def test_the_launcher_starts_at_home_waits_on_a_crash_and_passes_the_code_on(self):
        with tempfile.TemporaryDirectory() as folder:
            def opened(code, where, *arguments):
                script = tool.LAUNCHER.replace('@"%~dp0bin\\romacs-vm-gui.exe" --loadup %*', f'@cd & cmd /c exit {code}').replace('pause', 'echo waits')
                (Path(folder) / 'romacs.cmd').write_text(script, newline='')
                ran = subprocess.run(['cmd', '/c', str(Path(folder) / 'romacs.cmd'), *arguments], cwd=where, capture_output=True, text=True, check=False)
                return Path(ran.stdout.split('\n')[0].strip()), 'waits' in ran.stdout, ran.returncode & 0xffffffff
            self.assertEqual(opened(0, folder), (Path.home(), False, 0))
            self.assertEqual(opened(-1073741571, folder), (Path.home(), True, 0xc00000fd))
            self.assertEqual(opened(3, REPO, 'x.txt'), (REPO, False, 3))
            self.assertEqual(opened(0, folder, 'x.txt'), (Path(folder), False, 0))

    def test_the_programs_have_the_c_runtime_all_alike(self):
        # Linked in, or all the Redistributable's files, which never go in;
        # programs that differ, or a debug runtime, are refused.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            def made(*imports):
                for name, more in zip(tool.PROGRAMS, imports):
                    (root / name).write_bytes(b'MZ kernel32.dll\0' + more)
            made(b'', b'', b'')
            self.assertEqual(tool.copy_programs(root / 'static', root), 'static')
            self.assertEqual(sorted(path.name for path in (root / 'static/bin').iterdir()), sorted(tool.PROGRAMS))
            made(b'VCRUNTIME140.dll\0api-ms-win-crt-heap-l1-1-0.dll', b'vcruntime140.dll\0VCRUNTIME140_1.dll', b'VCRUNTIME140.dll')
            self.assertEqual(tool.copy_programs(root / 'dynamic', root), ['vcruntime140.dll', 'vcruntime140_1.dll'])
            self.assertEqual(sorted(path.name for path in (root / 'dynamic/bin').iterdir()), sorted(tool.PROGRAMS))
            for imports in ((b'', b'VCRUNTIME140.dll', b''), (b'VCRUNTIME140D.dll', b'VCRUNTIME140D.dll', b'VCRUNTIME140D.dll'),
                            (b'ucrtbased.dll', b'', b'')):
                made(*imports)
                with self.assertRaises(SystemExit):
                    tool.copy_programs(root / 'refused', root)
                self.assertFalse((root / 'refused').exists())

    def test_one_that_needs_the_redistributable_says_so_and_where_it_is(self):
        crt = ['vcruntime140.dll', 'vcruntime140_1.dll']
        self.assertEqual(tool.launcher('static'), tool.LAUNCHER)
        script = tool.launcher(crt)
        self.assertIn('@if not exist "%SystemRoot%\\System32\\vcruntime140_1.dll" goto runtime\r\n', script)
        self.assertIn(tool.REDIST_PAGE, script)
        self.assertTrue(script.startswith('@setlocal\r\n@if not exist'))
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / 'romacs.cmd').write_text(tool.launcher(['no-such-runtime-file.dll']).replace('@pause', '@rem'), newline='')
            ran = subprocess.run(['cmd', '/c', str(Path(folder) / 'romacs.cmd')], capture_output=True, text=True, check=False)
        self.assertEqual(ran.returncode, 1)
        self.assertIn('no-such-runtime-file.dll', ran.stdout)
        self.assertIn(tool.REDIST_PAGE, ran.stdout)
        readme = tool.readme_needing((REPO / 'doc/windows-portable.txt').read_text(encoding='utf-8'), crt)
        self.assertNotIn('Nothing has to be installed.', readme)
        self.assertIn(tool.REDIST_PAGE, readme)
        with self.assertRaises(SystemExit):
            tool.readme_needing('A README that says nothing of it.', crt)

    def test_the_archive_holds_the_folder_and_is_the_same_twice(self):
        with tempfile.TemporaryDirectory() as folder:
            stage = Path(folder) / 'Romacs'
            (stage / 'bin').mkdir(parents=True)
            (stage / 'bin/a').write_text('a')
            (stage / 'README.txt').write_text('r')
            made = []
            for name in ('1.zip', '2.zip'):
                tool.archive(stage, Path(folder) / name)
                made.append((Path(folder) / name).read_bytes())
            self.assertEqual(made[0], made[1])
            with zipfile.ZipFile(Path(folder) / '1.zip') as held:
                self.assertEqual(held.namelist(), ['Romacs/README.txt', 'Romacs/bin/a'])


if __name__ == '__main__':
    unittest.main()
