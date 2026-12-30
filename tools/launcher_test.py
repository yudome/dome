import contextlib
import importlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import launcher.host as host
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

    def test_published_programs_use_the_system_loader(self):
        self.assertGreaterEqual(host.version("ld.so (GNU libc) stable release version 2.44."), host.version("2.44-94"))
        self.assertLess(host.version("ld.so (Ubuntu GLIBC 2.39-0ubuntu8) stable release version 2.39."), host.version("2.44-94"))
        own, other = self.repo / "own", self.repo / "other"
        own.mkdir()
        other.mkdir()
        (own / "libpam.so.0").touch()
        calls = self.repo / "calls"
        patchelf = self.repo / "patchelf"
        patchelf.write_text(f'#!/bin/sh\necho "$@" >> {calls}\n[ "$1" = --set-interpreter ] || printf "/nix/ld\\n{own}:{other}\\n"\n')
        patchelf.chmod(0o755)
        source, target = self.repo / "source", self.repo / "bin" / "shell"
        source.write_bytes(b"\x7fELF")
        with mock.patch.dict(os.environ, {"DOME_NIX_PATCHELF": str(patchelf)}), mock.patch.object(host, "FOLDERS", (str(own),)):
            self.assertFalse(host.fit(other, target))
            self.assertTrue(host.fit(source, target))
            self.assertIn(f"--set-interpreter {host.LOADER} --set-rpath {other} ", calls.read_text())
            before = calls.read_text()
            self.assertTrue(host.fit(source, target))
            self.assertEqual(calls.read_text(), before)
            target.unlink()
            with mock.patch.object(host, "FOLDERS", ()):
                self.assertTrue(host.fit(source, target))
            self.assertIn(f"--set-rpath {own}:{other} ", calls.read_text())
            source.write_text("#!/bin/sh")
            os.utime(source, (1, 1))
            self.assertFalse(host.fit(source, target))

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

    def test_nix_configuration_uses_resolved_paths(self):
        keys = {
            "DOME_NIX": "1",
            "DOME_NIX_RUST": "/nix/rust",
            "DOME_NIX_ZIG": "/nix/zig",
            "DOME_NIX_CC": "/nix/cc",
            "DOME_NIX_CXX": "/nix/cxx",
            "DOME_NIX_AR": "/nix/ar",
            "DOME_NIX_AS": "/nix/as",
            "DOME_NIX_LD": "/nix/ld",
            "DOME_NIX_NM": "/nix/nm",
            "DOME_NIX_OBJCOPY": "/nix/objcopy",
            "DOME_NIX_OBJDUMP": "/nix/objdump",
            "DOME_NIX_RANLIB": "/nix/ranlib",
            "DOME_NIX_READELF": "/nix/readelf",
            "DOME_NIX_STRIP": "/nix/strip",
            "DOME_NIX_ENV": "/nix/env",
            "DOME_NIX_WAYLAND_SCANNER": "/nix/wayland-scanner",
            "DOME_NIX_WAYLAND_PROTOCOLS": "/nix/wayland-protocols",
            "DOME_NIX_INCLUDES": "/nix/include:/nix/include/freetype2",
            "DOME_NIX_LIBDIRS": "/nix/lib",
            "DOME_NIX_SH": "/nix/sh",
            "DOME_NIX_PYTHON": "/nix/python",
            "DOME_NIX_TAR": "/nix/tar",
            "DOME_NIX_ZIG_TARGET": "x86_64-linux-gnu.2.44",
            "DOME_NIX_ZIG_BUILD_TARGET": "x86_64-linux-musl",
            "LD_LIBRARY_PATH": "/usr/lib",
            "DOME_NIX_SYSTEM": "abc123",
            "DOME_NIX_DOWNLOADS": "/nix/sources",
            "DOME_NO_RUST_STATE": "1",
        }
        before = {name: os.environ.get(name) for name in keys}
        os.environ.update(keys)
        try:
            lines = setup.nix_config()
        finally:
            for name, value in before.items():
                if value is None:
                    os.environ.pop(name, None)
                else:
                    os.environ[name] = value
        self.assertIn("nix = 1", lines)
        self.assertIn("rust = /nix/rust", lines)
        self.assertIn("downloads = /nix/sources", lines)
        self.assertIn("include_paths = /nix/include:/nix/include/freetype2", lines)
        self.assertIn("zig_target = x86_64-linux-gnu.2.44", lines)
        self.assertIn("zig_build_target = x86_64-linux-musl", lines)
        self.assertIn("ld_library_path = /usr/lib", lines)
        self.assertIn("python = /nix/python", lines)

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

    def test_prelude_patch_applies_and_fails_loudly(self):
        source = Path(__file__).resolve().parent.parent / "build" / "prelude.patch"
        patch = self.repo / "build" / "prelude.patch"
        patch.parent.mkdir()
        patch.write_text(source.read_text())
        bin_dir = Path(self.tmp.name) / "bin"
        bin_dir.mkdir()
        fake = bin_dir / "buck2"
        snippet = """    # Whether the dependencies' sources are inputs along with their artifacts. Compiles need
    # that (https://github.com/rust-lang/rust/issues/153898). Without it, every artifact is
    # an input of its own, which only suits a small graph.
    sources: bool = True,
) -> (cmd_args, list[(CrateName, Label)]):
    projection = crate_artifacts_projection(toolchain_info, dep_link_strategy, dep_metadata_kind)
    if sources:
"""
        fake.write_text(
            "#!/bin/sh\n"
            "if [ \"$1\" = expand-external-cell ]; then\n"
            "  mkdir -p prelude/rust\n"
            "  cat > prelude/rust/build.bzl <<'EOF'\n" + snippet + "EOF\n"
            "fi\nexit 0\n"
        )
        fake.chmod(0o755)
        with mock.patch.dict(os.environ, {"PATH": f"{bin_dir}:{os.environ['PATH']}", "DOME_NIX_PRELUDE": "", "DOME_BUCK2": ""}):
            setup.prelude()
            self.assertIn("sources: bool = read_root_config(\"dome\", \"service\", \"\") != \"on\" or read_root_config(\"dome\", \"local\", \"\") == \"on\",", (self.repo / "prelude/rust/build.bzl").read_text())
            fake.write_text("#!/bin/sh\nif [ \"$1\" = expand-external-cell ]; then\n  mkdir -p prelude/rust\n  echo changed > prelude/rust/build.bzl\nfi\nexit 0\n")
            fake.chmod(0o755)
            errors = io.StringIO()
            with contextlib.redirect_stderr(errors), self.assertRaises(SystemExit) as stop:
                setup._expand_prelude(self.cache / "dome" / "buck2" / "prelude" / "changed", "changed")
            self.assertEqual(stop.exception.code, 2)
            self.assertIn("prelude patch does not apply", errors.getvalue())


if __name__ == "__main__":
    unittest.main()
