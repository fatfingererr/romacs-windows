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
    def test_what_only_builds_a_program_is_not_in_it(self):
        edge = lambda name, kind: {'pkg': name, 'dep_kinds': [{'kind': kind}]}
        nodes = [{'id': 'gui', 'deps': [edge('lib', None), edge('maker', 'build'), edge('tester', 'dev')]},
                 {'id': 'lib', 'deps': [edge('deep', None)]}, {'id': 'deep', 'deps': []}, {'id': 'maker', 'deps': []}, {'id': 'tester', 'deps': []}]
        graph = {'resolve': {'nodes': nodes}, 'packages': [package(node['id']) for node in nodes]}
        self.assertEqual([p['name'] for p in tool.linked(graph, {'gui'})], ['deep', 'gui', 'lib'])

    def test_a_licence_text_is_given_once_with_all_who_carry_it(self):
        with tempfile.TemporaryDirectory() as folder:
            for name, text in (('a', 'one'), ('b', 'one\r\n'), ('c', None)):
                (Path(folder) / name / 'c-source').mkdir(parents=True)
                if text:
                    (Path(folder) / name / 'c-source/COPYING').write_text(text, newline='')
            rows, texts, bare = tool.third_party([package(name, f'{folder}/{name}') for name in 'abc'])
        self.assertEqual((len(rows), texts, bare), (3, {'one': ['a 1 (COPYING)', 'b 1 (COPYING)']}, ['c 1']))

    def test_a_licence_is_known_by_its_name_or_its_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in ('LGPL-3.0-or-later.txt', 'MPL-2.0.txt', 'docs/FTL.TXT', 'LICENSES/MIT.txt', 'license.rs', 'README.md', 'oflags.txt'):
                (root / name).parent.mkdir(exist_ok=True)
                (root / name).write_text(name)
            found = [path.name for path in tool.licence_files(package('a', folder))]
        self.assertEqual(sorted(found), ['FTL.TXT', 'LGPL-3.0-or-later.txt', 'MIT.txt', 'MPL-2.0.txt'])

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

    def test_a_program_that_needs_the_c_runtime_s_file_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            for name in tool.PROGRAMS:
                (Path(folder) / name).write_bytes(b'MZ kernel32.dll')
            tool.copy_programs(Path(folder) / 'good', Path(folder))
            self.assertEqual(sorted(path.name for path in (Path(folder) / 'good/bin').iterdir()), sorted(tool.PROGRAMS))
            (Path(folder) / tool.PROGRAMS[1]).write_bytes(b'MZ kernel32.dll\0VCRUNTIME140.dll')
            with self.assertRaises(SystemExit):
                tool.copy_programs(Path(folder) / 'bad', Path(folder))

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
