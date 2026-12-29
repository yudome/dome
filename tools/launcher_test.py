import contextlib
import importlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import launcher.affected as affected_mod
import launcher.main as main_mod
import launcher.remote as remote_mod
import launcher.settings as settings_mod
import launcher.setup as setup_mod

KEYS = ("DOME_REMOTE", "DOME_REMOTE_SSH", "DOME_REMOTE_SERVER", "DOME_REMOTE_KEY", "DOME_REMOTE_SALT", "BUILDBUDDY_API_KEY")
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
        self.saved = {name: os.environ.get(name) for name in (*KEYS, *ENV)}
        for name in KEYS:
            os.environ.pop(name, None)
        os.environ["HOME"] = str(self.home)
        os.environ["XDG_CONFIG_HOME"] = str(self.config)
        os.environ["XDG_CACHE_HOME"] = str(self.cache)
        self._git("init", "-q")
        self.reload()

    def tearDown(self):
        for name, value in self.saved.items():
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value

    def reload(self):
        global settings, setup, affected, remote, main
        settings = importlib.reload(settings_mod)
        settings.ROOT = self.repo
        setup = importlib.reload(setup_mod)
        affected = importlib.reload(affected_mod)
        remote = importlib.reload(remote_mod)
        main = importlib.reload(main_mod)

    def _git(self, *args):
        return subprocess.run(["git", *args], cwd=self.repo, capture_output=True, text=True, check=True)

    def commit(self, files):
        for name, text in files.items():
            path = self.repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        self._git("add", "-A")
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "x"], cwd=self.repo, check=True)

    def write_config(self, text):
        settings.FILE.parent.mkdir(parents=True, exist_ok=True)
        settings.FILE.write_text(text)

    def test_file_is_created_once_and_never_changed(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            settings.create()
        self.assertTrue(settings.FILE.is_file())
        text = settings.FILE.read_text()
        self.assertIn("# use = buildbuddy", text)
        self.assertEqual(err.getvalue().count(str(settings.FILE)), 1)
        settings.FILE.write_text(text + "# changed\n")
        with contextlib.redirect_stderr(io.StringIO()) as again:
            settings.create()
        self.assertEqual(settings.FILE.read_text(), text + "# changed\n")
        self.assertEqual(again.getvalue(), "")

    def test_unwritable_config_folder_does_not_stop(self):
        settings.FILE.parent.write_text("not a directory")
        with contextlib.redirect_stderr(io.StringIO()):
            settings.create()
        self.assertTrue(settings.FILE.parent.is_file())

    def test_created_file_loads_with_no_settings(self):
        with contextlib.redirect_stderr(io.StringIO()):
            settings.create()
        self.reload()
        self.assertEqual(settings.remote(), {"use": "buildbuddy", "ssh": "", "server": ""})
        self.assertEqual(settings.load(), settings.DEFAULTS)

    def test_unknown_remote_setting_is_refused(self):
        self.write_config("[remote]\nuse = ssh\nssh = host\nunknown = x\n")
        with self.assertRaises(SystemExit):
            settings.remote()

    def test_flag_beats_environment_beats_file_beats_buildbuddy(self):
        self.write_config("[remote]\nuse = ssh\nssh = filehost\n")
        self.assertEqual(remote.choose("").kind, "ssh")
        self.assertEqual(remote.choose("").address, "filehost")
        os.environ["DOME_REMOTE"] = "server"
        os.environ["DOME_REMOTE_SERVER"] = "grpcs://server.example"
        place = remote.choose("")
        self.assertEqual((place.kind, place.address), ("server", "grpcs://server.example"))
        self.assertEqual(remote.choose("buildbuddy").kind, "buildbuddy")
        os.environ.pop("DOME_REMOTE")
        os.environ.pop("DOME_REMOTE_SERVER")
        os.environ["DOME_REMOTE_SSH"] = "envhost"
        self.assertEqual(remote.choose("ssh").address, "envhost")
        os.environ.pop("DOME_REMOTE_SSH")
        settings.FILE.unlink()
        self.assertEqual(remote.choose("").kind, "buildbuddy")

    def test_ssh_and_server_without_an_address_are_refused(self):
        self.write_config("[remote]\nuse = ssh\n")
        with self.assertRaises(SystemExit):
            remote.choose("")
        with self.assertRaises(SystemExit):
            remote.choose("ssh")
        self.write_config("[remote]\nuse = server\n")
        with self.assertRaises(SystemExit):
            remote.choose("")
        with self.assertRaises(SystemExit):
            remote.choose("server")

    def test_host_starting_with_dash_is_refused(self):
        self.write_config("[remote]\nuse = ssh\nssh = -oProxyCommand=x\n")
        with self.assertRaises(SystemExit):
            remote.choose("ssh")

    def test_key_from_environment_then_git_config(self):
        self._git("config", "buildbuddy.api-key", "git-secret")
        os.environ["BUILDBUDDY_API_KEY"] = "env-secret"
        self.assertEqual(remote.key("buildbuddy"), "env-secret")
        os.environ.pop("BUILDBUDDY_API_KEY")
        self.assertEqual(remote.key("buildbuddy"), "git-secret")
        self._git("config", "--unset", "buildbuddy.api-key")
        self.assertIsNone(remote.key("buildbuddy"))

    def test_server_key_is_only_DOME_REMOTE_KEY(self):
        self._git("config", "buildbuddy.api-key", "git-secret")
        os.environ["BUILDBUDDY_API_KEY"] = "env-secret"
        self.assertIsNone(remote.key("server"))
        os.environ["DOME_REMOTE_KEY"] = "server-secret"
        self.assertEqual(remote.key("server"), "server-secret")

    def test_config_and_repr_never_contain_the_key(self):
        key = "top-secret-key"
        place = remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", key)
        text = remote.config(place)
        self.assertNotIn(key, text)
        self.assertNotIn(key, repr(place))
        self.assertIn("http_headers = x-buildbuddy-api-key:$DOME_RE_KEY", text)
        self.assertIn("tls = true", text)
        server = remote.Place("server", "grpcs://build.example.com", key)
        text = remote.config(server)
        self.assertNotIn(key, text)
        self.assertIn("authorization:Bearer $DOME_RE_KEY", text)
        self.assertIn("tls = true", text)
        plain = remote.Place("server", "grpc://build.example.com", None)
        text = remote.config(plain)
        self.assertNotIn("http_headers", text)
        self.assertIn("tls = false", text)

    def test_new_key_changes_daemon_buster(self):
        first = remote.config(remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", "one"))
        second = remote.config(remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", "two"))
        self.assertNotEqual(first, second)
        for text in (first, second):
            line = next(line for line in text.splitlines() if line.startswith("daemon_buster = "))
            self.assertEqual(len(line.split("= ", 1)[1]), 16)

    def test_sync_drops_deleted_and_renamed_files(self):
        self.commit({"keep.txt": "keep", "old.txt": "old", "sub/gone.txt": "gone"})
        copy = remote.sync()
        self.assertTrue((copy / "old.txt").is_file())
        self.assertTrue((copy / "sub/gone.txt").is_file())
        (self.repo / "old.txt").rename(self.repo / "new.txt")
        (self.repo / "sub/gone.txt").unlink()
        copy = remote.sync()
        self.assertFalse((copy / "old.txt").exists())
        self.assertFalse((copy / "sub/gone.txt").exists())
        self.assertTrue((copy / "new.txt").is_file())
        self.assertEqual((copy / "new.txt").read_text(), "old")

    def test_sync_skips_ignored_and_sends_untracked(self):
        self.commit({".gitignore": "ignored.txt\n", "tracked.txt": "tracked"})
        (self.repo / "ignored.txt").write_text("ignored")
        (self.repo / "untracked.txt").write_text("untracked")
        copy = remote.sync()
        self.assertFalse((copy / "ignored.txt").exists())
        self.assertEqual((copy / "tracked.txt").read_text(), "tracked")
        self.assertEqual((copy / "untracked.txt").read_text(), "untracked")

    def test_sync_keeps_spaces_symlinks_and_exec_bit(self):
        self.commit({"with space.txt": "hello", "run.sh": "#!/bin/sh\n"})
        (self.repo / "run.sh").chmod(0o755)
        (self.repo / "link.txt").symlink_to("with space.txt")
        self.commit({})
        copy = remote.sync()
        self.assertEqual((copy / "with space.txt").read_text(), "hello")
        self.assertTrue((copy / "link.txt").is_symlink())
        self.assertEqual(os.readlink(copy / "link.txt"), "with space.txt")
        self.assertTrue(os.stat(copy / "run.sh").st_mode & 0o111)

    def test_sync_leaves_unchanged_files_untouched(self):
        self.commit({"keep.txt": "keep"})
        copy = remote.sync()
        before = os.stat(copy / "keep.txt")
        copy = remote.sync()
        after = os.stat(copy / "keep.txt")
        self.assertEqual((before.st_ino, before.st_mtime_ns), (after.st_ino, after.st_mtime_ns))

    def test_sync_keeps_buck_out_and_buckconfig_local(self):
        self.commit({"keep.txt": "keep"})
        copy = remote.sync()
        (copy / "buck-out" / "bin").mkdir(parents=True)
        (copy / "buck-out" / "bin" / "x").write_text("x")
        (copy / ".buckconfig.local").write_text("[dome]\n")
        (copy / "target" / "bin").mkdir(parents=True)
        (copy / "target" / "bin" / "y").write_text("y")
        remote.sync()
        self.assertTrue((copy / "buck-out" / "bin" / "x").is_file())
        self.assertTrue((copy / ".buckconfig.local").is_file())
        self.assertTrue((copy / "target" / "bin" / "y").is_file())

    def test_plain_build_ignores_configured_place(self):
        self.write_config("[remote]\nuse = ssh\nssh = host\n")
        with mock.patch.object(main.remote, "choose", side_effect=AssertionError("remote chosen")):
            with mock.patch.object(main, "attempt", return_value=(0, "{}")) as attempt:
                with mock.patch.object(main, "publish") as publish:
                    code = main.build(["//agent/crates/client:client"])
        self.assertEqual(code, 0)
        attempt.assert_called_once()
        publish.assert_called_once_with("{}")

    def test_remote_refuses_jobs_low_memory_and_standalone(self):
        for flags in (["--remote", "--jobs", "2"], ["--remote", "--low-memory"], ["--remote", "--standalone"]):
            with self.subTest(flags=flags):
                with self.assertRaises(SystemExit):
                    main.Options(flags)

    def test_install_run_sim_refuse_remote(self):
        with mock.patch.object(main, "script", side_effect=AssertionError("ran script")):
            for call in (
                lambda: main.install(["--remote"]),
                lambda: main.run(["--remote", "x"]),
                lambda: main.sim(["dome", "--remote"]),
            ):
                with self.assertRaises(SystemExit):
                    call()

    def test_no_login_on_linux_prints_one_line_and_builds_locally(self):
        place = remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", None)
        err = io.StringIO()
        with mock.patch.object(main, "MAC", False):
            with mock.patch.object(main.remote, "choose", return_value=place):
                with mock.patch.object(main.remote, "reachable", side_effect=AssertionError("checked network")) as reachable:
                    with mock.patch.object(main.remote, "run", side_effect=AssertionError("ran remote")):
                        with mock.patch.object(main, "attempt", return_value=(0, "{}")) as attempt:
                            with mock.patch.object(main, "publish"):
                                with contextlib.redirect_stderr(err):
                                    code = main.build(["--remote", "//agent/crates/client:client"])
        self.assertEqual(code, 0)
        reachable.assert_not_called()
        attempt.assert_called_once()
        lines = [line for line in err.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(lines), 1)
        self.assertIn("building locally", lines[0])

    def test_no_login_on_mac_stops_and_names_bb_login_and_build_conf(self):
        place = remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", None)
        err = io.StringIO()
        with mock.patch.object(main, "MAC", True):
            with mock.patch.object(main.remote, "choose", return_value=place):
                with mock.patch.object(main, "attempt", side_effect=AssertionError("built locally")):
                    with contextlib.redirect_stderr(err):
                        with self.assertRaises(SystemExit):
                            main.build(["--remote", "//agent/crates/client:client"])
        self.assertIn("bb login", err.getvalue())
        self.assertIn("build.conf", err.getvalue())

    def test_compile_error_is_not_retried_locally(self):
        place = remote.Place("buildbuddy", "grpc://remote.buildbuddy.io:443", "key")
        with mock.patch.object(main.remote, "choose", return_value=place):
            with mock.patch.object(main.remote, "reachable", return_value=True):
                with mock.patch.object(main.remote, "run", return_value=(1, "")) as run:
                    with mock.patch.object(main, "attempt", side_effect=AssertionError("built locally")):
                        code = main.build(["--remote", "//agent/crates/client:client"])
        self.assertEqual(code, 1)
        run.assert_called_once()

    def test_publish_copies_programs_from_the_copy_to_target_bin(self):
        copy = self.cache / "remote" / "somewhere"
        relative = Path("buck-out/v2/art/root/deadbeef/daemon/__daemon__/out/yudaemond")
        source = copy / relative
        source.parent.mkdir(parents=True)
        source.write_text("binary")
        source.chmod(0o755)
        text = json.dumps({"root//daemon:yudaemond": str(relative)})
        main.publish(text, home=copy)
        target = self.repo / "target" / "bin" / "daemon" / "yudaemond"
        self.assertTrue(target.is_file())
        self.assertFalse(target.is_symlink())
        self.assertEqual(target.read_text(), "binary")
        self.assertTrue(os.stat(target).st_mode & 0o111)


if __name__ == "__main__":
    unittest.main()
