import hashlib
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import time
import unicodedata
import unittest
from pathlib import Path
from unittest import mock

STAGE = os.environ.get("TEST_SRCDIR")
ROOT = Path(STAGE) if STAGE else Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "build"))

import fast_filter

TOOLS = ROOT / ("prelude" if STAGE else "prelude/rust/tools")
SHIM, FILTER = ROOT / "build/shims/asyncio.py", ROOT / "build/fast_filter.py"
HELPER = [ROOT / "build/action", sys.executable, SHIM, FILTER]
WRAPPER = [ROOT / "build/action", "rustc"]
RUSTC_TOOL = ROOT / "build/rustc.py"
FETCH = ["/bin/sh", ROOT / "build/fetch.sh"]
FAKE_RUSTC = """import json, os, signal, sys
text = open(sys.argv[1][1:]).read()
print(json.dumps({"args": text.splitlines(), "env": dict(os.environ), "stdin": sys.stdin.read()}, sort_keys=True))
sys.stdout.flush()
err = sys.stderr.buffer
mode = os.environ["MODE"]
if mode == "killed":
    os.kill(os.getpid(), signal.SIGKILL)
for line in json.load(open(os.environ["LINES"])).get(mode, []):
    err.write(line.encode("latin-1"))
sys.exit(5 if mode == "fail" else 0)
"""
LINES = {
    "warn": ['{"level":"warning","rendered":"warning: hi\\n","message":"hi","spans":[{"a":-1,"b":1.5,"c":null,"d":true,"e":false,"f":[],"g":{}}]}\n'],
    "error": ['{"level":"error","rendered":"error: bad\\n"}\n'],
    "fail": ['{"level":"error","rendered":"error: bad\\n"}\n', "aborting\n"],
    "text": ['{ "level" : "warning", "rendered" : "\\u00e9 \\ud83d\\ude00 \\"q\\" \\\\ \\/ \\t\\b\\f\\r\\u0001\\u007f" }\n', '{"rendered":"\xc3\xa9 \xf0\x9f\x98\x80"}\n'],
    "unused": ['{"lint_level":"deny","unused_extern_names":["b","zz","a"]}\n'],
    "unused_warn": ['{"unused_extern_names":["a"],"lint_level":"warn"}\n'],
    "unused_empty": ['{"lint_level":"deny","unused_extern_names":[]}\n'],
    "silent": ['{"artifact":"x.rlib","emit":"link"}\n'],
    "plain": ["not json\n", "[1]\n", "12\n", "{broken\n", '{"a":1} tail\n', '{"rendered":"\xff"}\n', "\n", "no newline"],
}


class HelpersTest(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(tmp.name)
        self.here = Path(os.getcwd())

    def tool(self, command, name, args, **env):
        environment = {"PATH": os.environ["PATH"], "HOME": str(self.here), "SECRET": "x", "PWD": str(self.here), "NIX_CC_WRAPPER_TARGET_HOST_q": "kept", **env}
        done = subprocess.run([*command, TOOLS / name, *args], env=environment, input=b"typed", capture_output=True)
        return done.returncode, done.stdout, done.stderr

    def both(self, name):
        for path in (TOOLS / name, HELPER[0]):
            if not path.exists():
                self.skipTest(f"{path} is not built")
        return {"original": [sys.executable, "-S"], "helper": HELPER}

    def test_crate_links_match_the_prelude_script(self):
        name = "transitive_dependency_symlinks.py"
        both = self.both(name)
        Path("name").write_text(" renamed\n")
        full = {
            "crates": [["a/libx-1.rlib", None], ["b/libx-1.rlib", None], None, ["../up/libx-1.rlib", None], ["a/noext", None], ["a/.hidden", None], ["a/b.c/two.dots.rlib", None], ["a/lib\u00e9-1.rlib", None]],
            "proc_macros": [["c/liby-2.so", "name"], ["/abs/libz-3.so", None], ["d//e/../libw-4.so", None]],
        }
        for case, data in {"full": full, "empty": {"crates": [], "proc_macros": []}, "nulls": {"crates": [None], "proc_macros": []}}.items():
            Path("artifacts").write_text(json.dumps(data, indent=2) + "\n")
            found = {}
            for label, command in both.items():
                out = Path(f"{label}-{case}/out")
                out.parent.mkdir()
                self.assertEqual(self.tool(command, name, ["--name=n", f"--out-dir={out}", "--flat", "--artifacts=artifacts"]), (0, b"", b""))
                found[label] = {link.name: os.readlink(link) for link in out.iterdir()}
            with self.subTest(case=case):
                self.assertEqual(found["original"], found["helper"])
                if case == "full":
                    self.assertEqual(found["helper"]["libx-1-1.rlib"], "../../b/libx-1.rlib")
                    self.assertEqual(found["helper"]["librenamed-2.so"], "../../c/liby-2.so")

    def test_bad_crate_lists_fail(self):
        name = "transitive_dependency_symlinks.py"
        both = self.both(name)
        for case, text in {"broken": '{"crates": [', "missing": '{"crates": [["a/libx-1.rlib", "nowhere"]], "proc_macros": []}', "keys": "{}"}.items():
            Path("artifacts").write_text(text)
            for label, command in both.items():
                with self.subTest(case=case, label=label):
                    self.assertNotEqual(self.tool(command, name, ["--name=n", f"--out-dir={label}-{case}", "--flat", "--artifacts=artifacts"])[0], 0)
        for label, command in both.items():
            self.assertNotEqual(self.tool(command, name, ["--name=n", f"--out-dir={label}-none", "--flat", "--artifacts=absent"])[0], 0)

    def test_a_missing_required_file_returns_the_status_of_the_build(self):
        Path("made").write_text("x")
        Path("status").write_text(json.dumps({"status": 7, "files": ["made"]}))
        self.assertEqual(fast_filter.main(["--build-status", "status", "--required-file", "made", "made", "kept"]), 0)
        self.assertEqual(Path("kept").read_text(), "x")
        with mock.patch("sys.stderr"):
            self.assertEqual(fast_filter.main(["--build-status=status", "--required-file", "lost", "lost", "gone"]), 7)

    def wrap(self, *args, state="cache/rustc", **env):
        fake = self.here / "rustc"
        fake.write_text(f"#!{sys.executable}\nimport json, os, sys\nprint(json.dumps([sys.argv[1:], os.environ.get('PLACE'), os.path.exists('fixed') or os.path.realpath('out/0/__srcs/lib.rs')]))\nsys.exit(int(os.environ.get('CODE', 0)))\n")
        fake.chmod(0o755)
        if not WRAPPER[0].exists() and str(WRAPPER[0]) != "/bin/sh":
            self.skipTest("the helper is not built")
        environment = {"PATH": os.environ["PATH"], "HOME": str(self.here), **env}
        done = subprocess.run([*WRAPPER, fake, state, RUSTC_TOOL, *args], env=environment, capture_output=True, text=True)
        return done.returncode, json.loads(done.stdout) if done.stdout else None, done.stderr

    def test_a_library_from_elsewhere_goes_straight_to_rustc(self):
        Path("flags").write_text("-Cx=1\n")
        for env, state in (({}, "cache/rustc"), ({"DOME_DIR": ""}, "cache/rustc"), ({"DOME_DIR": "pkg"}, "")):
            code, (args, _, _), _ = self.wrap("a b", "@flags", "x/__srcs/lib.rs", state=state, CODE="7", **env)
            self.assertEqual((code, args), (7, ["a b", "@flags", "x/__srcs/lib.rs"]))

    @unittest.skipUnless(sys.platform == "darwin", "Linux mounts the sources at a fixed place instead")
    def test_our_crates_are_compiled_at_a_fixed_place(self):
        Path("cache/builds").mkdir(parents=True)
        Path("buck-out").mkdir()
        Path("out/abc/__srcs/deep").mkdir(parents=True)
        Path("real.rs").write_text("x")
        os.symlink(self.here / "real.rs", "out/abc/__srcs/lib.rs")
        Path("buck-out/made.rs").write_text("x")
        os.symlink(self.here / "buck-out/made.rs", "out/abc/__srcs/deep/made.rs")
        args = ["--crate-name=x", "-Cmetadata=pkg/a:b", "out/abc/__srcs/lib.rs"]
        Path("args").write_text("\n".join(args) + "\n")
        time.sleep(0.05)
        for given, release in ((args, []), (["@args"], []), (args, ["-Copt-level=3"])):
            with self.subTest(given=given, release=release):
                kept = [] if release else ["-Cincremental=cache/rustc/pkg_a-b"]
                code, seen, _ = self.wrap(*given, *release, DOME_DIR="pkg", PLACE="see out/abc/__srcs")
                self.assertEqual((code, seen), (0, [[*args[:2], "out/0/__srcs/lib.rs", *release, *kept], "see out/0/__srcs", str(self.here / "real.rs")]))
        self.assertEqual(self.wrap(*args, DOME_DIR="pkg", CODE="3")[0], 3)
        self.assertEqual(self.wrap("--print=cfg", "@args2", DOME_DIR="pkg")[0], 1)
        self.assertEqual(self.wrap("--print=cfg", DOME_DIR="pkg", CODE="4")[:2][0], 4)
        self.assertFalse(Path("buck-out/changed").exists())
        done = subprocess.Popen(["true"])
        done.wait()
        for pid, workspace, started, refused in ((done.pid, self.here, 1, False), (os.getpid(), "/elsewhere", 1, False), (os.getpid(), self.here, 1, True)):
            with self.subTest(pid=pid, workspace=workspace):
                record = Path("cache/builds", str(pid))
                record.write_text(json.dumps({"workspace": str(workspace), "started": started}))
                Path("cache/builds/notes").write_text("{")
                code, _, err = self.wrap(*args, DOME_DIR="pkg")
                self.assertEqual((code, Path("buck-out/changed").exists()), (int(refused), refused))
                self.assertEqual("lib.rs changed during the build" in err, refused)
                record.unlink()

    def build_script(self, command, label, body, libs=(), code=0, **env):
        folder = self.here / label
        (folder / "manifest/src").mkdir(parents=True)
        for name in ("Cargo.toml", "rust-toolchain", "rust-toolchain.toml", "src/a.rs"):
            (folder / "manifest" / name).write_text(name)
        (folder / "old").mkdir()
        (folder / "old/Cargo.toml").write_text("stale")
        (folder / "rustc.cfg").write_text('unix\ntarget_os="macos"\ntarget_feature="a"\ntarget_feature="b"\npanic-x="abort"\n\nplain=""\n')
        (folder / "tuple").write_text(" some-tuple\n")
        program = folder / "program"
        program.write_text(f"#!{sys.executable}\nimport os, sys\nout = os.environ['OUT_DIR']\ntop = {str(self.here)!r}\nopen('seen', 'w').write(repr((sorted((k, v) for k, v in os.environ.items() if k not in ('__CF_USER_TEXT_ENCODING', 'LC_CTYPE', 'PWD', 'SHLVL')), os.getcwd(), sorted((n, os.path.islink(n) and os.readlink(n)) for n in os.listdir('.') if n != 'seen'))))\nsys.stdout.buffer.write({body!r}.replace(b'OUT', out.encode()).replace(b'TOP', top.encode()))\nsys.stderr.write('note\\n')\nsys.exit({code})\n")
        program.chmod(0o755)
        result = self.tool(command, "buildscript_run.py", [
            f"--buildscript={label}/program", f"--rustc-cfg={label}/rustc.cfg", f"--rustc-host-tuple={label}/tuple", f"--manifest-dir={label}/manifest", f"--create-cwd={label}/old", f"--outfile={label}/flags", *libs,
        ], OUT_DIR=f"{label}/made/out", RUSTC="/usr/bin/true", HOST="some-tuple", CC="./bin/../cc", AR="ar", **env)
        seen = [(folder / name).read_text().replace(label, "X") if (folder / name).exists() else None for name in ("old/seen", "flags")]
        return tuple(part.replace(label.encode(), b"X") if isinstance(part, bytes) else part for part in result), seen, (folder / "made/out").is_dir()

    def test_build_scripts_match_the_prelude_script(self):
        body = (
            b"cargo:rustc-cfg=one\ncargo::rustc-cfg=feature=\"two\"\n  cargo:rustc-cfg=spaced  \r\nhello\ncargo:rerun-if-changed=x\ncargo:::rustc-cfg=no\n"
            b"cargo:rustc-env=A=b=c\ncargo:rustc-env==x=y\ncargo:rustc-env=none\ncargo:rustc-env=EMPTY=\ncargo:rustc-env=O=OUT\ncargo:rustc-env=P=OUT/x\ncargo:rustc-env=Q=OUTside\ncargo:rustc-env=R=TOP/in\n"
            b"cargo:rustc-link-lib=static=z\ncargo:rustc-link-search=native=OUT/lib\ncargo:rustc-link-search=OUT\ncargo:rustc-link-search=/usr/lib\ncargo:rustc-link-search=all=TOP/k\ncargo:rustc-link-search=native=\ncargo:rustc-link-search=\n"
            b"\xff\xfe bytes\ncargo:rustc-cfg=\xff\n\xc3\xa9\ncargo:rustc-cfg=\xc3\xa9\nlast"
        )
        both = self.both("buildscript_run.py")
        for case, (text, libs, code, env) in {
            "all": (body, ["--rustc-link-lib", "--rustc-link-search"], 0, {}), "none": (body, [], 0, {"TARGET": "given"}),
            "empty": (b"", [], 0, {}), "newline": (b"\n", [], 0, {}), "fails": (b"cargo:rustc-cfg=x\nwhy\xff", [], 9, {}),
        }.items():
            with self.subTest(case=case):
                old, new = (self.build_script(command, f"{label}-{case}", text, libs, code, **env) for label, command in both.items())
                self.assertEqual(old, new)
                self.assertEqual(new[0][0], code)
        self.assertIn("--env-set=P=${__BUILDSCRIPT_OUT_DIR__}/x\n", self.build_script(both["helper"], "again", body)[1][1])

    def compile(self, label, command, mode, extra=(), rustc=None, before=()):
        folder = self.here / f"{label}-{len(list(self.here.iterdir()))}"
        folder.mkdir()
        fake = self.here / "rustc.py"
        fake.write_text(FAKE_RUSTC)
        Path("lines.json").write_text(json.dumps(LINES))
        Path("cfg.txt").write_text(" C:\\dir\\regex\\\\value\n")
        Path("flags.txt").write_text("-Copt-level=0\n--cfg=$(cat cfg.txt)\n")
        Path("args.txt").write_text("\n".join([
            f"--diag-json={folder}/diag.json", f"--diag-txt={folder}/diag.txt", "--remap-cwd-prefix=.", "--buck-target=root//pkg:t",
            f"--env=MODE={mode}", f"--env=LINES={self.here}/lines.json", "--env=FOO=$(cat cfg.txt)", "--env=TEXT=one\\ntwo\\\\n\\x41\\u00e9\\q", "--env=BAD=\\xZZ\\uZZZZ",
            "--env=OPEN=$(other) $", "--env=EMPTY=", "--env=EQ=a=b", "--env=OUT_DIR=/made/out", "--path-env=BASE=./a/../b//c", "--path-env=ROOTED=/x/./y", "--crate-map=a=//x:a", "--crate-map=b=//x:b",
            *extra, *(rustc or [sys.executable, str(fake)]), "--rustc-action-separator",
            "--extern=a=$(cat cfg.txt)", "--extern=b=$(abspath lib/../b.rlib)", "--env-set=RUSTC_ENV=val=1", "--env-set=PLACE=${__BUILDSCRIPT_OUT_DIR__}/x",
            "--remap-path-prefix=/x/y=./pkg/", "--remap-path-prefix=/x/z=pkg", "--out-dir=${__BUILDSCRIPT_OUT_DIR__}", "\u00e9", "@flags.txt",
        ]) + "\n")
        scratch = folder / "scratch"
        scratch.mkdir()
        code, out, err = self.tool(command, "rustc_action.py", [*before, "@args.txt"], BUCK_SCRATCH_PATH=str(scratch))
        if label == "helper":
            self.assertEqual(list(scratch.iterdir()), [])
        out = json.loads(out) if out else None
        if out:
            for name in ("__CF_USER_TEXT_ENCODING", "LC_CTYPE"):
                out["env"].pop(name, None)
        files = {p.name: p.read_bytes() for p in folder.iterdir() if p.is_file()}
        return code, out, err, files

    def test_compiles_match_the_prelude_script(self):
        both = self.both("rustc_action.py")
        for mode in (*LINES, "ok"):
            with self.subTest(mode=mode):
                old, new = (self.compile(label, command, mode) for label, command in both.items())
                self.assertEqual(old, new)
                self.assertEqual(new[0], {"error": 1, "unused": 1, "fail": 5}.get(mode, 0))
                if mode == "ok":
                    self.assertNotIn("SECRET", new[1]["env"])
                    self.assertEqual(new[1]["env"]["TEXT"], "one\ntwo\\nA\u00e9\\q")

    def test_a_killed_compile_fails_and_says_so(self):
        for label, command in self.both("rustc_action.py").items():
            code, _, err, _ = self.compile(label, command, "killed")
            self.assertNotEqual(code, 0)
            self.assertTrue(err.startswith(b"Command exited with signal 9"), err)

    def test_rare_compile_flags_still_go_to_the_prelude_script(self):
        both = self.both("rustc_action.py")
        for label, extra, before in (("filter", [], ["--failure-filter=status.json"]), ("in a file", ["--failure-filter=status.json"], []), ("spaced", ["--buck-target", "root//other:t"], []), ("raw", ["--passthrough-stderr"], [])):
            with self.subTest(label):
                found = []
                for name, command in both.items():
                    result = self.compile(name, command, "error", extra, before=before)
                    status = Path("status.json")
                    found.append((result, status.read_text() if status.exists() else None))
                    status.unlink(missing_ok=True)
                self.assertEqual(found[0], found[1])

    def test_a_compile_that_cannot_start_fails(self):
        for label, command in self.both("rustc_action.py").items():
            with self.subTest(label):
                self.assertNotEqual(self.compile(label, command, "ok", rustc=["/nowhere/rustc"])[0], 0)
                self.assertNotEqual(self.compile(label, command, "ok", extra=["--env=X=$(cat absent)"])[0], 0)
                self.assertNotEqual(self.tool(command, "rustc_action.py", ["@absent"])[0], 0)

    def fetch(self, kind, out, sha256, prefix, *urls):
        return subprocess.run([*FETCH, kind, self.here / "store", out, sha256, prefix, *urls], capture_output=True).returncode

    def crate(self):
        source = Path("made/pkg-1.0")
        (source / "src/deep").mkdir(parents=True)
        (source / "src/lib.rs").write_text("code")
        (source / "src/deep/\u00e9 space.rs").write_text("")
        (source / "configure").write_text("#!/bin/sh\n")
        (source / "configure").chmod(0o755)
        (source / "link").symlink_to("src/lib.rs")
        with tarfile.open("pkg.crate", "w:gz") as tar:
            tar.add(source, "pkg-1.0")
        data = Path("pkg.crate").read_bytes()
        return data, hashlib.sha256(data).hexdigest(), (self.here / "pkg.crate").as_uri()

    def test_a_crate_is_downloaded_once_and_unpacked(self):
        data, sha256, url = self.crate()
        self.assertEqual(self.fetch("archive", "out/a", sha256, "pkg-1.0", (self.here / "absent").as_uri(), url), 0)
        self.assertEqual(Path("store", sha256).read_bytes(), data)
        found = {unicodedata.normalize("NFC", str(p.relative_to("out/a"))): os.readlink(p) if p.is_symlink() else p.is_file() and (p.read_text(), os.access(p, os.X_OK)) for p in Path("out/a").rglob("*")}
        self.assertEqual(found, {"src": False, "src/deep": False, "src/lib.rs": ("code", False), "src/deep/\u00e9 space.rs": ("", False), "configure": ("#!/bin/sh\n", True), "link": "src/lib.rs"})
        Path("pkg.crate").unlink()
        self.assertEqual(self.fetch("archive", "out/b", sha256, "pkg-1.0", url), 0)
        self.assertEqual(Path("out/b/src/lib.rs").read_text(), "code")
        self.assertEqual(self.fetch("file", "deep/er/file", sha256, "", url), 0)
        self.assertEqual(Path("deep/er/file").read_bytes(), data)

    def test_a_damaged_download_is_replaced_and_a_wrong_one_refused(self):
        data, sha256, url = self.crate()
        Path("store").mkdir()
        Path("store", sha256).write_text("damaged")
        self.assertEqual(self.fetch("archive", "out", sha256, "pkg-1.0", url), 0)
        self.assertEqual(Path("store", sha256).read_bytes(), data)
        for kind in ("archive", "file"):
            self.assertNotEqual(self.fetch(kind, "bad", "0" * 64, "pkg-1.0", url), 0)
            self.assertFalse(Path("store", "0" * 64).exists())
            self.assertFalse(Path("bad").exists())
        self.assertNotEqual(self.fetch("archive", "other", sha256, "absent-2.0", url), 0)

    def test_an_archive_cannot_write_outside_its_folder(self):
        with tarfile.open("evil.crate", "w:gz") as tar:
            for name in ("pkg-1.0/ok", "pkg-1.0/../../../evil", "/tmp/dome-evil"):
                tar.addfile(tarfile.TarInfo(name))
        sha256 = hashlib.sha256(Path("evil.crate").read_bytes()).hexdigest()
        self.fetch("archive", "in/side/out", sha256, "pkg-1.0", (self.here / "evil.crate").as_uri())
        self.assertEqual([p for p in self.here.rglob("*evil*") if p.name != "evil.crate"], [])
        self.assertFalse(Path("/tmp/dome-evil").exists())


if __name__ == "__main__":
    unittest.main()
