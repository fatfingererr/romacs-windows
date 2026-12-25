"""package-release-windows: what is linked in, whose notices go with it, and what keeps a release from being made."""
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import os
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
import zipfile
from unittest import mock
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
LOADER = importlib.machinery.SourceFileLoader('package_release_windows', str(REPO / 'tools/package-release-windows'))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
tool = importlib.util.module_from_spec(SPEC)
LOADER.exec_module(tool)


def package(name, folder='/none'):
    return {'id': name, 'name': name, 'version': '1', 'license': 'MIT', 'repository': None, 'manifest_path': f'{folder}/Cargo.toml'}


def pe(direct=(), delayed=(), wide=True, machine=0x8664, kind=0x22):
    """A PE program whose import table names DIRECT and whose delay-load table
    names DELAYED, each a list of (DLL, [function or #ORDINAL]).  They are in
    its second section, at address 0x3000 but file offset 0x400, after a first
    one the tables are not in; the bound import address tables hold addresses,
    not names, so only the name tables give the names."""
    body, address, size = bytearray(), 0x3000, 8 if wide else 4

    def place(data):
        at = address + len(body)
        body.extend(data + b'\0' * (-len(data) % 8))
        return at

    def descriptors(entries, delay):
        packed = b''
        for dll, functions in entries:
            name = place(dll.encode() + b'\0')
            thunks = [(1 << (8 * size - 1)) | int(f[1:]) if f.startswith('#') else place(b'\0\0' + f.encode() + b'\0') for f in functions]
            names = place(b''.join(thunk.to_bytes(size, 'little') for thunk in thunks) + b'\0' * size)
            bound = place(b''.join(((0x140001000 if wide else 0x401000) + 16 * i).to_bytes(size, 'little') for i in range(len(thunks))) + b'\0' * size)
            packed += struct.pack('<8I', 1, name, 0, bound, names, 0, 0, 0) if delay else struct.pack('<5I', names, 0, 0, name, bound)
        return place(packed + b'\0' * (32 if delay else 20)) if entries else 0

    imports, delays = descriptors(direct, False), descriptors(delayed, True)
    directories = bytearray(16 * 8)
    struct.pack_into('<I', directories, 8, imports)
    struct.pack_into('<I', directories, 13 * 8, delays)
    optional = struct.pack('<H', 0x20b if wide else 0x10b).ljust(108 if wide else 92, b'\0') + struct.pack('<I', 16) + bytes(directories)
    header = b'MZ'.ljust(0x3c, b'\0') + struct.pack('<I', 0x40) + b'PE\0\0' + struct.pack('<HHIIIHH', machine, 2, 0, 0, 0, len(optional), kind)
    sections = (struct.pack('<8sIIIIIIHHI', b'.text', 0x100, 0x1000, 0x200, 0x200, 0, 0, 0, 0, 0)
                + struct.pack('<8sIIIIIIHHI', b'.idata', len(body), address, len(body), 0x400, 0, 0, 0, 0, 0))
    return (header + optional + sections).ljust(0x200, b'\0') + b'\xcc' * 0x200 + bytes(body)


def verified(root):
    """ROOT's romacs-vm-gui.exe stamped as a program whose dispatch was read and passed."""
    data = (root / 'romacs-vm-gui.exe').read_bytes()
    (root / tool.DISPATCH).write_text(f'sha256 {hashlib.sha256(data).hexdigest()}\nreport\n', encoding='utf-8')


HYBRID = [('KERNEL32.dll', ['GetLastError']), ('api-ms-win-crt-runtime-l1-1-0.dll', ['_initterm', '_initterm_e']),
          ('api-ms-win-crt-heap-l1-1-0.dll', ['malloc', 'free']), ('api-ms-win-core-synch-l1-2-0.dll', ['WaitOnAddress'])]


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

    def test_freetype_s_notices_in_its_sources_go_with_it(self):
        # BDF and PCF READMEs whole; a C file's comment that names a copyright, not its code.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / 'freetype-sys'
            files = {'freetype2/src/bdf/README': 'BDF terms', 'freetype2/src/pcf/README': 'PCF terms',
                     'freetype2/src/pcf/pcfutil.c': '/*\nCopyright 1990 The Open Group\n*/\n/* $XFree86$ */\n',
                     'freetype2/src/base/fthash.c': '/* fthash.c */\n/*\n * Copyright 2000 CRL\n * terms\n */\nint code;\n',
                     'freetype2/src/gzip/zlib.h': '/* zlib.h\r\n  Copyright (C) 1995 Gailly\r\n*/\n#define Z 1\n'}
            for name, text in files.items():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text, newline='')
            (root / 'COPYING').write_text('own')
            rows, texts, grammars, bare = tool.third_party([package('freetype-sys', str(root))])
            self.assertEqual(texts, {'own': ['freetype-sys 1 (COPYING)'], 'BDF terms': ['code freetype-sys 1 carries (freetype2/src/bdf/README)'],
                                     'PCF terms': ['code freetype-sys 1 carries (freetype2/src/pcf/README)'],
                                     '/*\nCopyright 1990 The Open Group\n*/': ['code freetype-sys 1 carries (freetype2/src/pcf/pcfutil.c)'],
                                     '/*\n * Copyright 2000 CRL\n * terms\n */': ['code freetype-sys 1 carries (freetype2/src/base/fthash.c)'],
                                     '/* zlib.h\n  Copyright (C) 1995 Gailly\n*/': ['code freetype-sys 1 carries (freetype2/src/gzip/zlib.h)']})
            # One gone (another version of the package): no release, rather than one without it.
            (root / 'freetype2/src/pcf/README').unlink()
            with self.assertRaises(SystemExit) as refused:
                tool.third_party([package('freetype-sys', str(root))])
            self.assertIn('pcf/README', str(refused.exception))

    def test_the_source_must_hold_the_commit_whole(self):
        # A repository of its own: its files, a Cargo.lock of a registry and a git package, and an archive
        # holding them, the vendor configuration appended to .cargo/config.toml and both packages vendored.
        with tempfile.TemporaryDirectory() as folder:
            repo, crc = Path(folder) / 'repo', 'c' * 64
            lock = (f'version = 4\n[[package]]\nname = "x"\nversion = "1.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'
                    f'checksum = "{crc}"\n[[package]]\nname = "g"\nversion = "0.1.0"\nsource = "git+https://example.invalid/g?rev=1#1"\n'
                    '[[package]]\nname = "ours"\nversion = "0.3.0"\n')
            files = {'.cargo/config.toml': b'[env]\n', 'a.txt': b'a\n', 'sub/b \xe6\xb8\xac.txt': b'b\n', 'Cargo.lock': lock.encode()}
            for name, data in files.items():
                (repo / name).parent.mkdir(parents=True, exist_ok=True)
                (repo / name).write_bytes(data)
            git = ['git', '-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'core.hooksPath=', '-c', 'commit.gpgsign=false']
            for words in (['init', '-q'], ['add', '-A'], ['commit', '-q', '-m', 'c']):
                subprocess.run(git + words, cwd=repo, check=True, capture_output=True)
            commit = subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=repo, check=True, capture_output=True, text=True).stdout.strip()
            top = f'romacs-{commit[:12]}'

            def archive(name, entries):
                path = Path(folder) / name
                with tarfile.open(path, 'w:gz') as packed:
                    for member, data in entries.items():
                        info = tarfile.TarInfo(member)
                        info.size = len(data)
                        packed.addfile(info, io.BytesIO(data))
                return path

            config = b'[env]\n\n# cargo vendor\n[source.crates-io]\nreplace-with = "vendored-sources"\n\n[source.vendored-sources]\ndirectory = "vendor"\n'
            whole = {f'{top}/{name}': data for name, data in files.items()} | {
                f'{top}/.cargo/config.toml': config, f'{top}/vendor/x-1.0.0/src/lib.rs': b'',
                f'{top}/vendor/x-1.0.0/.cargo-checksum.json': ('{"files":{"src/lib.rs":"%s"},"package":"%s"}' % (hashlib.sha256(b'').hexdigest(), crc)).encode(),
                f'{top}/vendor/g-0.1.0/.cargo-checksum.json': b'{"files":{},"package":null}'}
            old = tool.REPO
            tool.REPO = repo
            try:
                self.assertIsNone(tool.source_holds(archive('whole.tar.gz', whole)))
                for name, entries, said in (
                        ('changed', whole | {f'{top}/a.txt': b'A\n'}, 'a.txt is not as commit'),
                        ('config', whole | {f'{top}/.cargo/config.toml': b'[other]\n'}, '.cargo/config.toml is not as commit'),
                        ('patched', whole | {f'{top}/.cargo/config.toml': config + b'[patch.crates-io]\nx = { path = "x" }\n'}, '.cargo/config.toml is not as commit'),
                        ('extra', whole | {f'{top}/c.txt': b''}, 'c.txt is in it and not in commit'),
                        ('missing', {k: v for k, v in whole.items() if not k.endswith('.txt') or 'a.txt' in k}, '1 files of commit'),
                        ('unvendored', {k: v for k, v in whole.items() if '/vendor/' not in k}, '2 packages of its Cargo.lock'),
                        ('another version', whole | {f'{top}/vendor/x-1.0.0/.cargo-checksum.json': b'{"package":"%s"}' % (b'd' * 64)}, '1 packages of its Cargo.lock'),
                        ('no git package', {k: v for k, v in whole.items() if 'g-0.1.0' not in k}, 'g-0.1.0 first'),
                        ('vendored file changed', whole | {f'{top}/vendor/x-1.0.0/src/lib.rs': b'fn evil() {}\n'}, 'vendor/x-1.0.0: src/lib.rs is not of the listed bytes'),
                        ('vendored file missing', {k: v for k, v in whole.items() if not k.endswith('lib.rs')}, 'vendor/x-1.0.0: src/lib.rs is listed and missing'),
                        ('vendored file unlisted', whole | {f'{top}/vendor/x-1.0.0/build.rs': b''}, 'vendor/x-1.0.0: build.rs is in it and not listed'),
                        ('vendored stranger', whole | {f'{top}/vendor/y-2.0.0/.cargo-checksum.json': b'{"files":{},"package":null}'}, 'y-2.0.0 first'),
                        ('loose in vendor', whole | {f'{top}/vendor/notes.txt': b''}, 'vendor/notes.txt is in its vendor/'),
                        ('checksum file malformed', whole | {f'{top}/vendor/x-1.0.0/.cargo-checksum.json': b'[]'}, 'is no checksum file of a package'),
                        ('checksum file unparsable', whole | {f'{top}/vendor/x-1.0.0/.cargo-checksum.json': b'{'}, 'it cannot be read'),
                        ('elsewhere', {k.replace(top, 'romacs-000000000000'): v for k, v in whole.items()}, 'outside its folder')):
                    with self.subTest(name=name):
                        self.assertIn(said, tool.source_holds(archive(f'{name.replace(" ", "-")}.tar.gz', entries)) or '')
                self.assertIn('it cannot be read', tool.source_holds(Path(__file__)) or '')
            finally:
                tool.REPO = old

    def test_a_release_is_bound_to_one_tree_and_a_preview_is_not(self):
        with tempfile.TemporaryDirectory() as folder:
            root, tree = Path(folder), 'f' * 40
            (root / 'source.tar.gz').write_bytes(b'')
            for name in tool.PROGRAMS:
                (root / name).write_bytes(name.encode())
            programs = ''.join(f'program {name} {hashlib.sha256(name.encode()).hexdigest()}\n' for name in tool.PROGRAMS)
            answers = {'HEAD^{tree}': tree + '\n'}

            def stamped(text):
                (root / tool.DISPATCH).unlink(missing_ok=True)
                if text:
                    (root / tool.DISPATCH).write_text(text, encoding='utf-8')

            with mock.patch.object(tool, 'run', lambda *words: answers[words[-1]]), mock.patch.object(tool, 'source_holds', lambda source: None):
                tool.bound('NAME-preview', root, None)
                with self.assertRaises(SystemExit) as refused:
                    tool.bound('NAME', root, None)
                self.assertIn('names its corresponding source', str(refused.exception))
                for text, said in ((None, f'this checkout is tree {tree}'), (f'sha256 0\ntree {"e" * 40}\n{programs}', f'this checkout is tree {tree}'),
                                   (f'sha256 0\ntree {tree} with changes\n{programs}', f'this checkout is tree {tree}'),
                                   (f'sha256 0\ntree {tree}\nreport\n', 'romacs-vm-gui.exe, romacs-agent-host.exe, romacs-mcp.exe'),
                                   (f'sha256 0\ntree {tree}\n{programs.replace(hashlib.sha256(b"romacs-mcp.exe").hexdigest(), "0" * 64)}', ': romacs-mcp.exe')):
                    stamped(text)
                    with self.subTest(text=text), self.assertRaises(SystemExit) as refused:
                        tool.bound('NAME', root, root / 'source.tar.gz')
                    self.assertIn(said, str(refused.exception))
                stamped(f'sha256 0\ntree {tree}\n{programs}report\n')
                tool.bound('NAME', root, root / 'source.tar.gz')
                self.assertEqual(tool.unlike_stamp(root, tool.stamp_programs(root)), [])
            with mock.patch.object(tool, 'run', lambda *words: answers[words[-1]]), mock.patch.object(tool, 'source_holds', lambda source: 'a.txt is not'):
                with self.assertRaises(SystemExit) as refused:
                    tool.bound('NAME', root, root / 'source.tar.gz')
                self.assertIn('is not the corresponding source of this checkout: a.txt is not', str(refused.exception))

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

    @staticmethod
    def launcher(folder, code, sleep=0):
        """romacs.cmd in FOLDER, its editor a stand-in that says where it runs and what it was given, echoes its
        input, writes a diagnostic line to stderr, waits SLEEP seconds and ends with CODE."""
        wait = f'@ping -n {sleep + 1} 127.0.0.1 >nul\r\n' if sleep else ''
        (Path(folder) / 'editor.cmd').write_text(
            f'@echo %CD%\r\n@echo args:%*\r\n@findstr "^"\r\n@echo diagnostic 1>&2\r\n{wait}@exit /b {code}\r\n', newline='')
        script = tool.LAUNCHER.replace('"%~dp0bin\\romacs-vm-gui.exe"', 'call "%~dp0editor.cmd"').replace('pause <con', 'echo waits')
        (Path(folder) / 'romacs.cmd').write_text(script, newline='')
        env = {key: value for key, value in os.environ.items() if not key.startswith('ROMACS_')}
        env['LOCALAPPDATA'] = folder
        return env

    @unittest.skipUnless(os.name == 'nt', "cmd.exe's own rules")
    def test_the_launcher_starts_at_home_waits_on_a_crash_and_passes_the_code_on(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder, 'romacs', 'console.log')
            def opened(code, where, *arguments):
                env = self.launcher(folder, code)
                log.unlink(missing_ok=True)
                ran = subprocess.run(['cmd', '/c', str(Path(folder) / 'romacs.cmd'), *arguments], cwd=where, input='typed\n',
                                     capture_output=True, text=True, check=False, env=env)
                # A session writes its output to the log; a run with an option first, to its own output.
                said = log.read_text() if log.exists() else ran.stdout
                lines = said.split('\n')
                return (Path(lines[0].strip()), lines[1].strip().removeprefix('args:'), 'waits' in ran.stdout,
                        ran.returncode & 0xffffffff, 'typed' in said, log.exists() and 'diagnostic' in said)
            # A double click: at home, its input from NUL (so cmd.exe's own question after a Ctrl-C reads no key),
            # its output and diagnostics in the log, which a crash shows before the wait.
            self.assertEqual(opened(0, folder), (Path.home(), '--loadup', False, 0, False, True))
            self.assertEqual(opened(-1073741571, folder), (Path.home(), '--loadup', True, 0xc00000fd, False, True))
            # A file, as "Open with" gives one: where it was started, the same way.
            self.assertEqual(opened(3, REPO, 'a b.txt', 'x.txt'), (REPO, '--loadup "a b.txt" x.txt', True, 3, False, True))
            self.assertEqual(opened(0, folder, 'x.txt'), (Path(folder), '--loadup x.txt', False, 0, False, True))
            # A name Explorer leaves unquoted, a parenthesis in it.
            self.assertEqual(opened(0, folder, 'todo(old).txt'), (Path(folder), '--loadup todo(old).txt', False, 0, False, True))
            # An option first: as it is, its input and its output its own.
            self.assertEqual(opened(3, REPO, '--batch', 'x'), (REPO, '--loadup --batch x', False, 3, True, False))

    @unittest.skipUnless(os.name == 'nt', "cmd.exe's own rules")
    def test_a_second_session_starts_while_the_first_holds_its_log(self):
        with tempfile.TemporaryDirectory() as folder:
            env = self.launcher(folder, 0, sleep=4)
            logs = Path(folder, 'romacs')
            first = subprocess.Popen(['cmd', '/c', str(Path(folder) / 'romacs.cmd')], cwd=folder, env=env,
                                     stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            end = time.monotonic() + 30
            while not ((logs / 'console.log').exists() and 'args:' in (logs / 'console.log').read_text()) and time.monotonic() < end:
                time.sleep(0.05)
            second = subprocess.run(['cmd', '/c', str(Path(folder) / 'romacs.cmd'), 'x.txt'], cwd=folder, env=env,
                                    capture_output=True, text=True, check=False)
            first.communicate(timeout=60)
            self.assertEqual((first.returncode, second.returncode), (0, 0))
            self.assertIn('args:--loadup x.txt', (logs / 'console-2.log').read_text())
            self.assertIn('args:--loadup\n', (logs / 'console.log').read_text().replace('\r', ''))

    @unittest.skipUnless(os.name == 'nt', "cmd.exe's own rules")
    def test_sessions_started_at_once_each_take_a_log_of_their_own(self):
        with tempfile.TemporaryDirectory() as folder:
            env = self.launcher(folder, 0, sleep=3)
            started = [subprocess.Popen(['cmd', '/c', str(Path(folder) / 'romacs.cmd'), f'f{n}.txt'], cwd=folder, env=env,
                                        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                       for n in range(3)]
            for process in started:
                process.communicate(timeout=60)
            logs = Path(folder, 'romacs')
            said = sorted(line for name in ('console.log', 'console-2.log', 'console-3.log')
                          for line in (logs / name).read_text().split('\n') if line.startswith('args:'))
            self.assertEqual([process.returncode for process in started], [0, 0, 0])
            self.assertEqual(said, [f'args:--loadup f{n}.txt' for n in range(3)])

    @unittest.skipUnless(os.name == 'nt', "cmd.exe's own rules")
    def test_with_no_log_to_take_the_editor_writes_to_the_console(self):
        with tempfile.TemporaryDirectory() as folder:
            env = self.launcher(folder, 0)
            Path(folder, 'romacs').write_text('a file where the folder of logs would be')
            ran = subprocess.run(['cmd', '/c', str(Path(folder) / 'romacs.cmd'), 'x.txt'], cwd=folder, env=env,
                                 capture_output=True, text=True, check=False)
            self.assertEqual(ran.returncode, 0)
            self.assertIn('args:--loadup x.txt', ran.stdout)

    def test_the_import_tables_are_read_as_windows_reads_them(self):
        for wide in (True, False):
            direct, delayed = tool.pe_imports(pe([('KERNEL32.dll', ['GetLastError', '#7']), ('kernel32.dll', ['Sleep'])],
                                                 [('USER32.dll', ['MessageBoxW'])], wide=wide))
            self.assertEqual(direct, {'kernel32.dll': ['GetLastError', '#7', 'Sleep']})
            self.assertEqual(delayed, {'user32.dll': ['MessageBoxW']})
        self.assertEqual(tool.pe_imports(pe()), ({}, {}))

    def test_a_program_with_the_hybrid_runtime_is_taken_and_said_so(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in tool.PROGRAMS:
                (root / name).write_bytes(pe(HYBRID, [('dwmapi.dll', ['DwmFlush'])]))
            verified(root)
            report = tool.copy_programs(root / 'stage', root)
            self.assertEqual(sorted(path.name for path in (root / 'stage/bin').iterdir()), sorted(tool.PROGRAMS))
            self.assertTrue(all((root / 'stage/bin' / name).read_bytes() == (root / name).read_bytes() for name in tool.PROGRAMS))
        self.assertEqual(len(report), 3 * len(tool.PROGRAMS))
        self.assertIn('hybrid C runtime', report[0])
        self.assertIn('4 functions from api-ms-win-crt-heap-l1-1-0.dll, api-ms-win-crt-runtime-l1-1-0.dll', report[0])
        self.assertEqual(report[1], '  imports: api-ms-win-core-synch-l1-2-0.dll, api-ms-win-crt-heap-l1-1-0.dll, '
                                    'api-ms-win-crt-runtime-l1-1-0.dll, kernel32.dll')
        self.assertEqual(report[2], '  delay-loaded: dwmapi.dll')

    def test_a_program_without_the_hybrid_runtime_is_refused_and_nothing_made(self):
        # The one wrong program among right ones, direct or delay-loaded; each with what its message must say.
        visual = "a Visual C++ runtime DLL, which a user would have to install"
        for imports, delayed, said in (
                ([('KERNEL32.dll', ['GetLastError'])], [], "no import of the Universal CRT: Microsoft's whole runtime is linked in"),
                (HYBRID + [('VCRUNTIME140.dll', ['memcpy'])], [], f'vcruntime140.dll: {visual}'),
                (HYBRID + [('VCRUNTIME140.dll', ['memcpy'])], [], "built without .cargo/config.toml's Windows flags: RUSTFLAGS"),
                (HYBRID + [('VCRUNTIME140_1.dll', ['__CxxFrameHandler4'])], [], f'vcruntime140_1.dll: {visual}'),
                (HYBRID, [('MSVCP140.dll', ['?_Xlength_error@std@@YAXPEBD@Z'])], f'msvcp140.dll (delay-loaded): {visual}'),
                (HYBRID + [('msvcp140_atomic_wait.dll', ['#1'])], [], f'msvcp140_atomic_wait.dll: {visual}'),
                (HYBRID + [('concrt140.dll', ['#1']), ('vcomp140.dll', ['#1'])], [], f'vcomp140.dll: {visual}'),
                (HYBRID + [('msvcr120.dll', ['#1'])], [], f'msvcr120.dll: {visual}'),
                (HYBRID + [('VCRUNTIME140D.dll', ['memcpy'])], [], "vcruntime140d.dll: Microsoft's debug runtime"),
                (HYBRID + [('vcruntime140_threadsd.dll', ['#1'])], [], "vcruntime140_threadsd.dll: Microsoft's debug runtime"),
                (HYBRID + [('msvcp140d_atomic_wait.dll', ['#1'])], [], "msvcp140d_atomic_wait.dll: Microsoft's debug runtime"),
                ([('KERNEL32.dll', ['GetLastError']), ('ucrtbased.dll', ['malloc'])], [], "ucrtbased.dll: Microsoft's debug runtime"),
                (HYBRID + [('msvcrt.dll', ['printf'])], [], 'msvcrt.dll: a second C runtime'),
                (HYBRID + [('msys-2.0.dll', ['#1']), ('libwinpthread-1.dll', ['#1'])], [], "libwinpthread-1.dll: MSYS2's, Cygwin's or MinGW's"),
                (HYBRID, [('freetype.dll', ['FT_Init_FreeType'])], "freetype.dll (delay-loaded): not on this tool's list of Windows DLLs"),
                (HYBRID + [('ext-ms-win-ntuser-window-l1-1-0.dll', ['#1'])], [], "ext-ms-win-ntuser-window-l1-1-0.dll: not on this tool's list"),
                (HYBRID + [('api-ms-win-made-up.dll', ['#1'])], [], "api-ms-win-made-up.dll: not on this tool's list")):
            with self.subTest(said=said), tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                for name in tool.PROGRAMS:
                    (root / name).write_bytes(pe(imports, delayed) if name == 'romacs-mcp.exe' else pe(HYBRID))
                verified(root)
                with self.assertRaises(SystemExit) as refused:
                    tool.copy_programs(root / 'stage', root)
                self.assertIn(f'romacs-mcp.exe: {said}', str(refused.exception))
                self.assertNotIn('romacs-vm-gui.exe', str(refused.exception))
                self.assertFalse((root / 'stage').exists())

    def test_every_program_s_reasons_are_given_at_once(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'romacs-vm-gui.exe').write_bytes(pe([('KERNEL32.dll', ['GetLastError'])]))
            (root / 'romacs-mcp.exe').write_bytes(pe(HYBRID, machine=0x14c))
            with self.assertRaises(SystemExit) as refused:
                tool.checked(root)
        said = str(refused.exception)
        self.assertIn('romacs-vm-gui.exe: no import of the Universal CRT', said)
        self.assertIn(f'romacs-agent-host.exe: not in {root}', said)
        self.assertIn('romacs-mcp.exe: made for machine 0x014c, not x86-64', said)

    def test_a_program_whose_dispatch_was_not_verified_is_refused(self):
        # tools/build-release-windows.ps1 writes the stamp only once the engine's machine code was read and passed.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in tool.PROGRAMS:
                (root / name).write_bytes(pe(HYBRID))
            for stamp, said in ((None, 'its dispatch was never verified'),
                                ('sha256 ' + '0' * 64 + '\n', 'not the program whose dispatch was verified'),
                                ('passed\n', 'does not begin with the program')):
                with self.subTest(said=said):
                    (root / tool.DISPATCH).unlink(missing_ok=True)
                    if stamp is not None:
                        (root / tool.DISPATCH).write_text(stamp, encoding='utf-8')
                    with self.assertRaises(SystemExit) as refused:
                        tool.copy_programs(root / 'stage', root)
                    self.assertIn(f'romacs-vm-gui.exe: {"its dispatch was never verified" if stamp is None else ""}', str(refused.exception))
                    self.assertIn(said, str(refused.exception))
                    self.assertFalse((root / 'stage').exists())
            verified(root)
            self.assertEqual(len(tool.checked(root)[1]), 3 * len(tool.PROGRAMS))

    def test_what_is_no_whole_program_is_refused(self):
        for data in (b'', b'not a program', b'MZ' + b'\0' * 0x3e, pe(HYBRID)[:0x420], pe(HYBRID).replace(b'PE\0\0', b'NE\0\0', 1)):
            with self.subTest(data=data[:8]):
                self.assertTrue(tool.contract('x.exe', data)[1][0].startswith('not a program Windows can load: '))
        self.assertEqual(tool.contract('x.dll', pe(HYBRID, kind=0x2022))[1], ['a DLL, not a program'])

    def test_check_says_what_each_program_loads(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in tool.PROGRAMS:
                (root / name).write_bytes(pe(HYBRID))
            verified(root)
            with contextlib.redirect_stdout(io.StringIO()) as said:
                tool.main(['--check', str(root)])
            self.assertEqual(said.getvalue().count('hybrid C runtime'), len(tool.PROGRAMS))
            (root / 'romacs-mcp.exe').write_bytes(pe([('KERNEL32.dll', ['GetLastError'])]))
            with self.assertRaisesRegex(SystemExit, 'romacs-mcp.exe: no import of the Universal CRT'):
                tool.main(['--check', str(root)])

    def test_build_info_names_the_hybrid_runtime(self):
        with tempfile.TemporaryDirectory() as folder:
            stage = Path(folder)
            (stage / 'bin').mkdir()
            (stage / 'bin/romacs-vm-gui.exe').write_bytes(pe(HYBRID))
            answers = {'rev-parse': 'abc\n', 'log': '0\n', '--version': 'rustc 1.96.1\n', 'status': ''}
            with mock.patch.object(tool, 'run', lambda *words: answers[words[1]]):
                tool.build_info(stage, 'NAME', ['romacs-vm-gui.exe: hybrid C runtime ...', '  imports: kernel32.dll'])
            info = (stage / 'BUILD-INFO.txt').read_text(encoding='utf-8').splitlines()
        for line in ('CRT mode: hybrid', 'MSVC compiler runtime: static', 'Universal CRT: Windows system dynamic',
                     'bin/romacs-vm-gui.exe: hybrid C runtime ...', '  imports: kernel32.dll'):
            self.assertIn(line, info)

    def test_a_folder_s_other_programs_and_dlls_are_found(self):
        with tempfile.TemporaryDirectory() as folder:
            stage = Path(folder)
            (stage / 'bin').mkdir()
            (stage / 'bin/romacs-vm-gui.exe').write_bytes(pe(HYBRID))
            (stage / 'share').mkdir()
            (stage / 'share/grammar.dll').write_bytes(pe())
            (stage / 'share/MZ.txt').write_text('MZ is not enough')
            self.assertEqual(tool.loadable(stage), ['bin/romacs-vm-gui.exe', 'share/grammar.dll'])

    @unittest.skipUnless(os.name == 'nt', "Windows's own programs")
    def test_real_programs_are_read_and_held_to_it(self):
        # cmd.exe has both tables, its C runtime all Windows's; python.org's Python is built with the DLL runtime (/MD).
        direct, delayed = tool.pe_imports((Path(os.environ['SystemRoot']) / 'System32/cmd.exe').read_bytes())
        self.assertTrue(direct and delayed)
        self.assertTrue(any(tool.UCRT.fullmatch(name) for name in direct))
        self.assertTrue(all(name.endswith('.dll') and functions for name, functions in {**direct, **delayed}.items()))
        data = Path(sys.executable).read_bytes()
        if 'vcruntime140.dll' not in tool.pe_imports(data)[0]:
            self.skipTest(f'{sys.executable} does not use the DLL runtime')
        self.assertIn("vcruntime140.dll: a Visual C++ runtime DLL, which a user would have to install", tool.contract('python.exe', data)[1])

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
