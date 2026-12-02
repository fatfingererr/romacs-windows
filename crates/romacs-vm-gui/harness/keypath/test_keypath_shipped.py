"""The sandbox root Romacs's world store accepts, and the world receipts."""
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import apps
import shipped


class SandboxRoot(unittest.TestCase):
    def test_host_entries_are_bound_back_onto_a_root_of_the_users_own(self):
        options = shipped.root_binds([("usr", None), ("bin", "usr/bin"), ("proc", None),
                                      ("tmp", None), ("mnt", None), ("keypath", None)])
        self.assertEqual(options, ["--symlink", "usr/bin", "/bin", "--dev-bind", "/usr", "/usr"])

    def test_the_hosts_root_itself_is_never_bound(self):
        argv, _ = shipped.sandbox("bwrap", ["app"], {}, Path("/out/run"))
        pairs = list(zip(argv, argv[1:], argv[2:]))
        self.assertNotIn(("--dev-bind", "/", "/"), pairs)
        self.assertIn(("--bind", "/out/run", "/mnt"), pairs)

    def test_the_installation_is_named_inside(self):
        install = Path("/out/install/abc")
        argv, env = shipped.sandbox("bwrap", [install / "romacs-vm-gui", "--load", "/out/run/x"],
                                    {"HOME": "/out/run/home"}, Path("/out/run"), install)
        self.assertEqual(argv[-3:], ["/keypath/romacs-vm-gui", "--load", "/mnt/x"])
        self.assertEqual(env, {"HOME": "/mnt/home"})
        self.assertIn(("--bind", str(install), "/keypath"), list(zip(argv, argv[1:], argv[2:])))


class WorldReceipt(unittest.TestCase):
    def report(self, *lines):
        with TemporaryDirectory() as directory:
            path = Path(directory) / "app.stderr"
            path.write_text("\n".join(lines) + "\n")
            return shipped.world(path)

    def test_the_restored_installed_world_is_found(self):
        world = self.report('romacs-world: {"error":null,"event":"loading-frame","painted":true}',
                            'romacs-world: {"mode":"restored","installed":true,"key":"ab"}')
        self.assertTrue(shipped.restored(world))
        self.assertTrue(world["installed"])

    def test_a_boot_from_source_is_not_restored(self):
        world = self.report('romacs-world: {"mode":"source","reason":"/ is owned by another user"}')
        self.assertFalse(shipped.restored(world))
        self.assertFalse(shipped.restored(self.report("nothing")))

    def test_a_world_built_into_the_users_cache_is_not_the_installed_one(self):
        world = self.report('romacs-world: {"installed":"/keypath/romacs-vm-gui.worlds","reason":"stale"}',
                            'romacs-world: {"mode":"restored","key":"ab"}')
        self.assertFalse(shipped.restored(world))
        self.assertEqual(world["installed_refused"], "stale")

    def test_a_build_reports_lisp_errors(self):
        with self.assertRaises(RuntimeError):
            shipped.prepared('romacs-world: {"mode":"prepared","lisp_errors":["x"]}')
        self.assertEqual(len(shipped.prepared('romacs-world: {"mode":"prepared"}')), 1)


class Differences(unittest.TestCase):
    def test_every_app_lists_what_differs_from_shipped(self):
        self.assertEqual(set(shipped.DIFFERENCES), set(apps.APPS))


if __name__ == "__main__":
    unittest.main()
