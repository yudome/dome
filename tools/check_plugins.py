#!/usr/bin/env python3
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import root, target_bin


def daemon_path():
    if os.environ.get("DOME_DAEMON"):
        return Path(os.environ["DOME_DAEMON"])
    candidates = [root() / "daemon" / "yudaemond", target_bin("daemon", "yudaemond")]
    srcdir = os.environ.get("TEST_SRCDIR")
    ws = os.environ.get("TEST_WORKSPACE")
    if srcdir and ws:
        candidates.insert(0, Path(srcdir) / ws / "daemon" / "yudaemond")
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    return target_bin("daemon", "yudaemond")


def trim(text):
    return (text or "").strip()


def color_keys(repo):
    keys = set()
    for file in (repo / "settings").glob("*.toml"):
        text = file.read_text()
        for match in re.finditer(r'(?m)^\s*(\w+)\s*=\s*"(#[0-9a-fA-F]+)"', text):
            name, hex_value = match.group(1), match.group(2)
            if len(hex_value) - 1 in (6, 8):
                keys.add(name)
    return keys


def constraint(text):
    if not isinstance(text, str):
        return None, "requires.hyprland must be a string"
    text = trim(text)
    match = re.match(r"^(>=)\s*(.+)$", text)
    if not match:
        match = re.match(r"^(<=)\s*(.+)$", text)
    if not match:
        match = re.match(r"^([<>=])\s*(.+)$", text)
    if not match:
        operator, version = "=", text
    else:
        operator, version = match.group(1), match.group(2)
    version = trim(version)
    if not re.match(r"^\d+\.?\d*\.?\d*$", version):
        return None, "bad requires.hyprland constraint " + text
    parts = [int(x) for x in re.findall(r"\d+", version)]
    return operator or "=", parts


def parse_version(text):
    return [int(x) for x in re.findall(r"\d+", text)[:3]]


def satisfies(have, operator, want):
    width = max(len(have), len(want))
    have = have + [0] * (width - len(have))
    want = want + [0] * (width - len(want))
    for i in range(width):
        if have[i] != want[i]:
            if operator == ">=":
                return have[i] > want[i]
            if operator == "<=":
                return have[i] < want[i]
            if operator == ">":
                return have[i] > want[i]
            if operator == "<":
                return have[i] < want[i]
            return False
    return operator in (">=", "<=", "=")


def manifest(repo, daemon, plugin_dir):
    if not daemon.is_file():
        return None, "build yudaemond first: it validates the manifest"
    result = subprocess.run(
        ["sh", "-c", f"'{daemon}' plugin manifest '{plugin_dir}' || true"],
        capture_output=True, text=True,
    )
    try:
        data = json.loads(result.stdout or "{}")
    except Exception:
        data = {}
    if not data.get("ok"):
        return None, data.get("error") or "yudaemond rejected plugin.toml"
    if data.get("build", "") == "":
        data["build"] = None
    if data.get("hyprland", "") != "":
        data["requires"] = {"hyprland": data.get("hyprland")}
    return data, None


def is_binary(path):
    suffix = path.suffix.lower()
    if suffix in (".so", ".bin", ".o", ".a", ".dylib", ".dll", ".exe"):
        return True
    try:
        with open(path, "rb") as f:
            return f.read(4) == b"\x7fELF"
    except OSError:
        return False


def source_only(plugin_dir):
    for file in sorted(plugin_dir.rglob("*")):
        if not file.is_file():
            continue
        rel = file.relative_to(plugin_dir).as_posix()
        if is_binary(file):
            return "binary in plugin folder: " + rel
    return None


def run_build(plugin_dir, data):
    out = Path(tempfile.gettempdir()) / f"yudae-{plugin_dir.name}-{int(time.time())}"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)
    before = {f.relative_to(plugin_dir).as_posix() for f in plugin_dir.rglob("*") if f.is_file()}
    if data.get("build") is None:
        for item in data.get("provides", []):
            source = plugin_dir / item
            if not source.is_file():
                return None, "missing " + item
            dest = out / item
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
        return out, None
    env = os.environ.copy()
    env["OUT"] = str(out)
    command = f"cd '{plugin_dir}' && {data['build']} 2>&1; echo EXIT:$?"
    result = subprocess.run(["sh", "-c", command], capture_output=True, text=True, env=env)
    output = result.stdout or ""
    match = re.search(r"EXIT:(\d+)\s*$", output)
    code = int(match.group(1)) if match else None
    if code != 0:
        lines = output.splitlines()
        last = "\n".join(lines[-12:])
        return None, "build failed:\n" + last
    for item in data.get("provides", []):
        if not (out / item).is_file():
            return None, "build did not write " + item
    for file in plugin_dir.rglob("*"):
        if not file.is_file():
            continue
        rel = file.relative_to(plugin_dir).as_posix()
        if rel not in before and not file.is_symlink():
            return None, "build wrote into the plugin folder: " + rel
    return out, None


def check_theme(repo, plugin_dir, data, out):
    provides = data.get("provides", [])
    if "theme.toml" not in provides:
        return "theme plugin must provide theme.toml"
    if not (out / "theme.toml").is_file():
        return "build did not write theme.toml"
    theme = data.get("theme")
    if not isinstance(theme, dict):
        return "bad theme.toml"
    allowed = color_keys(repo)
    sections = 0
    for section, entries in theme.items():
        if not isinstance(entries, dict):
            continue
        count = 0
        for name, value in entries.items():
            count += 1
            if isinstance(value, bool):
                continue
            if name not in allowed:
                return f"theme color {section}.{name} is not a shell setting"
            if not isinstance(value, str) or not re.match(r"^#[0-9a-fA-F]+$", value):
                return f"theme color {section}.{name} is not #rrggbb or #aarrggbb"
            if len(value) - 1 not in (6, 8):
                return f"theme color {section}.{name} is not #rrggbb or #aarrggbb"
        if count > 0:
            sections += 1
    if sections == 0:
        return "theme.toml needs at least one color table"
    return None


def check_hypr(plugin_dir, data):
    for item in data.get("provides", []):
        if item.endswith(".so") or item.endswith(".bin"):
            return None
    return "hypr plugin must provide a .so or .bin"


def check_zsh(data, out):
    if shutil.which("zsh") is None:
        return "zsh is missing"
    found = False
    for item in data.get("provides", []):
        if not item.endswith(".zsh"):
            continue
        found = True
        result = subprocess.run(["sh", "-c", f"zsh -n '{out / item}' 2>&1; echo EXIT:$?"], capture_output=True, text=True)
        output = result.stdout or ""
        match = re.search(r"EXIT:(\d+)\s*$", output)
        if not match or int(match.group(1)) != 0:
            body = trim(re.sub(r"EXIT:\d+\s*$", "", output))
            return f"zsh syntax error in {item}:\n{body}"
    if not found:
        return "zsh plugin must provide a .zsh file"
    return None


def check_transition(repo, daemon, plugin_dir):
    shader = plugin_dir / "transition.frag"
    if not shader.is_file():
        return "transition plugin needs transition.frag"
    if not daemon.is_file():
        return "build yudaemond first: it compiles the shader"
    result = subprocess.run(
        ["sh", "-c", f"'{daemon}' transition check '{shader}' 2>&1; echo EXIT:$?"],
        capture_output=True, text=True,
    )
    output = result.stdout or ""
    match = re.search(r"EXIT:(\d+)\s*$", output)
    if not match or int(match.group(1)) != 0:
        return "shader does not compile:\n" + trim(re.sub(r"EXIT:\d+\s*$", "", output))
    return None


def check_wallpaper(plugin_dir, data):
    for arg in data.get("command", []):
        if not arg.startswith("/") and not arg.startswith("-") and ("." in arg or "/" in arg):
            file = plugin_dir / arg
            if ".." in arg or not file.is_file():
                return "command references a missing file: " + arg
    preview = plugin_dir / "preview.png"
    if preview.is_file():
        if preview.read_bytes()[:8] != b"\x89PNG\r\n\x1a\n":
            return "preview.png is not a png"
    return None


def check(repo, root_dir, daemon):
    if not root_dir.is_dir():
        return "missing " + str(root_dir)
    count = 0
    for plugin_dir in sorted([p for p in root_dir.iterdir() if p.is_dir() and not p.name.startswith(".")]):
        count += 1
        name = plugin_dir.name
        data, why = manifest(repo, daemon, plugin_dir)
        if not data:
            return f"{name}: {why}"
        have = hyprland_version()
        req = data.get("requires", {}).get("hyprland") if isinstance(data.get("requires"), dict) else None
        if req:
            operator, want = constraint(req)
            if operator is None:
                return f"{name}: {want}"
            if have != "" and not satisfies(parse_version(have), operator, want):
                return f"{name}: hyprland {have} does not satisfy {req}"
        bad = source_only(plugin_dir)
        if bad:
            return f"{name}: {bad}"
        kind = data.get("kind")
        if kind == "wallpaper":
            bad = check_wallpaper(plugin_dir, data)
            if bad:
                return f"{name}: {bad}"
            print(f"ok {name} ({kind}, terminal)")
        elif kind == "transition":
            bad = check_transition(repo, daemon, plugin_dir)
            if bad:
                return f"{name}: {bad}"
            print(f"ok {name} ({kind})")
        elif kind == "hypr" and have == "":
            print(f"skip {name} (hyprland missing)")
            print(f"ok {name} ({kind})")
        else:
            out, build_why = run_build(plugin_dir, data)
            if not out:
                return f"{name}: {build_why}"
            if kind == "theme":
                bad = check_theme(repo, plugin_dir, data, out)
            elif kind == "hypr":
                bad = check_hypr(plugin_dir, data)
            elif kind == "zsh":
                bad = check_zsh(data, out)
            shutil.rmtree(out, ignore_errors=True)
            if bad:
                return f"{name}: {bad}"
            print(f"ok {name} ({kind})")
    print(f"{root_dir.name}: {count} checked")
    return None


_hypr_cache = None


def hyprland_version():
    global _hypr_cache
    if _hypr_cache is None:
        result = subprocess.run(
            ["sh", "-c", "pkg-config --modversion hyprland 2>/dev/null || true"],
            capture_output=True, text=True,
        )
        _hypr_cache = trim(result.stdout)
    return _hypr_cache


def main():
    repo = root()
    daemon = daemon_path()
    for root_dir in [repo / "plugins", repo / "templates"]:
        why = check(repo, root_dir, daemon)
        if why:
            print("plugin check failed: " + why)
            raise SystemExit(1)


if __name__ == "__main__":
    main()
