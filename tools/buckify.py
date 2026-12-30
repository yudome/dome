#!/usr/bin/env python3
import glob
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKSPACES = {"desktop": "desktop", "agent": "daemon/agent"}
PLAIN_FIXUP = "buildscript.run = true\n"
TABLES = ["dependencies", "build-dependencies", "dev-dependencies"]


def spec(value):
    return {"version": value} if isinstance(value, str) else dict(value)


def merge(into, name, new, where):
    features = set(new.get("features", []))
    defaults = new.get("default-features", True)
    base = {k: v for k, v in new.items() if k not in ("features", "default-features", "optional")}
    old = into.get(name)
    if old:
        same = {k: v for k, v in old.items() if k not in ("features", "default-features")}
        if same != base:
            raise SystemExit(f"{where}: {name} is asked for as {base} and as {same}")
        features |= set(old["features"])
        defaults = defaults or old["default-features"]
    into[name] = {**base, "features": sorted(features), "default-features": defaults}


def collect(workspace):
    source_dir = WORKSPACES[workspace]
    manifest = tomllib.loads((ROOT / source_dir / "Cargo.toml").read_text())
    shared = manifest["workspace"].get("dependencies", {})
    folders = [Path(p) for m in manifest["workspace"]["members"] for p in glob.glob(str(ROOT / source_dir / m))]
    seen, plain, targets, members = set(), {}, {}, {}
    while folders:
        folder = folders.pop().resolve()
        if folder in seen:
            continue
        seen.add(folder)
        member = tomllib.loads((folder / "Cargo.toml").read_text())
        own = members[folder.relative_to(ROOT).as_posix()] = {"crate": member["package"]["name"].replace("-", "_"), "normal": [], "dev": []}
        groups = [(plain, member)]
        groups += [(targets.setdefault(cfg, {}), tables) for cfg, tables in member.get("target", {}).items()]
        for into, tables in groups:
            for table in TABLES:
                for name, value in tables.get(table, {}).items():
                    value = spec(value)
                    home = folder
                    if value.pop("workspace", False):
                        base = spec(shared[name])
                        value["features"] = base.get("features", []) + value.get("features", [])
                        value = {**base, **value}
                        home = ROOT / source_dir
                    label = f"//third-party/{workspace}:{name}"
                    if "path" in value:
                        other = (home / value["path"]).resolve()
                        folders.append(other)
                        place = other.relative_to(ROOT).as_posix()
                        label = f"//{place}:{other.name}" + ("-app" if workspace == "desktop" and place.startswith("daemon/agent/") else "")
                    else:
                        merge(into, name, value, folder)
                    kind = {"dependencies": "normal", "dev-dependencies": "dev"}.get(table)
                    if not kind or value.get("optional"):
                        continue
                    if tables is member:
                        own[kind].append(label)
                    elif name not in member.get(table, {}):
                        raise SystemExit(f"{folder}: {name} is asked for on one system only")
    return plain, targets, members


def write_members(folder, workspace, members):
    lines = ["MEMBERS = {"]
    for path, member in sorted(members.items()):
        lines += [f'    "{path}": {{', f'        "crate": "{member["crate"]}",']
        for kind in ("dev", "normal"):
            lines += [f'        "{kind}": [', *[f'            "{label}",' for label in sorted(set(member[kind]))], "        ],"]
        lines.append("    },")
    (folder / "members.bzl").write_text("\n".join([*lines, "}"]) + "\n")


def write_manifest(folder, plain, targets):
    lines = ["[package]", 'name = "third-party"', 'version = "0.0.0"', 'edition = "2024"', "", "[lib]", 'path = "none.rs"', "", "[workspace]", 'resolver = "2"']
    tables = [("dependencies", plain)] + [(f"target.'{cfg}'.dependencies", deps) for cfg, deps in sorted(targets.items()) if deps]
    for title, deps in tables:
        lines += ["", f"[{title}]"]
        for name, value in sorted(deps.items()):
            fields = ", ".join(f"{k} = {json.dumps(v)}" for k, v in value.items())
            lines.append(f"{name} = {{ {fields} }}")
    (folder / "Cargo.toml").write_text("\n".join(lines) + "\n")


def packages(lock):
    return {(p["name"], p["version"], p.get("source"), p.get("checksum")) for p in tomllib.loads(lock.read_text())["package"] if "source" in p}


def write_fixups(fixups, found):
    scripts, plain = {}, set()
    for package in found:
        if any("custom-build" in target["kind"] for target in package["targets"]):
            scripts.setdefault(package["name"], []).append(package["version"])
        else:
            plain.add(package["name"])
    for name, versions in scripts.items():
        file = fixups / name / "fixups.toml"
        text = PLAIN_FIXUP
        if name in plain:
            text = "\n".join(f"['cfg(version = \"={version}\")']\n{PLAIN_FIXUP}" for version in sorted(versions))
        if not file.exists() or file.read_text() == PLAIN_FIXUP:
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text)


def slice_repos(file):
    text = file.read_text()
    used = {}

    def one(match):
        repo, root = match["repo"], match["root"]
        crate = re.match(r"crates/[^/]+", root)[0]
        used.setdefault(repo, set()).add(crate)
        return match[0].replace(f'srcs = [":{repo}.git"]', 'srcs = []').replace(
            "    edition =", f'    mapped_srcs = {{":{repo}.git[{crate}]": "{repo}/{crate}"}},\n    edition =', 1
        )

    text = re.sub(r'    srcs = \[":(?P<repo>[^"]+)\.git"\],\n(?:    [^\n]*\n)*?    crate_root = "(?P=repo)/(?P<root>[^"]+)",\n    edition =', one, text)
    if re.search(r'srcs = \[":[^"]+\.git"\]', text):
        raise SystemExit(f"{file}: a crate still takes a whole repository")
    for repo, crates in used.items():
        names = "".join(f'        "{crate}",\n' for crate in sorted(crates))
        text = re.sub(rf'(    name = "{re.escape(repo)}\.git",\n(?:    (?!sub_targets)[^\n]*\n)*)(?:    sub_targets = \[[^\]]*\],\n)?', lambda m: f"{m[1]}    sub_targets = [\n{names}    ],\n", text, count=1)
    file.write_text(text)


def buckify(workspace):
    folder = ROOT / "third-party" / workspace
    plain, targets, members = collect(workspace)
    write_manifest(folder, plain, targets)
    write_members(folder, workspace, members)
    lock = folder / "Cargo.lock"
    source = ROOT / WORKSPACES[workspace] / "Cargo.lock"
    shutil.copyfile(source, lock)
    run = subprocess.run(["cargo", "metadata", "--format-version=1", f"--manifest-path={folder / 'Cargo.toml'}"], check=True, stdout=subprocess.PIPE)
    write_fixups(folder / "fixups", json.loads(run.stdout)["packages"])
    extra = packages(lock) - packages(source)
    if extra:
        raise SystemExit(f"{workspace}: not in {source}: {sorted(p[:2] for p in extra)}")
    run = subprocess.run(["reindeer", "buckify"], cwd=folder, stderr=subprocess.PIPE, text=True)
    unused = re.findall(r"(fixups/\S+/fixups\.toml) line \d+: unused buildscript fixup", run.stderr)
    if unused:
        for file in unused:
            (folder / file).unlink()
        run = subprocess.run(["reindeer", "buckify"], cwd=folder, stderr=subprocess.PIPE, text=True)
    if run.returncode:
        raise SystemExit(run.stderr)
    slice_repos(folder / "BUCK")


if __name__ == "__main__":
    for workspace in sys.argv[1:] or WORKSPACES:
        buckify(workspace)
