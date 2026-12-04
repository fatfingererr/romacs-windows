"""The curl installer against a local release: verification, replacement,
removal, refusals, multi-distro package selection, terminal styling, and
CEF runtime setup under a private HOME."""
import hashlib
import fcntl
import io
import os
from pathlib import Path
import pty
import select
import subprocess
import tarfile
import tempfile
import termios
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'install.sh'
NAME = 'romacs-x86_64-linux'
# Stands in for the binary: records its arguments and succeeds.
STUB = '#!/bin/sh\nprintf "%s\\n" "$*" >>"$HOME/romacs-calls"\n'
CORE_LIBS = (
    'libfontconfig.so.1', 'libfreetype.so.6', 'libz.so.1', 'libwayland-client.so.0',
    'libxkbcommon.so.0', 'libvulkan.so.1', 'libX11.so.6', 'libX11-xcb.so.1',
    'libxcb.so.1', 'libXi.so.6', 'libxkbcommon-x11.so.0',
)
CEF_LIBS = (
    'libnss3.so', 'libnspr4.so', 'libatk-1.0.so.0', 'libatk-bridge-2.0.so.0',
    'libcups.so.2', 'libdrm.so.2', 'libgbm.so.1', 'libasound.so.2',
    'libdbus-1.so.3', 'libXcomposite.so.1', 'libXdamage.so.1', 'libXfixes.so.3',
    'libXrandr.so.2', 'libpango-1.0.so.0', 'libcairo.so.2', 'libatspi.so.0',
)


def release(root, damaged=False):
    """Write a release under ROOT/latest/download and return ROOT."""
    tree = root / 'tree' / NAME
    (tree / 'bin').mkdir(parents=True)
    (tree / 'bin/romacs').write_text(STUB)
    (tree / 'bin/romacs').chmod(0o755)
    for path in ('share/applications/romacs.desktop', 'share/icons/hicolor/scalable/apps/romacs.svg'):
        (tree / path).parent.mkdir(parents=True)
        (tree / path).write_text('Exec=romacs %F\n')
    out = root / 'latest/download'
    out.mkdir(parents=True)
    archive = out / f'{NAME}.tar.gz'
    with tarfile.open(archive, 'w:gz') as tar:
        tar.add(tree, arcname=NAME)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (out / 'SHA256SUMS').write_text(f'{digest}  {NAME}.tar.gz\n')
    if damaged:
        archive.write_bytes(archive.read_bytes()[:64])
    return root


def cef_archive(root, layout='split', name='cef_mock.tar.gz'):
    """Build a mock CEF tarball (split or flat) and return (path, sha256)."""
    stage = root / f'cef-src-{layout}'
    if layout == 'split':
        top = stage / 'cef_binary_158.0.7_linux64_minimal'
        (top / 'Release').mkdir(parents=True)
        (top / 'Resources').mkdir(parents=True)
        (top / 'Release/libcef.so').write_bytes(b'fake-libcef')
        (top / 'Resources/icudtl.dat').write_bytes(b'fake-icu')
        (top / 'LICENSE.txt').write_text('BSD-3-Clause\n')
        (top / 'CMakeLists.txt').write_text('# excluded from split runtime\n')
        add_target, arcname = top, top.name
    else:
        top = stage / 'cef-flat'
        top.mkdir(parents=True)
        (top / 'libcef.so').write_bytes(b'fake-libcef')
        (top / 'icudtl.dat').write_bytes(b'fake-icu')
        add_target, arcname = top, top.name
    archive = root / name
    with tarfile.open(archive, 'w:gz') as tar:
        tar.add(add_target, arcname=arcname)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    return archive, digest


def truncated_cef_tar(root):
    """An uncompressed CEF tarball cut inside its last member: tar fails
    after a valid runtime is already on disk.  Return (path, sha256)."""
    archive = root / 'cef-truncated.tar'
    top = 'cef_binary_truncated'

    def add(tar, name, data=None):
        info = tarfile.TarInfo(name)
        if data is None:
            info.type = tarfile.DIRTYPE
            info.mode = 0o755
            tar.addfile(info)
        else:
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))

    with tarfile.open(archive, 'w', format=tarfile.GNU_FORMAT) as tar:
        add(tar, top)
        add(tar, f'{top}/Release')
        add(tar, f'{top}/Release/libcef.so', b'fake-libcef')
        add(tar, f'{top}/Resources')
        add(tar, f'{top}/Resources/icudtl.dat', b'fake-icu')
        add(tar, f'{top}/filler', os.urandom(256 * 1024))
    data = archive.read_bytes()
    archive.write_bytes(data[:len(data) - 128 * 1024])
    return archive, hashlib.sha256(archive.read_bytes()).hexdigest()


def make_ldconfig_stub(path, present_libs):
    """Write an executable ldconfig stub that prints PRESENT_LIBS for -p."""
    lines = '\n'.join(f'\t{lib} (libc6,x86-64) => /usr/lib/{lib}' for lib in present_libs)
    path.write_text(f'#!/bin/sh\ncat <<\'EOF\'\n{lines}\nEOF\n')
    path.chmod(0o755)
    return path


def make_os_release(path, content):
    path.write_text(content)
    return path


class InstallTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.home = self.root / 'my home'
        self.home.mkdir()
        self.prefix = self.home / '.local/opt' / NAME

    def run_script(self, *args, releases=None, path=None, env_extra=None):
        environment = {
            'HOME': str(self.home),
            'PATH': path or os.environ['PATH'],
            'TMPDIR': str(self.root),
            'ROMACS_RELEASES': f'file://{releases or self.good}',
        }
        if env_extra:
            environment.update(env_extra)
        # A new session has no controlling terminal, so no prompt can
        # reach the runner's /dev/tty.
        return subprocess.run(
            ['bash', '-s', '--', *args],
            input=SCRIPT.read_bytes(),
            env=environment,
            capture_output=True,
            cwd=self.root,
            start_new_session=True,
        )

    def run_script_pty(self, *args, env_extra=None):
        """Run install.sh with stdout/stderr attached to a real PTY."""
        master, slave = pty.openpty()
        environment = {
            'HOME': str(self.home),
            'PATH': os.environ['PATH'],
            'TMPDIR': str(self.root),
            'TERM': 'xterm-256color',
            'ROMACS_RELEASES': f'file://{self.good}',
        }
        if env_extra:
            environment.update(env_extra)
        proc = subprocess.Popen(
            ['bash', str(SCRIPT), *args],
            stdin=subprocess.DEVNULL,
            stdout=slave,
            stderr=slave,
            env=environment,
            close_fds=True,
            cwd=self.root,
            start_new_session=True,
        )
        os.close(slave)
        chunks = []
        try:
            while True:
                ready, _, _ = select.select([master], [], [], 0.2)
                if ready:
                    try:
                        data = os.read(master, 4096)
                    except OSError:
                        break
                    if not data:
                        break
                    chunks.append(data)
                elif proc.poll() is not None:
                    break
        finally:
            os.close(master)
        proc.wait(timeout=15)
        return proc.returncode, b''.join(chunks)

    @property
    def good(self):
        path = self.root / 'good'
        return path if path.exists() else release(path)

    def test_installs_links_and_runs_nothing(self):
        # Downloading, checking and unpacking is all: the first start
        # prepares the startup image and the Lisp compiles in the background.
        for args in ((), ('--no-compile',)):
            run = self.run_script(*args)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertEqual((self.home / '.local/bin/romacs').resolve(), self.prefix / 'bin/romacs')
            self.assertTrue((self.home / '.local/share/applications/romacs.desktop').exists())
            self.assertFalse((self.home / 'romacs-calls').exists(), 'the installer ran the binary')
        entry = (self.home / '.local/share/applications/romacs.desktop').read_text()
        self.assertEqual(entry, f'Exec="{self.home}/.local/bin/romacs" %F\n')

    def test_agents_sessions_move_to_their_store_at_install(self):
        # An earlier release's agent sessions: moved to their SQLite store
        # by the new binary, once, before any Romacs starts.
        (self.home / '.local/state/romacs/agents').mkdir(parents=True)
        run = self.run_script()
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual((self.home / 'romacs-calls').read_text(),
                         '--batch -l romacs-agent -f romacs-agent-events-migrate-batch\n')

    def test_a_reinstall_leaves_nothing_of_the_old_tree(self):
        self.run_script('--no-compile')
        (self.prefix / 'stale').write_text('old\n')
        self.assertEqual(self.run_script('--no-compile').returncode, 0)
        self.assertFalse((self.prefix / 'stale').exists())
        self.assertEqual(sorted(p.name for p in self.prefix.parent.iterdir()), [NAME])

    def test_a_damaged_download_changes_nothing(self):
        self.run_script('--no-compile')
        (self.prefix / 'kept').write_text('still here\n')
        run = self.run_script('--no-compile', releases=release(self.root / 'bad', damaged=True))
        self.assertEqual(run.returncode, 1)
        self.assertIn(b'nothing was installed', run.stderr)
        self.assertTrue((self.prefix / 'kept').exists())

    def test_a_failed_placement_restores_the_old_tree(self):
        self.run_script('--no-compile')
        (self.prefix / 'kept').write_text('still here\n')
        stubs = self.root / 'stubs'
        stubs.mkdir()
        (stubs / 'mv').write_text(f'#!/bin/sh\ncase "$1" in *.romacs-new*/{NAME}) exit 1 ;; esac\n'
                                  'exec /usr/bin/mv "$@"\n')
        (stubs / 'mv').chmod(0o755)
        run = self.run_script('--no-compile', path=f'{stubs}:{os.environ["PATH"]}')
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertTrue((self.prefix / 'kept').exists())
        self.assertEqual(sorted(p.name for p in self.prefix.parent.iterdir()), [NAME])

    def test_a_foreign_launcher_is_left_alone(self):
        launcher = self.home / '.local/bin/romacs'
        launcher.parent.mkdir(parents=True)
        launcher.write_text('mine\n')
        run = self.run_script('--no-compile')
        self.assertEqual(run.returncode, 1)
        self.assertIn(b'already exists', run.stderr)
        self.assertEqual(self.run_script('--uninstall').returncode, 0)
        self.assertEqual(launcher.read_text(), 'mine\n')

    def test_uninstall_removes_only_what_it_placed(self):
        self.run_script('--no-compile')
        init = self.home / '.config/romacs/init.el'
        init.parent.mkdir(parents=True)
        init.write_text(';; mine\n')
        self.assertEqual(self.run_script('--uninstall').returncode, 0)
        self.assertFalse(self.prefix.exists())
        self.assertFalse((self.home / '.local/bin/romacs').is_symlink())
        self.assertFalse((self.home / '.local/share/applications/romacs.desktop').exists())
        self.assertTrue(init.exists())

    def test_an_unknown_argument_refuses_before_any_work(self):
        run = self.run_script('--nope')
        self.assertEqual(run.returncode, 1)
        self.assertFalse((self.home / '.local').exists())

    def test_distro_package_commands_and_vulkan_advice(self):
        cases = [
            ('arch', 'ID=arch\nPRETTY_NAME="Arch Linux"\n',
             'sudo pacman -S --needed fontconfig freetype2', 'vulkan-radeon'),
            ('arch-like', 'ID=omarchy\nID_LIKE=arch\nPRETTY_NAME="Omarchy"\n',
             'sudo pacman -S --needed fontconfig freetype2', 'vulkan-radeon'),
            ('debian', 'ID=ubuntu\nID_LIKE=debian\nPRETTY_NAME="Ubuntu 24.04 LTS"\n',
             'sudo apt-get update && sudo apt-get install -y libfontconfig1', 'mesa-vulkan-drivers'),
            ('fedora', 'ID=fedora\nPRETTY_NAME="Fedora Linux 42"\n',
             'sudo dnf install -y fontconfig freetype', 'dnf install mesa-vulkan-drivers'),
            ('rhel-like', 'ID=rocky\nID_LIKE="rhel centos fedora"\nPRETTY_NAME="Rocky Linux 9"\n',
             'sudo dnf install -y fontconfig freetype', 'dnf install mesa-vulkan-drivers'),
            ('opensuse', 'ID=opensuse-tumbleweed\nID_LIKE="opensuse suse"\nPRETTY_NAME="openSUSE Tumbleweed"\n',
             'sudo zypper --non-interactive install fontconfig libfreetype6', 'libvulkan_radeon'),
            ('void', 'ID=void\nPRETTY_NAME="Void Linux"\n',
             'sudo xbps-install -Sy fontconfig freetype', 'mesa-vulkan-radeon'),
        ]
        empty_ldconfig = make_ldconfig_stub(self.root / 'ldconfig-empty', ())
        full_ldconfig = make_ldconfig_stub(self.root / 'ldconfig-full', CORE_LIBS + CEF_LIBS)
        icd_dir = self.root / 'empty-icd'
        icd_dir.mkdir()
        (icd_dir / 'lvp_icd.x86_64.json').write_text('{}')

        for label, os_rel_text, expected_pkg_cmd, expected_gpu_hint in cases:
            with self.subTest(distro=label):
                os_rel = make_os_release(self.root / f'os-release-{label}', os_rel_text)
                # Missing core libraries -> prints distro-specific install command.
                missing = self.run_script(
                    '--no-cef',
                    env_extra={
                        'ROMACS_OS_RELEASE': str(os_rel),
                        'ROMACS_LDCONFIG': str(empty_ldconfig),
                        'ROMACS_CEF_SEARCH_PATH': str(self.root / 'no-cef'),
                    },
                )
                self.assertEqual(missing.returncode, 1)
                self.assertIn(expected_pkg_cmd.encode(), missing.stderr)

                # All core libraries present + only lavapipe ICD -> distro Vulkan advice.
                ok = self.run_script(
                    '--no-cef',
                    env_extra={
                        'ROMACS_OS_RELEASE': str(os_rel),
                        'ROMACS_LDCONFIG': str(full_ldconfig),
                        'ROMACS_VULKAN_ICD_DIR': str(icd_dir),
                        'ROMACS_CEF_SEARCH_PATH': str(self.root / 'no-cef'),
                    },
                )
                self.assertEqual(ok.returncode, 0, ok.stderr)
                self.assertIn(expected_gpu_hint.encode(), ok.stderr)

    def test_no_color_and_non_tty_formatting(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        extra = {
            'ROMACS_LDCONFIG': str(ldconfig),
            'ROMACS_CEF_SEARCH_PATH': str(self.root / 'no-cef'),
        }
        # Non-TTY stdout/stderr: zero ANSI escape codes, has banner & cheatsheet.
        piped = self.run_script('--no-cef', env_extra=extra)
        self.assertEqual(piped.returncode, 0, piped.stderr)
        self.assertNotIn(b'\x1b', piped.stdout)
        self.assertNotIn(b'\x1b', piped.stderr)
        self.assertIn(b'C-x w o', piped.stdout)
        self.assertIn(b'C-x C-a', piped.stdout)

        # Real PTY without NO_COLOR -> emits ANSI escapes.
        rc_color, out_color = self.run_script_pty('--no-cef', env_extra=extra)
        self.assertEqual(rc_color, 0, out_color)
        self.assertIn(b'\x1b[', out_color)

        # Real PTY with NO_COLOR=1 -> zero ANSI escapes.
        rc_plain, out_plain = self.run_script_pty('--no-cef', env_extra={**extra, 'NO_COLOR': '1'})
        self.assertEqual(rc_plain, 0, out_plain)
        self.assertNotIn(b'\x1b', out_plain)

    def test_existing_cef_detection_flat_and_split(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        bad_dir = self.root / 'cef-incomplete'
        bad_dir.mkdir()
        (bad_dir / 'libcef.so').write_bytes(b'only-lib')

        flat_dir = self.root / 'cef-flat'
        flat_dir.mkdir()
        (flat_dir / 'libcef.so').write_bytes(b'lib')
        (flat_dir / 'icudtl.dat').write_bytes(b'icu')

        split_dir = self.root / 'cef-split'
        (split_dir / 'Release').mkdir(parents=True)
        (split_dir / 'Resources').mkdir(parents=True)
        (split_dir / 'Release/libcef.so').write_bytes(b'lib')
        (split_dir / 'Resources/icudtl.dat').write_bytes(b'icu')

        for label, cef_dir in (('flat', flat_dir), ('split', split_dir)):
            with self.subTest(layout=label):
                run = self.run_script(
                    env_extra={
                        'ROMACS_LDCONFIG': str(ldconfig),
                        'ROMACS_CEF_SEARCH_PATH': f'{bad_dir}:{cef_dir}',
                    },
                )
                self.assertEqual(run.returncode, 0, run.stderr)
                self.assertIn(f'CEF runtime found at {cef_dir}'.encode(), run.stdout)

    def test_no_cef_flag_and_noninteractive_skip(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        xdg_data = self.root / 'xdg-data'
        cef_target = xdg_data / 'romacs/cef'
        base_env = {
            'XDG_DATA_HOME': str(xdg_data),
            'ROMACS_LDCONFIG': str(ldconfig),
            'ROMACS_CEF_SEARCH_PATH': str(cef_target),
            'ROMACS_CEF_URL': 'file:///nonexistent/should-not-download.tar.gz',
        }
        # --no-cef skips even with --yes.
        run = self.run_script('--yes', '--no-cef', env_extra=base_env)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertFalse(cef_target.exists())
        self.assertIn(b'Skipping CEF browser runtime (--no-cef)', run.stdout)

        # Non-interactive without --with-cef or --yes also skips cleanly.
        run_auto = self.run_script(env_extra=base_env)
        self.assertEqual(run_auto.returncode, 0, run_auto.stderr)
        self.assertFalse(cef_target.exists())
        self.assertIn(b'Skipping CEF browser runtime', run_auto.stdout)

    def test_with_cef_installs_split_and_flat_tarballs_with_sha256(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        os_rel = make_os_release(self.root / 'os-deb', 'ID=debian\nPRETTY_NAME="Debian 13"\n')

        # Split layout tarball
        split_tar, split_sha = cef_archive(self.root, layout='split', name='cef-split.tar.gz')
        xdg_split = self.root / 'xdg-split'
        cef_split = xdg_split / 'romacs/cef'
        run = self.run_script(
            '--with-cef',
            env_extra={
                'XDG_DATA_HOME': str(xdg_split),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_split),
                'ROMACS_CEF_URL': f'file://{split_tar}',
                'ROMACS_CEF_SHA256': split_sha,
            },
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertTrue((cef_split / 'Release/libcef.so').is_file())
        self.assertTrue((cef_split / 'Resources/icudtl.dat').is_file())
        self.assertTrue((cef_split / 'LICENSE.txt').is_file())
        self.assertFalse((cef_split / 'CMakeLists.txt').exists())
        self.assertIn(f'CEF runtime installed at {cef_split}'.encode(), run.stdout)

        # Flat layout tarball
        flat_tar, flat_sha = cef_archive(self.root, layout='flat', name='cef-flat.tar.gz')
        xdg_flat = self.root / 'xdg-flat'
        cef_flat = xdg_flat / 'romacs/cef'
        run_flat = self.run_script(
            '--with-cef',
            env_extra={
                'XDG_DATA_HOME': str(xdg_flat),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_flat),
                'ROMACS_CEF_URL': f'file://{flat_tar}',
                'ROMACS_CEF_SHA256': flat_sha,
            },
        )
        self.assertEqual(run_flat.returncode, 0, run_flat.stderr)
        self.assertTrue((cef_flat / 'libcef.so').is_file())
        self.assertTrue((cef_flat / 'icudtl.dat').is_file())

    def test_with_cef_rejects_sha256_mismatch(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        os_rel = make_os_release(self.root / 'os-fed', 'ID=fedora\nPRETTY_NAME="Fedora 42"\n')
        archive, _ = cef_archive(self.root, layout='split', name='cef-bad.tar.gz')
        xdg_data = self.root / 'xdg-bad'
        cef_target = xdg_data / 'romacs/cef'
        run = self.run_script(
            '--with-cef',
            env_extra={
                'XDG_DATA_HOME': str(xdg_data),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_target),
                'ROMACS_CEF_URL': f'file://{archive}',
                'ROMACS_CEF_SHA256': '0' * 64,
            },
        )
        # CEF is optional: Romacs stays installed, nothing is published.
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertTrue((self.prefix / 'bin/romacs').is_file())
        self.assertIn(b'SHA-256', run.stderr)
        self.assertIn(b'CEF was not installed', run.stderr)
        self.assertFalse(cef_target.exists())

    def test_interactive_cef_prompt_defaults_yes_and_respects_no(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        os_rel = make_os_release(self.root / 'os-deb', 'ID=debian\nPRETTY_NAME="Debian 13"\n')
        archive, sha = cef_archive(self.root, layout='split', name='cef-prompt.tar.gz')

        # Answering 'n' declines CEF install.
        tty_no = self.root / 'tty-no'
        tty_no.write_text('n\n')
        xdg_no = self.root / 'xdg-no'
        cef_no = xdg_no / 'romacs/cef'
        run_no = self.run_script(
            env_extra={
                'XDG_DATA_HOME': str(xdg_no),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_no),
                'ROMACS_CEF_URL': f'file://{archive}',
                'ROMACS_CEF_SHA256': sha,
                'ROMACS_TTY': str(tty_no),
            },
        )
        self.assertEqual(run_no.returncode, 0, run_no.stderr)
        self.assertIn(b'Install CEF runtime for the built-in browser (C-x w)? [Y/n]', run_no.stderr)
        self.assertFalse(cef_no.exists())

        # Empty Enter defaults to yes and installs CEF.
        tty_enter = self.root / 'tty-enter'
        tty_enter.write_text('\n')
        xdg_yes = self.root / 'xdg-yes'
        cef_yes = xdg_yes / 'romacs/cef'
        run_yes = self.run_script(
            env_extra={
                'XDG_DATA_HOME': str(xdg_yes),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_yes),
                'ROMACS_CEF_URL': f'file://{archive}',
                'ROMACS_CEF_SHA256': sha,
                'ROMACS_TTY': str(tty_enter),
            },
        )
        self.assertEqual(run_yes.returncode, 0, run_yes.stderr)
        self.assertTrue((cef_yes / 'Release/libcef.so').is_file())

    def test_missing_cef_libraries_prompt_warns_on_decline_and_installs_on_yes(self):
        # All core libs present, but missing libnss3.so and libatspi.so.0 for CEF.
        partial_libs = CORE_LIBS + tuple(lib for lib in CEF_LIBS if lib not in ('libnss3.so', 'libatspi.so.0'))
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-partial', partial_libs)
        os_rel = make_os_release(self.root / 'os-ubuntu', 'ID=ubuntu\nID_LIKE=debian\nPRETTY_NAME="Ubuntu 24.04"\n')
        archive, sha = cef_archive(self.root, layout='split', name='cef-libs.tar.gz')

        # Declining sudo prompt warns but NEVER aborts Romacs install.
        tty_decline = self.root / 'tty-decline'
        tty_decline.write_text('n\n')
        xdg_dec = self.root / 'xdg-dec'
        cef_dec = xdg_dec / 'romacs/cef'
        run_dec = self.run_script(
            '--with-cef',
            env_extra={
                'XDG_DATA_HOME': str(xdg_dec),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_dec),
                'ROMACS_CEF_URL': f'file://{archive}',
                'ROMACS_CEF_SHA256': sha,
                'ROMACS_TTY': str(tty_decline),
            },
        )
        self.assertEqual(run_dec.returncode, 0, run_dec.stderr)
        self.assertIn(b'libnss3.so', run_dec.stderr)
        self.assertIn(b'libatspi.so.0', run_dec.stderr)
        self.assertIn(b'sudo apt-get update && sudo apt-get install -y libnss3', run_dec.stderr)
        self.assertIn(b'the built-in browser needs those libraries', run_dec.stderr)

        # Accepting sudo prompt executes distro CEF library install via sudo.
        stubs = self.root / 'sudo-stubs'
        stubs.mkdir()
        sudo_log = self.root / 'sudo-calls'
        (stubs / 'sudo').write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >>"{sudo_log}"\n')
        (stubs / 'sudo').chmod(0o755)
        tty_accept = self.root / 'tty-accept'
        tty_accept.write_text('y\n')
        xdg_acc = self.root / 'xdg-acc'
        cef_acc = xdg_acc / 'romacs/cef'
        run_acc = self.run_script(
            '--with-cef',
            path=f'{stubs}:{os.environ["PATH"]}',
            env_extra={
                'XDG_DATA_HOME': str(xdg_acc),
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(cef_acc),
                'ROMACS_CEF_URL': f'file://{archive}',
                'ROMACS_CEF_SHA256': sha,
                'ROMACS_TTY': str(tty_accept),
            },
        )
        self.assertEqual(run_acc.returncode, 0, run_acc.stderr)
        calls = sudo_log.read_text().splitlines()
        self.assertEqual(calls[0], 'apt-get update')
        self.assertTrue(calls[1].startswith('apt-get install -y libnss3 libnspr4 '))

    def test_arch_cef_offers_pacman_when_in_sync_db(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        os_rel = make_os_release(self.root / 'os-arch', 'ID=arch\nPRETTY_NAME="Arch Linux"\n')
        stubs = self.root / 'arch-stubs'
        stubs.mkdir()
        sudo_log = self.root / 'arch-sudo-calls'
        (stubs / 'pacman').write_text('#!/bin/sh\n[ "$1" = "-Si" ] && [ "$2" = "cef" ] && exit 0\nexit 1\n')
        (stubs / 'pacman').chmod(0o755)
        (stubs / 'sudo').write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >>"{sudo_log}"\n')
        (stubs / 'sudo').chmod(0o755)
        tty_in = self.root / 'arch-tty'
        tty_in.write_text('y\ny\n')
        run = self.run_script(
            path=f'{stubs}:{os.environ["PATH"]}',
            env_extra={
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(self.root / 'no-cef'),
                'ROMACS_TTY': str(tty_in),
            },
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(sudo_log.read_text().strip(), 'pacman -S --needed cef')
        self.assertIn(b'CEF runtime installed via pacman', run.stdout)

    def cef_env(self, xdg, archive, sha, **extra):
        """Environment for a user-local CEF install under XDG."""
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        os_rel = make_os_release(self.root / 'os-deb', 'ID=debian\nPRETTY_NAME="Debian 13"\n')
        return {
            'XDG_DATA_HOME': str(xdg),
            'ROMACS_OS_RELEASE': str(os_rel),
            'ROMACS_LDCONFIG': str(ldconfig),
            'ROMACS_CEF_SEARCH_PATH': str(xdg / 'romacs/cef'),
            'ROMACS_CEF_URL': f'file://{archive}',
            'ROMACS_CEF_SHA256': sha,
            **extra,
        }

    def cef_leftovers(self, parent):
        return sorted(p.name for p in parent.glob('.cef-*')) if parent.exists() else []

    def test_a_truncated_cef_archive_publishes_nothing(self):
        archive, sha = truncated_cef_tar(self.root)
        xdg = self.root / 'xdg-trunc'
        run = self.run_script('--with-cef', env_extra=self.cef_env(xdg, archive, sha))
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn(b'CEF was not installed', run.stderr)
        self.assertFalse((xdg / 'romacs/cef').exists())
        self.assertEqual(self.cef_leftovers(xdg / 'romacs'), [])

    def test_replacing_a_cef_dir_never_nests_and_restores_on_failure(self):
        archive, sha = cef_archive(self.root, layout='split', name='cef-replace.tar.gz')
        xdg = self.root / 'xdg-replace'
        cef = xdg / 'romacs/cef'

        def stale():
            cef.mkdir(parents=True, exist_ok=True)
            (cef / 'stale').write_text('old\n')

        # A cef dir reappearing between move-aside and publish (another
        # install) must be replaced, never gain a nested `ready'.
        stubs = self.root / 'mv-recreate'
        stubs.mkdir()
        (stubs / 'mv').write_text(
            '#!/bin/sh\n'
            'command -p mv "$@" || exit\n'
            'src= prev=\n'
            'for arg; do src=$prev; prev=$arg; done\n'
            'case $src in */romacs/cef) mkdir -p "$src" ;; esac\n'
        )
        (stubs / 'mv').chmod(0o755)
        stale()
        run = self.run_script('--with-cef', path=f'{stubs}:{os.environ["PATH"]}',
                              env_extra=self.cef_env(xdg, archive, sha))
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertFalse((cef / 'ready').exists())
        self.assertFalse((cef / 'stale').exists())
        self.assertTrue((cef / 'Release/libcef.so').is_file())
        self.assertEqual(self.cef_leftovers(xdg / 'romacs'), [])

        # A failed publish puts the old directory back.
        stubs = self.root / 'mv-fail'
        stubs.mkdir()
        (stubs / 'mv').write_text(
            '#!/bin/sh\n'
            'for last; do :; done\n'
            'case $last in */romacs/cef) case $* in *ready*) exit 1 ;; esac ;; esac\n'
            'command -p mv "$@"\n'
        )
        (stubs / 'mv').chmod(0o755)
        for child in cef.iterdir():
            subprocess.run(['rm', '-rf', str(child)], check=True)
        stale()
        run = self.run_script('--with-cef', path=f'{stubs}:{os.environ["PATH"]}',
                              env_extra=self.cef_env(xdg, archive, sha))
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertIn(b'CEF was not installed', run.stderr)
        self.assertEqual(sorted(p.name for p in cef.iterdir()), ['stale'])
        self.assertEqual(self.cef_leftovers(xdg / 'romacs'), [])

    def test_arch_yes_passes_noconfirm_to_pacman(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-none', ())
        os_rel = make_os_release(self.root / 'os-arch', 'ID=arch\nPRETTY_NAME="Arch Linux"\n')
        stubs = self.root / 'arch-yes-stubs'
        stubs.mkdir()
        sudo_log = self.root / 'arch-yes-calls'
        (stubs / 'pacman').write_text('#!/bin/sh\n[ "$1" = "-Si" ] && [ "$2" = "cef" ] && exit 0\nexit 1\n')
        (stubs / 'pacman').chmod(0o755)
        (stubs / 'sudo').write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >>"{sudo_log}"\n')
        (stubs / 'sudo').chmod(0o755)
        run = self.run_script(
            '--yes',
            path=f'{stubs}:{os.environ["PATH"]}',
            env_extra={
                'ROMACS_OS_RELEASE': str(os_rel),
                'ROMACS_LDCONFIG': str(ldconfig),
                'ROMACS_CEF_SEARCH_PATH': str(self.root / 'no-cef'),
            },
        )
        self.assertEqual(run.returncode, 0, run.stderr)
        calls = sudo_log.read_text().splitlines()
        self.assertTrue(calls[0].startswith('pacman -S --needed --noconfirm fontconfig '), calls)
        self.assertIn('pacman -S --needed --noconfirm cef', calls)
        self.assertTrue(all('--noconfirm' in call for call in calls if call.startswith('pacman -S')), calls)

    def test_prompts_reach_the_terminal_when_stdout_is_piped(self):
        ldconfig = make_ldconfig_stub(self.root / 'ldconfig-ok', CORE_LIBS + CEF_LIBS)
        xdg = self.root / 'xdg-tee'
        master, slave = pty.openpty()

        def controlling_tty():
            fcntl.ioctl(slave, termios.TIOCSCTTY, 0)

        environment = {
            'HOME': str(self.home),
            'PATH': os.environ['PATH'],
            'TMPDIR': str(self.root),
            'ROMACS_RELEASES': f'file://{self.good}',
            'XDG_DATA_HOME': str(xdg),
            'ROMACS_LDCONFIG': str(ldconfig),
            'ROMACS_CEF_SEARCH_PATH': str(xdg / 'romacs/cef'),
            'ROMACS_CEF_URL': 'file:///nonexistent/should-not-download.tar.gz',
        }
        os.write(master, b'n\n')
        proc = subprocess.Popen(
            ['bash', str(SCRIPT)],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=environment, cwd=self.root, start_new_session=True,
            pass_fds=(slave,), preexec_fn=controlling_tty,
        )
        os.close(slave)
        out, err = proc.communicate(timeout=30)
        terminal = b''
        while select.select([master], [], [], 0.2)[0]:
            try:
                chunk = os.read(master, 4096)
            except OSError:
                break
            if not chunk:
                break
            terminal += chunk
        os.close(master)
        self.assertEqual(proc.returncode, 0, err)
        self.assertIn(b'Install CEF runtime for the built-in browser (C-x w)? [Y/n]', terminal)
        self.assertNotIn(b'non-interactive', out)
        self.assertFalse((xdg / 'romacs/cef').exists())

    def test_a_relative_xdg_data_home_is_ignored(self):
        archive, sha = cef_archive(self.root, layout='split', name='cef-xdg.tar.gz')
        default_cef = self.home / '.local/share/romacs/cef'
        env = self.cef_env(Path('relative-data'), archive, sha,
                           ROMACS_CEF_SEARCH_PATH=str(default_cef))
        run = self.run_script('--with-cef', env_extra=env)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertTrue((default_cef / 'Release/libcef.so').is_file())
        self.assertFalse((self.root / 'relative-data').exists())

    def test_uninstall_removes_only_installer_managed_cef(self):
        archive, sha = cef_archive(self.root, layout='split', name='cef-uninstall.tar.gz')
        xdg = self.root / 'xdg-managed'
        cef = xdg / 'romacs/cef'
        env = self.cef_env(xdg, archive, sha)
        self.assertEqual(self.run_script('--with-cef', env_extra=env).returncode, 0)
        self.assertTrue((cef / 'Release/libcef.so').is_file())
        run = self.run_script('--uninstall', env_extra={'XDG_DATA_HOME': str(xdg)})
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertFalse(cef.exists())
        self.assertTrue((xdg / 'romacs').is_dir())

        manual = self.root / 'xdg-manual'
        manual_cef = manual / 'romacs/cef'
        manual_cef.mkdir(parents=True)
        (manual_cef / 'libcef.so').write_bytes(b'lib')
        (manual_cef / 'icudtl.dat').write_bytes(b'icu')
        run = self.run_script('--uninstall', env_extra={'XDG_DATA_HOME': str(manual)})
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertTrue((manual_cef / 'libcef.so').is_file())


if __name__ == '__main__':
    unittest.main()
