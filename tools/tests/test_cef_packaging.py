"""The CEF release tools under tools/cef: packing mock binary
distributions into archives tools/install.sh places, the build's dry run,
and the Widevine fetcher on local packages. Offline."""
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import platform
import shutil
import struct
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

CEF = Path(__file__).resolve().parents[1] / 'cef'
INSTALL = CEF.parent / 'install.sh'
spec = importlib.util.spec_from_file_location('cef_widevine', CEF / 'widevine.py')
widevine = importlib.util.module_from_spec(spec)
spec.loader.exec_module(widevine)
# Google publishes the CDM for x86_64 only, and the fetcher says so.
X86_64 = platform.machine() == 'x86_64'
MANIFEST = {'name': 'WidevineCdm', 'x-cdm-module-versions': '4', 'x-cdm-interface-versions': '10',
            'x-cdm-host-versions': '10,11'}


def run(*argv, env=None, check=True, cwd=None):
    """Run ARGV, returning the finished process."""
    result = subprocess.run([str(arg) for arg in argv], capture_output=True, text=True,
                            env={**os.environ, **(env or {})}, cwd=cwd)
    if check and result.returncode != 0:
        raise AssertionError(f'{argv} exited {result.returncode}: {result.stderr}')
    return result


def scratch(case):
    """A temporary directory removed after CASE."""
    root = Path(tempfile.mkdtemp())
    case.addCleanup(shutil.rmtree, root, True)
    return root


def write(path, text='x'):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


def split_tree(root):
    """A mock CEF binary distribution, with what a release drops."""
    for name in ('Release/libcef.so', 'Release/chrome-sandbox', 'Resources/icudtl.dat',
                 'Resources/locales/en-US.pak', 'LICENSE.txt', 'README.txt',
                 'include/cef_app.h', 'cmake/FindCEF.cmake', 'tests/cefsimple/x.cc'):
        write(root / name, name)
    return root


def members(archive):
    with tarfile.open(archive) as tar:
        return sorted(member.name for member in tar.getmembers())


def place(archive, data_home):
    """Run tools/install.sh's own place_cef on ARCHIVE; the placed dir."""
    functions = ''.join(run('sed', '-n', f'/^{name}() {{/,/^}}/p', INSTALL).stdout
                        for name in ('cef_dir_valid', 'place_cef', 'restore_cef'))
    cef_dir = data_home / 'romacs/cef'
    script = (functions + 'warn() { echo "$*" >&2; }\n'
              f'cef_dir={cef_dir}; cef_marker=.romacs-installer-managed; cef_staging=; cef_old=\n'
              'place_cef "$1" && cef_dir_valid "$cef_dir"\n')
    run('bash', '-c', script, 'place', archive)
    return cef_dir


def library():
    """Bytes that pass for an x86-64 ELF shared object."""
    return b'\x7fELF\x02\x01\x01' + bytes(9) + struct.pack('<HH', 3, 62) + bytes(40)


def crx(path, version='4.10.3112.0', lib=None, manifest=None):
    """Write a CRX3 package of a CDM of VERSION to PATH."""
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, 'w') as zipped:
        zipped.writestr('manifest.json', json.dumps({**MANIFEST, 'version': version} if manifest is None else manifest))
        zipped.writestr('LICENSE', 'license')
        zipped.writestr(widevine.LIBRARY, library() if lib is None else lib)
        zipped.writestr('../escape', 'no')
    header = b'\x12\x00signed-header'
    path.write_bytes(b'Cr24' + struct.pack('<II', 3, len(header)) + header + buffer.getvalue())
    return path


class PackageCef(unittest.TestCase):
    def setUp(self):
        self.root = scratch(self)

    def package(self, src, *argv):
        return run(CEF / 'package-cef.sh', *argv, src, self.root / 'out')

    def test_split_distribution_keeps_release_resources_and_license(self):
        src = split_tree(self.root / 'cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_linux64_minimal')
        name = 'cef_binary_158.0.7+g8900448+chromium-158.0.8127.108_linux64_romacs'
        self.package(src, '--name', name)
        archive = self.root / 'out' / f'{name}.tar.xz'
        self.assertEqual({entry.split('/')[1] for entry in members(archive) if '/' in entry},
                         {'Release', 'Resources', 'LICENSE.txt'})
        result = subprocess.run(['sha256sum', '--check', 'SHA256SUMS'], cwd=self.root / 'out',
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        cef_dir = place(archive, self.root / 'data')
        self.assertTrue((cef_dir / 'Release/libcef.so').is_file())
        self.assertTrue((cef_dir / 'LICENSE.txt').is_file())
        self.assertFalse((cef_dir / 'include').exists())

    def test_the_same_files_pack_to_the_same_bytes(self):
        src = split_tree(self.root / 'dist')
        (src / 'Release/chrome-sandbox').chmod(0o4777)
        self.package(src)
        first = (self.root / 'out/dist.tar.xz').read_bytes()
        os.utime(src / 'Release/libcef.so', (1, 1))
        (src / 'Resources/icudtl.dat').chmod(0o600)
        self.package(src)
        with tarfile.open(self.root / 'out/dist.tar.xz') as tar:
            stamps = {(member.mtime, member.uid, member.gid, member.mode & 0o7022) for member in tar.getmembers()}
        self.assertEqual(stamps, {(0, 0, 0, 0)})
        self.assertEqual(hashlib.sha256(first).hexdigest(),
                         hashlib.sha256((self.root / 'out/dist.tar.xz').read_bytes()).hexdigest())

    def test_a_relative_destination_gets_the_archive_and_its_sums(self):
        src = split_tree(self.root / 'dist')
        run(CEF / 'package-cef.sh', 'dist', 'out/', cwd=self.root)
        result = subprocess.run(['sha256sum', '--check', 'SHA256SUMS'], cwd=self.root / 'out',
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(place(self.root / 'out/dist.tar.xz', self.root / 'data').is_dir())
        self.assertTrue(src.is_dir())

    def test_a_flat_runtime_or_a_bundled_cdm_is_refused(self):
        flat = self.root / 'flat'
        for name in ('libcef.so', 'icudtl.dat', 'LICENSE.txt'):
            write(flat / name)
        result = run(CEF / 'package-cef.sh', flat, self.root / 'out', check=False)
        self.assertEqual(result.returncode, 1)
        self.assertIn('no CEF binary distribution', result.stderr)
        for cdm in ('Release/WidevineCdm/manifest.json', 'Resources/libwidevinecdm.so'):
            with self.subTest(cdm):
                src = split_tree(self.root / cdm.replace('/', '-'))
                write(src / cdm)
                result = run(CEF / 'package-cef.sh', src, self.root / 'out', check=False)
                self.assertEqual(result.returncode, 1)
                self.assertIn('never redistributed', result.stderr)
        self.assertEqual(list((self.root / 'out').glob('*.tar.xz')), [])

    def test_refusals_leave_no_archive(self):
        empty = self.root / 'empty'
        empty.mkdir()
        self.assertEqual(run(CEF / 'package-cef.sh', empty, self.root / 'out', check=False).returncode, 1)
        unlicensed = split_tree(self.root / 'unlicensed')
        (unlicensed / 'LICENSE.txt').unlink()
        result = run(CEF / 'package-cef.sh', unlicensed, self.root / 'out', check=False)
        self.assertEqual(result.returncode, 1)
        self.assertIn('LICENSE.txt', result.stderr)
        self.assertEqual(list((self.root / 'out').glob('*.tar.xz')), [])


class BuildCef(unittest.TestCase):
    def test_dry_run_names_the_pin_and_the_codec_arguments(self):
        work = scratch(self) / 'build'
        out = run(CEF / 'build-cef.sh', '--dry-run', '--work-dir', work,
                  env={'ROMACS_CEF_GN_EXTRA': 'dcheck_always_on=false'}).stdout
        for needed in ('proprietary_codecs=true', 'ffmpeg_branding=Chrome', 'enable_platform_hevc=true',
                       'enable_hevc_parser_and_hw_decoder=true', 'use_vaapi=true', 'enable_widevine=true',
                       'is_official_build=true', 'dcheck_always_on=false', '--branch=8127',
                       '--checkout=8900448', '--x64-build', '--minimal-distrib', '--with-pgo-profiles',
                       '--force-build',
                       'preflight: arch'):
            self.assertIn(needed, out)
        self.assertFalse(work.exists())

    def test_a_bad_pin_or_a_work_dir_with_spaces_is_refused(self):
        for argv in (('--checkout', 'main'), ('--work-dir', '/tmp/cef build')):
            with self.subTest(argv):
                self.assertEqual(run(CEF / 'build-cef.sh', '--dry-run', *argv, check=False).returncode, 1)


@unittest.skipUnless(X86_64, 'the fetcher refuses hosts other than x86_64')
class FetchWidevine(unittest.TestCase):
    def setUp(self):
        self.root = scratch(self)

    def test_dry_run_touches_nothing(self):
        out = run(CEF / 'fetch-widevine.sh', '--dry-run', env={'XDG_DATA_HOME': str(self.root)}).stdout
        self.assertIn(str(self.root / 'romacs/widevine'), out)
        self.assertIn('update.googleapis.com', out)
        self.assertEqual(list(self.root.iterdir()), [])

    def files(self, dest):
        return sorted(str(path.relative_to(dest)) for path in dest.rglob('*') if path.is_file())

    def test_a_package_is_unpacked_in_chromiums_layout_and_replaced(self):
        dest = self.root / 'data/romacs/widevine'
        dest.mkdir(parents=True)
        run(CEF / 'fetch-widevine.sh', '--crx', crx(self.root / 'cdm.crx3'), '--dest', f'{dest}/')
        expected = ['.romacs-widevine-managed', 'LICENSE', widevine.LIBRARY, 'manifest.json']
        self.assertEqual(self.files(dest), expected)
        self.assertTrue(os.access(dest / widevine.LIBRARY, os.X_OK))
        write(dest / 'stale', 'old')
        run(CEF / 'fetch-widevine.sh', '--crx', crx(self.root / 'new.crx3', version='4.10.3200.0'), '--dest', dest)
        self.assertEqual(self.files(dest), expected)
        self.assertEqual(json.loads((dest / 'manifest.json').read_text())['version'], '4.10.3200.0')
        self.assertEqual(sorted(path.name for path in dest.parent.iterdir()), ['widevine'])

    def test_a_directory_not_ours_is_never_replaced(self):
        dest = self.root / 'mine'
        write(dest / 'notes.txt', 'keep')
        for argv in (('--dry-run',), ('--crx', crx(self.root / 'cdm.crx3'))):
            with self.subTest(argv):
                result = run(CEF / 'fetch-widevine.sh', *argv, '--dest', dest, check=False)
                self.assertEqual(result.returncode, 1)
                self.assertIn('.romacs-widevine-managed', result.stderr)
                self.assertEqual(self.files(dest), ['notes.txt'])

    def test_a_package_without_an_x64_library_or_manifest_changes_nothing(self):
        dest = self.root / 'widevine'
        write(dest / '.romacs-widevine-managed', '')
        write(dest / 'manifest.json', 'old')
        packages = {'library': crx(self.root / 'lib.crx3', lib=b'MZ'),
                    'array': crx(self.root / 'array.crx3', manifest=[{'version': '4.10.3112.0'}]),
                    'fields': crx(self.root / 'fields.crx3', manifest={'version': '4.10.3112.0'})}
        for kind, package in packages.items():
            with self.subTest(kind):
                result = run(CEF / 'fetch-widevine.sh', '--crx', package, '--dest', dest, check=False)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(self.files(dest), ['.romacs-widevine-managed', 'manifest.json'])
                self.assertEqual(sorted(path.name for path in self.root.iterdir() if path.is_dir()), ['widevine'])

    def test_a_failed_swap_puts_the_old_cdm_back(self):
        dest = self.root / 'widevine'
        write(dest / '.romacs-widevine-managed', '')
        write(dest / 'manifest.json', 'old')
        shims = self.root / 'bin'
        # An mv that fails to publish the new CDM, after the old moved aside.
        write(shims / 'mv', f'#!/bin/sh\ncase "$3" in */cdm) exit 1 ;; esac\nexec {shutil.which("mv")} "$@"\n')
        (shims / 'mv').chmod(0o755)
        result = run(CEF / 'fetch-widevine.sh', '--crx', crx(self.root / 'cdm.crx3'), '--dest', dest,
                     env={'PATH': f'{shims}:{os.environ["PATH"]}'}, check=False)
        self.assertEqual(result.returncode, 1)
        self.assertIn('could not place', result.stderr)
        self.assertEqual((dest / 'manifest.json').read_text(), 'old')
        self.assertEqual(sorted(path.name for path in self.root.iterdir()), ['bin', 'cdm.crx3', 'widevine'])



class WidevineUpdate(unittest.TestCase):
    """The update service's request and answer, on every architecture."""

    def answer(self, codebases, name='cdm.crx3', digest='ab' * 32, version='4.10.3112.0'):
        return json.dumps({'response': {'app': [{'appid': widevine.APP_ID, 'updatecheck': {
            'status': 'ok', 'urls': {'url': [{'codebase': base} for base in codebases]},
            'manifest': {'version': version, 'packages': {'package': [{'name': name, 'hash_sha256': digest}]}}}}]}})

    def test_the_update_answer_gives_an_https_google_package(self):
        answer = self.answer(['http://dl.google.com/c/', 'https://evil.example/c/', 'https://edgedl.me.gvt1.com/c/'])
        self.assertEqual(widevine.parse(")]}'\n" + answer),
                         ('4.10.3112.0', 'https://edgedl.me.gvt1.com/c/cdm.crx3', 'ab' * 32))

    def test_spoofed_hosts_are_refused(self):
        for base in ('https://example.org/#dl.google.com/', 'https://example.org/dl.google.com/',
                     'https://dl.google.com.evil.org/c/', 'https://evil.org?dl.google.com/',
                     'https://user@dl.google.com/c/', 'https://dl.google.com:8443/c/',
                     'https://dl.google.com/c /', 'https://evilgoogle.com/c/', 'ftp://dl.google.com/c/'):
            with self.subTest(base), self.assertRaises(widevine.Refused):
                widevine.parse(self.answer([base]))

    def test_bad_names_digests_and_versions_are_refused(self):
        base = ['https://dl.google.com/c/']
        for answer in (self.answer(base, name='../x.crx3'), self.answer(base, name='a/b.crx3'),
                       self.answer(base, name='..crx3'), self.answer(base, name='x.sh'),
                       self.answer(base, digest='zz' * 32), self.answer(base, digest='ab'),
                       self.answer(base, version='4.10; rm'), self.answer(base, digest=None)):
            with self.subTest(answer), self.assertRaises(widevine.Refused):
                widevine.parse(answer)

    def test_a_service_without_an_update_is_refused(self):
        with self.assertRaises(widevine.Refused):
            widevine.parse(json.dumps({'response': {'app': [{'appid': widevine.APP_ID,
                                                             'updatecheck': {'status': 'noupdate'}}]}}))

    def test_the_request_asks_for_the_linux_x64_component(self):
        body = widevine.request('158.0.8127.108')['request']
        self.assertEqual((body['@os'], body['arch'], body['acceptformat']), ('linux', 'x64', 'crx3'))
        self.assertEqual(body['app'][0]['appid'], 'oimompecagnajdejgnnjijobebaeigek')


if __name__ == '__main__':
    unittest.main()
