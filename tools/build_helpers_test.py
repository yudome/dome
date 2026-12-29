import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

STAGE = os.environ.get("TEST_SRCDIR")
sys.path.insert(0, str((Path(STAGE) if STAGE else Path(__file__).resolve().parent.parent) / "build"))

import fast_deps
import fast_filter
import rustc


class HelpersTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(tmp.name)
        self.here = Path(os.getcwd())

    def test_crates_are_linked_by_name_and_collisions_are_numbered(self):
        Path("name").write_text("renamed\n")
        Path("artifacts").write_text(json.dumps({"crates": [["a/libx-1.rlib", None], ["b/libx-1.rlib", None], None], "proc_macros": [["c/liby-2.so", "name"]]}))
        fast_deps.main(["--out-dir=out", "--artifacts", "artifacts", "--flat"])
        links = {link.name: os.readlink(link) for link in Path("out").iterdir()}
        self.assertEqual(links, {"libx-1.rlib": "../a/libx-1.rlib", "libx-1-1.rlib": "../b/libx-1.rlib", "librenamed-2.so": "../c/liby-2.so"})

    def test_a_missing_required_file_returns_the_status_of_the_build(self):
        Path("made").write_text("x")
        Path("status").write_text(json.dumps({"status": 7, "files": ["made"]}))
        self.assertEqual(fast_filter.main(["--build-status", "status", "--required-file", "made", "made", "kept"]), 0)
        self.assertEqual(Path("kept").read_text(), "x")
        with mock.patch("sys.stderr"):
            self.assertEqual(fast_filter.main(["--build-status=status", "--required-file", "lost", "lost", "gone"]), 7)

    def record(self, pid, started):
        Path("cache/builds").mkdir(parents=True, exist_ok=True)
        Path("cache/builds", str(pid)).write_text(json.dumps({"workspace": str(self.here), "started": started}))

    def test_a_dead_launcher_does_not_set_the_start(self):
        done = subprocess.Popen(["true"])
        done.wait()
        self.record(done.pid, 1)
        self.assertGreater(rustc.began("cache/rustc", str(self.here)), 1)
        self.record(os.getpid(), 2)
        self.assertEqual(rustc.began("cache/rustc", str(self.here)), 2)

    def test_a_source_changed_after_the_start_refuses_the_result(self):
        Path("buck-out").mkdir()
        Path("srcs").mkdir()
        Path("real.rs").write_text("x")
        Path("srcs/lib.rs").symlink_to(self.here / "real.rs")
        for started, code in ((time.time() + 60, 0), (1, "lib.rs changed during the build")):
            with self.subTest(code=code), mock.patch.object(rustc, "began", return_value=started):
                with self.assertRaises(SystemExit) as stop:
                    rustc.compile_here("cache/rustc", "srcs", "fixed/srcs", ["true"], dict(os.environ))
                self.assertEqual(stop.exception.code, code)
                self.assertEqual(Path("buck-out/changed").exists(), code != 0)


if __name__ == "__main__":
    unittest.main()
