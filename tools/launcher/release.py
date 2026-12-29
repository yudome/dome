import os
import re
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

from . import setup
from .settings import ROOT

SEMVER = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)\Z")
TAG = re.compile(r"v?(\d+)\.(\d+)\.(\d+)")


def bump(tags, part):
    if part not in ("patch", "minor", "major"):
        setup.die(f"unknown release part: {part}")
    found = []
    for tag in tags:
        match = TAG.fullmatch(tag)
        if match:
            found.append(tuple(int(part) for part in match.groups()))
    if not found:
        return "0.1.0"
    major, minor, patch = max(found)
    if part == "major":
        return f"{major + 1}.0.0"
    if part == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def check(version, tags):
    if not isinstance(version, str) or not SEMVER.match(version):
        setup.die(f"version must be X.Y.Z, not {version!r}")
    if version in tags or f"v{version}" in tags:
        setup.die(f"version {version} already has a tag")
    return version


def _tags():
    done = subprocess.run(["git", "tag", "--list"], cwd=ROOT, capture_output=True, text=True)
    if done.returncode:
        setup.die(f"git tag --list failed: {done.stderr.strip()[-600:]}")
    return done.stdout.splitlines()


def main(args):
    part = "patch"
    chosen_part = None
    version = None
    name = None
    notes_text = None
    draft = False
    index = 0
    while index < len(args):
        arg = args[index]
        if arg == "--minor":
            if chosen_part:
                setup.die("pick only one of --minor or --major")
            chosen_part = part = "minor"
        elif arg == "--major":
            if chosen_part:
                setup.die("pick only one of --minor or --major")
            chosen_part = part = "major"
        elif arg in ("--version", "--name", "--notes"):
            if index + 1 >= len(args):
                setup.die(f"{arg} needs a value")
            index += 1
            value = args[index]
            if arg == "--version":
                version = value
            elif arg == "--name":
                name = value
            else:
                notes_text = value
        elif arg.startswith("--version="):
            version = arg.split("=", 1)[1]
        elif arg.startswith("--name="):
            name = arg.split("=", 1)[1]
        elif arg.startswith("--notes="):
            notes_text = arg.split("=", 1)[1]
        elif arg == "--draft":
            draft = True
        else:
            setup.die(f"unknown release option: {arg}")
        index += 1
    if version is not None and chosen_part:
        setup.die("--version cannot be combined with --minor or --major")
    if version is not None:
        check(version, _tags())
    command = ["gh", "workflow", "run", "release.yml", "--ref", "main"]
    if version is not None:
        command += ["-f", f"version={version}"]
    else:
        command += ["-f", f"part={part}"]
    if name is not None:
        command += ["-f", f"name={name}"]
    if notes_text is not None:
        command += ["-f", f"notes={notes_text}"]
    if draft:
        command += ["-f", "draft=true"]
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    if done.returncode:
        if done.stderr:
            print(done.stderr.strip(), file=sys.stderr)
        return done.returncode
    lines = [line for line in (done.stdout or "").splitlines() if line.strip()]
    link = lines[-1].strip() if lines and lines[-1].strip().startswith("http") else ""
    if not link:
        found = subprocess.run(
            ["gh", "run", "list", "--workflow", "release.yml", "--limit", "1", "--json", "url", "--jq", ".[0].url"],
            cwd=ROOT, capture_output=True, text=True,
        )
        if found.returncode == 0:
            link = found.stdout.strip()
    if link:
        print(link)
    return 0


def notes(args):
    version = None
    auto = False
    for arg in args:
        if arg == "--auto":
            auto = True
        elif arg.startswith("-"):
            setup.die(f"unknown notes option: {arg}")
        elif version is None:
            version = arg
        else:
            setup.die("usage: nix run .#notes -- VERSION [--auto]")
    if not version:
        setup.die("usage: nix run .#notes -- VERSION [--auto]")
    tag = version if version.startswith("v") else f"v{version}"
    if auto:
        done = subprocess.run(
            ["gh", "api", "--method", "POST", "repos/{owner}/{repo}/releases/generate-notes", "-f", f"tag_name={tag}", "--jq", ".body"],
            cwd=ROOT, capture_output=True, text=True,
        )
        if done.returncode:
            if done.stderr:
                print(done.stderr.strip(), file=sys.stderr)
            return done.returncode
        body = done.stdout
        with tempfile.TemporaryDirectory() as folder:
            file = Path(folder) / "notes.txt"
            file.write_text(body)
            done = subprocess.run(["gh", "release", "edit", tag, "--notes-file", str(file)], cwd=ROOT)
            return done.returncode
    done = subprocess.run(
        ["gh", "release", "view", tag, "--json", "body", "--jq", ".body"],
        cwd=ROOT, capture_output=True, text=True,
    )
    if done.returncode:
        if done.stderr:
            print(done.stderr.strip(), file=sys.stderr)
        return done.returncode
    original = done.stdout
    editor = os.environ.get("EDITOR")
    if not editor:
        setup.die("EDITOR is not set")
    with tempfile.TemporaryDirectory() as folder:
        file = Path(folder) / "notes.txt"
        file.write_text(original)
        done = subprocess.run([*shlex.split(editor), str(file)], cwd=ROOT)
        if done.returncode:
            return done.returncode
        updated = file.read_text()
        if updated == original:
            return 0
        done = subprocess.run(["gh", "release", "edit", tag, "--notes-file", str(file)], cwd=ROOT)
        return done.returncode
