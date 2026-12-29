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
import launcher.release as release_mod
import launcher.remote as remote_mod
import launcher.settings as settings_mod
import launcher.setup as setup_mod
import launcher.ssh as ssh_mod

KEYS = ("DOME_REMOTE", "DOME_REMOTE_SSH", "DOME_REMOTE_SERVER", "DOME_REMOTE_KEY", "DOME_REMOTE_SALT", "BUILDBUDDY_API_KEY", "FAKE_LOG", "FAKE_PROBE", "FAKE_SSH_CODE", "FAKE_RSYNC_CODE")
ENV = ("HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "PATH")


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
        self._path = os.environ["PATH"]
        self.reload()

    def tearDown(self):
        for name, value in self.saved.items():
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value

    def reload(self):
        global settings, setup, affected, remote, ssh, release, main
        settings = importlib.reload(settings_mod)
        settings.ROOT = self.repo
        setup = importlib.reload(setup_mod)
        affected = importlib.reload(affected_mod)
        remote = importlib.reload(remote_mod)
        ssh = importlib.reload(ssh_mod)
        release = importlib.reload(release_mod)
        main = importlib.reload(main_mod)

    def fake(self, probe="OS:Linux\nHAVE:rsync\nHAVE:buck2\n", ssh_code=0, rsync_code=0):
        folder = self.repo.parent / "bin"
        folder.mkdir(exist_ok=True)
        log = self.repo.parent / "fake.log"
        log.write_text("")
        self.fake_log = log
        ssh_path = folder / "ssh"
        ssh_path.write_text(
            "#!/bin/sh\n"
            "python3 - \"$@\" <<'PY'\n"
            "import json, os, sys\n"
            "with open(os.environ['FAKE_LOG'], 'a') as f: f.write(json.dumps(['ssh', *sys.argv[1:]]) + '\\n')\n"
            "cmd = ' '.join(sys.argv[1:])\n"
            "if 'uname' in cmd:\n"
            "    sys.stdout.write(os.environ.get('FAKE_PROBE', ''))\n"
            "    sys.exit(0)\n"
            "sys.exit(int(os.environ.get('FAKE_SSH_CODE', '0')))\n"
            "PY\n"
        )
        ssh_path.chmod(0o755)
        rsync_path = folder / "rsync"
        rsync_path.write_text(
            "#!/bin/sh\n"
            "python3 - \"$@\" <<'PY'\n"
            "import json, os, sys\n"
            "with open(os.environ['FAKE_LOG'], 'a') as f: f.write(json.dumps(['rsync', *sys.argv[1:]]) + '\\n')\n"
            "sys.exit(int(os.environ.get('FAKE_RSYNC_CODE', '0')))\n"
            "PY\n"
        )
        rsync_path.chmod(0o755)
        os.environ["PATH"] = f"{folder}:{self._path}"
        os.environ["FAKE_LOG"] = str(log)
        os.environ["FAKE_PROBE"] = probe
        os.environ["FAKE_SSH_CODE"] = str(ssh_code)
        os.environ["FAKE_RSYNC_CODE"] = str(rsync_code)
        return log

    def recorded(self):
        return [json.loads(line) for line in Path(self.fake_log).read_text().splitlines()]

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

    def test_arguments_are_quoted_for_the_other_shell(self):
        self.fake()
        place = remote.Place("ssh", "user@host", None)
        code = ssh.build(place, "build", ["--release", "a b; touch x"], ["//target"])
        self.assertEqual(code, 0)
        calls = [row for row in self.recorded() if row[0] == "ssh"]
        self.assertEqual(len(calls), 2)
        command = calls[1][2]
        self.assertIn("'a b; touch x'", command)
        self.assertIn("--release", command)
        self.assertIn("//target", command)

    def test_deletes_there_but_keeps_its_results(self):
        self.fake()
        place = remote.Place("ssh", "user@host", None)
        self.assertEqual(ssh.build(place, "build", [], ["//target"]), 0)
        records = self.recorded()
        upload = next(row for row in records if row[0] == "rsync" and "-aL" not in row)
        self.assertIn("--delete", upload)
        self.assertIn("--exclude=/buck-out", upload)
        self.assertIn("--exclude=/target", upload)
        self.assertIn("--exclude=/.buckconfig.local", upload)
        command = [row for row in records if row[0] == "ssh"][1][2]
        self.assertIn("rm -rf buck-out/bin", command)
        pull = next(row for row in records if row[0] == "rsync" and "-aL" in row)
        self.assertIn("-aL", pull)
        self.assertTrue(any(arg.startswith("user@host:~/.cache/dome/remote/") for arg in pull))

    def test_two_worktrees_use_two_folders(self):
        self.fake()
        place = remote.Place("ssh", "user@host", None)
        self.assertEqual(ssh.build(place, "build", [], ["//target"]), 0)
        second = self.repo.parent / "repo2"
        second.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=second, check=True)
        (second / "keep.txt").write_text("x")
        self.repo = second
        self.reload()
        self.assertEqual(ssh.build(place, "build", [], ["//target"]), 0)
        records = self.recorded()
        uploads = [row for row in records if row[0] == "rsync" and "-aL" not in row]
        self.assertEqual(len(uploads), 2)
        destinations = [next(arg for arg in row if arg.startswith("user@host:")) for row in uploads]
        self.assertNotEqual(destinations[0], destinations[1])

    def test_uses_buck2_then_podman_then_docker_then_stops(self):
        place = remote.Place("ssh", "user@host", None)
        for probe, needle, runtime in (
            ("OS:Linux\nHAVE:rsync\nHAVE:buck2\nHAVE:podman\nHAVE:docker\n", "./dome", False),
            ("OS:Linux\nHAVE:rsync\nHAVE:podman\nHAVE:docker\n", "podman run", True),
            ("OS:Linux\nHAVE:rsync\nHAVE:docker\n", "docker run", True),
        ):
            with self.subTest(needle=needle):
                log = self.fake(probe=probe)
                self.assertEqual(ssh.build(place, "build", [], ["//target"]), 0)
                self.fake_log = log
                command = [row for row in self.recorded() if row[0] == "ssh"][1][2]
                self.assertIn(needle, command)
                if runtime:
                    self.assertIn(ssh.pins.IMAGE, command)
                    self.assertIn("--standalone", command)
                    self.assertIn("-v ", command)
                else:
                    self.assertNotIn("--standalone", command)
        err = io.StringIO()
        with self.assertRaises(SystemExit):
            with contextlib.redirect_stderr(err):
                self.fake(probe="OS:Linux\nHAVE:rsync\n")
                ssh.build(place, "build", [], ["//target"])
        self.assertIn("buck2", err.getvalue())
        with self.assertRaises(SystemExit):
            with contextlib.redirect_stderr(io.StringIO()):
                self.fake(probe="OS:Linux\nHAVE:buck2\n")
                ssh.build(place, "build", [], ["//target"])

    def test_linux_programs_need_linux_and_dome_app_needs_a_mac(self):
        place = remote.Place("ssh", "user@host", None)
        err = io.StringIO()
        with self.assertRaises(SystemExit):
            with contextlib.redirect_stderr(err):
                self.fake(probe="OS:Linux\nHAVE:rsync\nHAVE:buck2\n")
                ssh.build(place, "build", [], ["//:dome-app"])
        self.assertIn("Mac", err.getvalue())
        err = io.StringIO()
        with self.assertRaises(SystemExit):
            with contextlib.redirect_stderr(err):
                self.fake(probe="OS:Darwin\nHAVE:rsync\nHAVE:buck2\n")
                ssh.build(place, "build", [], ["//:daemon"])
        self.assertIn("Linux", err.getvalue())
        self.fake(probe="OS:Darwin\nHAVE:rsync\nHAVE:buck2\n")
        self.assertEqual(ssh.build(place, "build", [], ["//:dome-app"]), 0)
        calls = [row for row in self.recorded() if row[0] == "ssh"]
        self.assertEqual(len(calls), 2)

    def test_failed_build_copies_nothing_back(self):
        self.fake(ssh_code=1)
        place = remote.Place("ssh", "user@host", None)
        self.assertEqual(ssh.build(place, "build", [], ["//target"]), 1)
        calls = [row for row in self.recorded() if row[0] == "rsync"]
        self.assertEqual(len(calls), 1)
        self.assertFalse(any("-aL" in row for row in calls))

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

    def test_app_stops_with_local_changes_and_without_github_branch(self):
        (self.repo / "untracked.txt").write_text("x")
        with self.assertRaises(SystemExit):
            release.app()
        (self.repo / "untracked.txt").unlink()
        self.commit({"tracked.txt": "x"})
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                release.app()


if __name__ == "__main__":
    unittest.main()
