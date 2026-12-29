import importlib
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import launcher.release as release_mod
import launcher.settings as settings_mod
import launcher.setup as setup_mod

ENV = ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME")


class LauncherTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.home = base / "home"
        self.config = base / "config"
        self.cache = base / "cache"
        self.repo = base / "repo"
        for folder in (self.home, self.config, self.cache, self.repo):
            folder.mkdir(parents=True)
        self.saved = {name: os.environ.get(name) for name in ENV}
        os.environ["HOME"] = str(self.home)
        os.environ["XDG_CONFIG_HOME"] = str(self.config)
        os.environ["XDG_CACHE_HOME"] = str(self.cache)
        self.reload()

    def tearDown(self):
        for name, value in self.saved.items():
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value

    def reload(self):
        global settings, setup, release
        settings = importlib.reload(settings_mod)
        settings.ROOT = self.repo
        setup = importlib.reload(setup_mod)
        release = importlib.reload(release_mod)

    def test_bump_and_check_versions(self):
        self.assertEqual(release.bump([], "patch"), "0.1.0")
        self.assertEqual(release.bump(["v0.1.9", "v0.1.10"], "patch"), "0.1.11")
        self.assertEqual(release.bump(["v0.1.10"], "minor"), "0.2.0")
        self.assertEqual(release.bump(["v0.2.3"], "major"), "1.0.0")
        self.assertEqual(release.bump(["nightly", "v0.1.0"], "patch"), "0.1.1")
        self.assertEqual(release.check("1.2.3", ["v1.2.2"]), "1.2.3")
        for bad in ("1.0", "v1.0.0", "01.0.0", "1.0.0-rc1", "1.0.0\n"):
            with self.subTest(bad=bad):
                with self.assertRaises(SystemExit):
                    release.check(bad, [])
        with self.assertRaises(SystemExit):
            release.check("1.0.0", ["v1.0.0"])
        with self.assertRaises(SystemExit):
            release.check("1.0.0", ["1.0.0"])

    def test_version_flag_with_minor_or_major_refused(self):
        for flags in (["--version", "1.0.0", "--minor"], ["--version", "1.0.0", "--major"]):
            with self.subTest(flags=flags):
                with self.assertRaises(SystemExit):
                    release.main(flags)

    def test_notes_text_reaches_gh_unchanged(self):
        text = '"; $(touch x)\n`id`'
        done = mock.Mock(returncode=0, stdout="https://github.com/yudome/dome/actions/runs/1\n", stderr="")
        with mock.patch.object(release.subprocess, "run", return_value=done) as run:
            code = release.main(["--notes", text])
        self.assertEqual(code, 0)
        command = run.call_args.args[0]
        self.assertIn(f"notes={text}", command)
        self.assertFalse(any("shell" in str(call) for call in run.call_args_list))
        self.assertNotIn(text, " ".join(command[:-2]))


if __name__ == "__main__":
    unittest.main()
