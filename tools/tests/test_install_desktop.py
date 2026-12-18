"""Checkout desktop installation, destination protection and Exec quoting."""
import contextlib
import importlib.machinery
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("installer", _source := Path(__file__).resolve().parents[1] / "install-desktop", loader=importlib.machinery.SourceFileLoader("installer", str(_source)))
assert spec is not None and spec.loader is not None
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class DesktopInstallTests(unittest.TestCase):
    def test_install_generates_every_exec_and_refuses_overwrite(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            prefix = root / 'prefix with spaces $value "quote \\slash'
            applications = root / "applications"
            with contextlib.redirect_stdout(io.StringIO()):
                installer.install(prefix, applications)
            launcher = prefix / "bin/romacs"
            desktop = applications / "romacs.desktop"
            original = desktop.read_bytes()
            self.assertEqual(launcher.resolve(), Path(__file__).resolve().parents[1] / "romacs")
            icon = root / 'icons/hicolor/scalable/apps/romacs.svg'
            assets = Path(__file__).resolve().parents[2] / 'crates/romacs-display-runtime/assets'
            for key in ('Name=Romacs', 'StartupWMClass=romacs', 'Icon=romacs'):
                self.assertIn(key, original.decode().splitlines())
                self.assertIn(key, (assets / 'romacs.desktop').read_text().splitlines())
            self.assertEqual(icon.read_bytes(), (assets / 'window-icon.svg').read_bytes())
            entries = [line for line in original.decode().splitlines() if line.startswith("Exec=")]
            command = "Exec=" + installer.exec_quote(launcher)
            self.assertEqual(entries, [command + " %F", command + " --gnu-lisp", command + " --trace-latency"])
            with self.assertRaises(FileExistsError):
                installer.install(prefix, applications)
            self.assertEqual(desktop.read_bytes(), original)

    def test_preserves_an_existing_icon(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            icon = root / 'icons/hicolor/scalable/apps/romacs.svg'
            icon.parent.mkdir(parents=True)
            icon.write_text('custom icon')
            with self.assertRaises(FileExistsError):
                installer.install(root, root / 'applications')
            self.assertEqual(icon.read_text(), 'custom icon')
            self.assertFalse((root / 'bin/romacs').exists())

    def test_invalid_exec_prefix_is_refused_before_writing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name in ("bad\nline", "bad\rline", "bad%field"):
                with self.subTest(name=name), self.assertRaises(ValueError):
                    installer.install(root / name, root / "applications")
                self.assertFalse((root / name).exists())
            with self.assertRaises(ValueError):
                installer.exec_quote("bad\x00path")


if __name__ == "__main__":
    unittest.main()
