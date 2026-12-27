#!/usr/bin/env python3
import os
import subprocess
from pathlib import Path

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root


def main():
    repo = root()
    home = Path.home()
    failed = 0

    def link_one(src, dst):
        nonlocal failed
        src = Path(src)
        dst = Path(dst)
        if dst.is_symlink():
            if os.readlink(dst) == str(src):
                return
            dst.unlink()
        elif dst.exists():
            print(f"refused {dst}: a real file is there")
            failed = 1
            return
        dst.parent.mkdir(parents=True, exist_ok=True)
        os.symlink(src, dst)
        print(f"linked {dst} -> {src}")

    config = repo / "config"
    entries = []
    for entry in sorted(config.iterdir(), key=lambda p: p.name):
        if entry.name.startswith(".") or entry.name == "hyprland-mimeapps.list":
            continue
        entries.append(entry)
    claude = config / ".claude"
    if claude.exists():
        entries.append(claude)
    mimeapps = config / "hyprland-mimeapps.list"
    old_mimeapps = home / ".config" / "hyprland-mimeapps.list"
    if old_mimeapps.is_symlink() and os.readlink(old_mimeapps) == str(mimeapps):
        old_mimeapps.unlink()
    for entry in entries:
        link_one(entry, home / ".config" / entry.name)
    link_one(mimeapps, home / ".local" / "share" / "applications" / "hyprland-mimeapps.list")
    link_one(repo / "hypr", home / ".config" / "hypr")
    if (repo / ".git").is_dir():
        subprocess.run(["git", "-C", str(repo), "config", "core.hooksPath", ".githooks"], check=False)
    for unit in [
        "yudaemond.service",
        "yudae-plugins.service",
        "yudae-plugins.path",
        "agentd.service",
        "agentd.socket",
        "lupa-server.service",
    ]:
        link_one(repo / "systemd" / "user" / unit, home / ".config" / "systemd" / "user" / unit)
    files = [
        ("config/applications/lupa.desktop", ".local/share/applications/lupa.desktop"),
        ("app/icons/lupa.png", ".local/share/icons/hicolor/512x512/apps/lupa.png"),
        ("systemd/user/org.kde.kded6.service", ".local/share/dbus-1/services/org.kde.kded6.service"),
        ("desktop/shell/assets/providers/opencode.svg", ".local/share/icons/hicolor/scalable/apps/opencode.svg"),
        ("desktop/shell/assets/providers/claude.svg", ".local/share/icons/hicolor/scalable/apps/claude.svg"),
        ("desktop/shell/assets/providers/codex.svg", ".local/share/icons/hicolor/scalable/apps/codex.svg"),
        ("desktop/shell/assets/providers/opencode-logo.png", ".local/share/icons/hicolor/256x256/apps/opencode.png"),
    ]
    for src, dst in files:
        link_one(repo / src, home / dst)
    if failed:
        raise SystemExit("link incomplete")


if __name__ == "__main__":
    main()
