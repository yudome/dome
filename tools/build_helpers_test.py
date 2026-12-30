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
ROOT = Path(STAGE) if STAGE else Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "build"))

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


    def test_rustc_action_matches_the_prelude_script(self):
        fake = self.here / "fake-rustc"
        fake.write_text(
            f"#!{sys.executable}\n"
            "import json, os, sys\n"
            "text = open(sys.argv[1][1:]).read()\n"
            "mode = os.environ.get('MODE', 'ok')\n"
            "env = {k: os.environ.get(k) for k in ('FOO', 'SETVAR', 'INVALID', 'RUSTC_ENV', 'BASE')}\n"
            "print(json.dumps({'args': text.splitlines(), 'env': env}, sort_keys=True))\n"
            "if mode == 'warn':\n"
            "    print(json.dumps({'level': 'warning', 'rendered': 'warning: hi\\n', 'message': 'hi'}), file=sys.stderr)\n"
            "elif mode == 'error':\n"
            "    print(json.dumps({'level': 'error', 'rendered': 'error: bad\\n', 'message': 'bad'}), file=sys.stderr)\n"
            "elif mode == 'unused':\n"
            "    print(json.dumps({'unused_extern_names': ['a', 'b'], 'lint_level': 'deny'}), file=sys.stderr)\n"
            "elif mode == 'unused_empty':\n"
            "    print(json.dumps({'unused_extern_names': []}), file=sys.stderr)\n"
            "elif mode == 'plain':\n"
            "    print('not json', file=sys.stderr)\n"
            "if mode == 'fail':\n"
            "    sys.exit(5)\n"
        )
        fake.chmod(0o755)
        cfg = self.here / "cfg.txt"
        cfg.write_text("C:\\dir\\regex\\\\value\n")
        flags = self.here / "flags.txt"
        flags.write_text("-Copt-level=0\n")
        original = ROOT / ("prelude/rustc_action.py" if STAGE else "prelude/rust/tools/rustc_action.py")
        new = ROOT / "build" / "rustc_action.py"
        if not original.exists():
            self.skipTest("the prelude has not been expanded")
        def run(script, mode, label):
            folder = self.here / f"run-{label}-{mode}"
            folder.mkdir()
            args = self.here / f"args-{label}-{mode}.txt"
            args.write_text("\n".join([
                f"--diag-json={folder / 'diag.json'}",
                f"--diag-txt={folder / 'diag.txt'}",
                "--remap-cwd-prefix=.",
                "--buck-target=root//pkg:t",
                f"--env=MODE={mode}",
                f"--env=FOO=$(cat {cfg})",
                "--env=SETVAR=one\\ntwo",
                "--env=INVALID=\\xZZ\\uZZZZ",
                "--path-env=BASE=.",
                "--crate-map=a=//x:a",
                "--crate-map=b=//x:b",
                str(fake),
                "--rustc-action-separator",
                f"--extern=a=$(cat {cfg})",
                "--env-set=RUSTC_ENV=val",
                "--remap-path-prefix=/x/y=./pkg/",
                "--out-dir=${__BUILDSCRIPT_OUT_DIR__}",
                f"@{flags}",
            ]) + "\n")
            command = [sys.executable, "-S", str(script)]
            if script == new:
                command.append(str(original))
            command.append("@" + str(args))
            env = {"PATH": os.environ["PATH"], "HOME": str(self.here), "OUT_DIR": str(self.here / "out")}
            done = subprocess.run(command, cwd=self.here, env=env, capture_output=True)
            files = {}
            for name in ("diag.json", "diag.txt"):
                path = folder / name
                files[name] = path.read_bytes() if path.exists() else None
            return done.returncode, done.stdout, done.stderr, files
        for mode in ("ok", "warn", "error", "unused", "unused_empty", "plain", "fail"):
            with self.subTest(mode=mode):
                self.assertEqual(run(original, mode, "orig"), run(new, mode, "new"))


if __name__ == "__main__":
    unittest.main()
