#!/usr/bin/env python3
import os
import shutil
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import bazel, die, prefix, root, run, target_bin, xdg_data_home

RELEASE = ["--config=release"]


def install_file(src, dst, mode=0o755):
    src = Path(src)
    dst = Path(dst)
    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_name(dst.name + ".new")
    shutil.copyfile(src, tmp)
    os.chmod(tmp, mode)
    os.replace(tmp, dst)


def install_daemon():
    bazel(["build", *RELEASE, "//daemon:yudaemond", "//lib/yudae:yudae-clock.so", "//assets:launcher-index"])
    prefix_dir = prefix()
    bindir = prefix_dir / "bin"
    yudaemond = target_bin("daemon", "yudaemond")
    shim = target_bin("lib/yudae", "yudae-clock.so")
    install_file(yudaemond, bindir / "yudaemond")
    if shim.is_file():
        install_file(shim, prefix_dir / "lib" / "yudae" / "yudae-clock.so")
    link = bindir / "yudae"
    if link.exists() and not link.is_symlink():
        die(f"refused {link}: a real file is there")
    if link.is_symlink() or link.exists():
        link.unlink()
    os.symlink(bindir / "yudaemond", link)
    print(f"installed {bindir / 'yudaemond'} and linked {link}")
    live = Path.home() / ".local" / "bin"
    if bindir.resolve() == live.resolve():
        result = subprocess.run([str(link), "restart"])
        if result.returncode != 0:
            print("yudae restart failed; run it by hand")


def install_dome():
    bazel(["build", *RELEASE, "//desktop/shell:shell"])
    install_file(target_bin("desktop/shell", "dome-shell"), prefix() / "bin" / "dome-shell")


def install_lupa():
    bazel([
        "build",
        *RELEASE,
        "//agent/crates/agentd:agentd",
        "//agent/crates/lupa:lupa-bin",
        "//agent/crates/voice:dome-speech",
        "//agent/crates/gate:lupa-server",
    ])
    bindir = prefix() / "bin"
    for src, name in [
        (target_bin("agent/crates/agentd", "agentd"), "agentd"),
        (target_bin("agent/crates/lupa", "lupa"), "lupa"),
        (target_bin("agent/crates/voice", "dome-speech"), "dome-speech"),
        (target_bin("agent/crates/gate", "lupa-server"), "lupa-server"),
    ]:
        if src.is_file():
            install_file(src, bindir / name)


def install_lupa_app():
    binary = target_bin("app", "lupa-app")
    if sys.platform == "darwin":
        repo = root()
        bazel(["build", "//app:app"])
        debug = target_bin("app", "lupa-app")
        bundle = repo / "target" / "app" / "Lupa.app"
        icons = repo / "target" / "app" / "lupa.iconset"
        contents = bundle / "Contents"
        if bundle.exists():
            shutil.rmtree(bundle)
        if icons.exists():
            shutil.rmtree(icons)
        icons.mkdir(parents=True, exist_ok=True)
        (contents / "Resources").mkdir(parents=True, exist_ok=True)
        (contents / "MacOS").mkdir(parents=True, exist_ok=True)
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                suffix = "@2x" if scale == 2 else ""
                png = icons / f"icon_{size}x{size}{suffix}.png"
                run([
                    debug, "--scene", "icon-mac", "--settle", "--size", f"{size}x{size}",
                    "--scale", str(scale), "--snap", png,
                ])
        run(["iconutil", "-c", "icns", "-o", contents / "Resources" / "lupa.icns", icons])
        shutil.copyfile(repo / "app" / "Info.plist", contents / "Info.plist")
        bazel(["build", *RELEASE, "//app:app"])
        shutil.copyfile(binary, contents / "MacOS" / "lupa-app")
        os.chmod(contents / "MacOS" / "lupa-app", 0o755)
        run(["codesign", "--force", "--sign", "-", bundle])
        place = Path.home() / "Applications" / "Lupa.app"
        if place.exists():
            shutil.rmtree(place)
        place.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(bundle, place, symlinks=True)
    else:
        bazel(["build", *RELEASE, "//app:app"])
        install_file(binary, prefix() / "lib" / "lupa" / "lupa-app")


def install_lupa_speech():
    venv = xdg_data_home() / "dome" / "speech"
    run(["python3", "-m", "venv", venv])
    pip = venv / "bin" / "pip"
    run([pip, "install", "faster-whisper==1.2.1", "nvidia-cublas-cu12"])
    run([pip, "install", "--force-reinstall", "--no-deps", "onnxruntime-gpu"])
    print(f"installed speech environment at {venv}")


def install_lupa_cursors():
    destination = xdg_data_home() / "yudae" / "lupa-cursors"
    run([sys.executable, root() / "tools" / "lupa_cursors.py", destination])


def install_malta():
    bazel(["build", *RELEASE, "//apps/malta:mt"])
    binary = target_bin("apps/malta", "mt")
    bindir = prefix() / "bin"
    install_file(binary, bindir / "mt")
    install_file(binary, bindir / "malta")


def install_oculus():
    bazel(["build", *RELEASE, "//apps/oculus:oculus"])
    binary = target_bin("apps/oculus", "oculus")
    repo = root()
    if sys.platform == "darwin":
        home = Path.home()
        app = home / "Applications" / "Oculus.app"
        contents = app / "Contents"
        if app.exists():
            shutil.rmtree(app)
        (contents / "MacOS").mkdir(parents=True, exist_ok=True)
        (contents / "Resources").mkdir(parents=True, exist_ok=True)
        shutil.copyfile(repo / "apps/oculus/assets/Info.plist", contents / "Info.plist")
        shutil.copyfile(repo / "apps/oculus/assets/OFL-GoogleSansCode.txt", contents / "Resources" / "OFL-GoogleSansCode.txt")
        exe = contents / "MacOS" / "oculus"
        shutil.copyfile(binary, exe)
        os.chmod(exe, 0o755)
        subprocess.run(["codesign", "--force", "--sign", "-", str(app)])
        bindir = home / ".local" / "bin"
        bindir.mkdir(parents=True, exist_ok=True)
        bin_link = bindir / "oculus"
        if bin_link.is_symlink() or bin_link.exists():
            bin_link.unlink()
        os.symlink(exe, bin_link)
        lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
        if Path(lsregister).is_file():
            subprocess.run([lsregister, "-f", str(app)])
        print(f"installed {app}")
        print(f"linked {bin_link}")
    else:
        prefix_dir = prefix()
        bin_path = prefix_dir / "bin" / "oculus"
        install_file(binary, bin_path)
        apps = prefix_dir / "share" / "applications"
        apps.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(repo / "apps/oculus/assets/oculus.desktop", apps / "oculus.desktop")
        subprocess.run(["update-desktop-database", str(apps)], check=False)
        print(f"installed {bin_path}")
        print(f"installed {apps / 'oculus.desktop'}")


def reexec_root(piece):
    env = os.environ.copy()
    env["DOME_ROOT"] = str(root())
    argv = ["sudo", "env", f"DOME_ROOT={root()}"]
    for key in ("PREFIX", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
        if key in os.environ:
            argv.append(f"{key}={os.environ[key]}")
    argv += [sys.executable, str(Path(__file__).resolve()), piece, "--as-root"]
    result = subprocess.run(argv, env=env)
    raise SystemExit(result.returncode)


def install_fsd():
    repo = root()
    bindir = Path(os.environ.get("PREFIX") or "/usr/local") / "lib" / "yudae"
    if os.geteuid() != 0:
        bazel(["build", *RELEASE, "//daemon:yudaemond"])
        answer = input("Install yudae-fsd and its polkit action? [y/N] ")
        if not answer.lower().startswith("y"):
            print("nothing installed")
            raise SystemExit(1)
        reexec_root("fsd")
        return
    source = repo / "target" / "bin" / "daemon" / "yudaemond"
    for d in (bindir, Path("/usr/share/polkit-1/actions"), Path("/usr/lib/systemd/system")):
        d.mkdir(parents=True, exist_ok=True)
    install_file(source, bindir / "yudaemond")
    install_file(repo / "systemd/system/yudae-fsd.socket", "/usr/lib/systemd/system/yudae-fsd.socket", 0o644)
    install_file(repo / "systemd/system/yudae-fsd.service", "/usr/lib/systemd/system/yudae-fsd.service", 0o644)
    install_file(repo / "systemd/system/org.yudae.policy", "/usr/share/polkit-1/actions/org.yudae.policy", 0o644)
    run(["systemctl", "daemon-reload"])
    run(["systemctl", "enable", "--now", "yudae-fsd.socket"])
    print("installed yudae-fsd")


def install_greeter():
    repo = root()
    if os.geteuid() != 0:
        bazel(["build", *RELEASE, "//desktop/shell:shell"])
        reexec_root("greeter")
        return
    target = subprocess.check_output(
        ["sh", "-c", "getent passwd | awk -F: '$3 >= 1000 && $3 < 65534 { print $1; exit }'"],
        text=True,
    ).strip()
    if not target:
        die("no login user found")
    home = subprocess.check_output(
        ["sh", "-c", f"getent passwd '{target}' | cut -d: -f6"], text=True
    ).strip()
    config = repo / "lockscreen" / "hypr" / "greeter.lua"
    if subprocess.run(["sh", "-c", "command -v start-hyprland"], stdout=subprocess.DEVNULL).returncode != 0:
        die("missing start-hyprland")
    os.chmod(home, os.stat(home).st_mode | 0o001)
    if subprocess.run(["runuser", "-u", "greeter", "--", "test", "-r", str(config)]).returncode != 0:
        die(f"greeter cannot read {config}")
    shell = repo / "target" / "bin" / "desktop" / "shell" / "dome-shell"
    if subprocess.run(["runuser", "-u", "greeter", "--", "test", "-x", str(shell)]).returncode != 0:
        die(f"the greeter cannot run {shell}: run bazel build dome first")
    subprocess.run(["rm", "-rf", "/etc/greetd/quickshell", "/var/lib/quickshell/greeter"])
    subprocess.run(["rmdir", "/var/lib/quickshell"], check=False)
    subprocess.run([
        "rm", "-f", "/etc/greetd/hyprland.lua", "/etc/greetd/start-greeter",
        "/etc/sudoers.d/greeter-power", "/etc/sudoers.d/greeter-logout", "/usr/local/bin/qs-logout",
        "/etc/tmpfiles.d/greetd-greeter.conf", "/etc/polkit-1/rules.d/49-quickshell-greeter.rules",
    ])
    run(["usermod", "-aG", "video,render,input", "greeter"])
    run(["install", "-d", "-m", "700", "-o", "greeter", "-g", "greeter", "/var/lib/greetd"])
    run(["install", "-d", "-m", "755", "/etc/polkit-1/rules.d"])
    Path("/etc/polkit-1/rules.d/49-dome-greeter.rules").write_text(f"""polkit.addRule(function (action, subject) {{
	if (action.id == "org.freedesktop.systemd1.manage-units" &&
		subject.user == "{target}" &&
		action.lookup("unit") == "greetd.service" &&
		action.lookup("verb") == "start") {{
		return polkit.Result.YES;
	}}
	if (subject.user == "greeter" &&
		(action.id == "org.freedesktop.login1.power-off" ||
		 action.id == "org.freedesktop.login1.power-off-multiple-sessions" ||
		 action.id == "org.freedesktop.login1.reboot" ||
		 action.id == "org.freedesktop.login1.reboot-multiple-sessions")) {{
		return polkit.Result.YES;
	}}
}});
""")
    os.chmod("/etc/polkit-1/rules.d/49-dome-greeter.rules", 0o644)
    faillock = Path("/etc/security/faillock.conf")
    if not Path("/etc/security/faillock.conf.bak").exists():
        run(["cp", "-a", str(faillock), "/etc/security/faillock.conf.bak"])
    faillock.write_text("deny = 3\nunlock_time = 3\n")
    Path("/etc/greetd").mkdir(parents=True, exist_ok=True)
    if not Path("/etc/greetd/config.toml.bak").exists():
        run(["cp", "-a", "/etc/greetd/config.toml", "/etc/greetd/config.toml.bak"])
    Path("/etc/sysctl.d/60-greeter-quiet.conf").write_text("kernel.printk = 1 4 1 7\n")
    subprocess.run(["sysctl", "-q", "-p", "/etc/sysctl.d/60-greeter-quiet.conf"], check=False)
    Path("/etc/greetd/config.toml").write_text(f"""[terminal]
vt = 1
switch = false
[default_session]
command = "sh -c 'printf \\"\\\\033[2J\\\\033[H\\\\033[?25l\\"; exec env HOME=/var/lib/greetd DOTFILES_REPO={repo} QS_GREETER_USER={target} start-hyprland -- --config {config} >/var/lib/greetd/hyprland.log 2>&1'"
user = "greeter"
[initial_session]
command = "env YUDAE_LOCK_AT_START=1 {repo}/lockscreen/session {home}/.local/state/session.log /usr/bin/start-hyprland"
user = "{target}"
""")
    subprocess.run(["faillock", "--user", target, "--reset"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["systemctl", "disable", "sddm"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["systemctl", "enable", "greetd"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    print(f"greeter installed for {target}; boot logs straight in and starts locked")
    print("your current session is untouched; reboot to test.")
    print("rollback: restore /etc/greetd/config.toml.bak and /etc/security/faillock.conf.bak, disable greetd and enable sddm")


def main():
    args = [a for a in sys.argv[1:] if a != "--as-root"]
    piece = args[0] if args else ""
    if piece == "daemon":
        install_daemon()
    elif piece == "dome":
        install_dome()
    elif piece in ("lupa", "lupa-agent"):
        install_lupa()
    elif piece == "lupa-app":
        install_lupa_app()
    elif piece == "lupa-cursors":
        install_lupa_cursors()
    elif piece == "lupa-speech":
        install_lupa_speech()
    elif piece == "malta":
        install_malta()
    elif piece == "oculus":
        install_oculus()
    elif piece == "fsd":
        install_fsd()
    elif piece == "greeter":
        install_greeter()
    elif piece in ("", "all"):
        install_daemon()
        install_dome()
        install_lupa()
        install_lupa_app()
        install_lupa_cursors()
    else:
        die(f"unknown install piece {piece}")


if __name__ == "__main__":
    main()
