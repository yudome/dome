import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

MOUNT = 'mount --bind "$1" "$2" && mount --bind "$3" "$2/$4" && cd "$2" && shift 4 && exec "$@"'


def spread(args):
    for arg in args:
        if arg.startswith("@"):
            yield from spread(Path(arg[1:]).read_text().splitlines())
        else:
            yield arg


def began(state, here):
    found = [time.time()]
    for record in (Path(state).parent / "builds").iterdir():
        try:
            os.kill(int(record.name), 0)
            build = json.loads(record.read_text())
        except (OSError, ValueError):
            continue
        if build["workspace"] == here:
            found.append(build["started"])
    return min(found)


def compile_here(state, sources, fixed, command, env):
    start = began(state, os.getcwd())
    os.makedirs(os.path.dirname(fixed), exist_ok=True)
    fresh = f"{fixed}.{os.getpid()}"
    os.symlink(os.path.abspath(sources), fresh)
    os.replace(fresh, fixed)
    status = subprocess.run(command, env=env).returncode
    for folder, _, files in os.walk(sources):
        for file in files:
            real = os.path.realpath(os.path.join(folder, file))
            if os.path.join(os.getcwd(), "buck-out") + os.sep not in real and os.stat(real).st_ctime >= start:
                Path("buck-out/changed").touch()
                raise SystemExit(f"{file} changed during the build")
    raise SystemExit(status)


def main(rustc, state, *args):
    here = os.getcwd()
    args = list(spread(args))
    sources = next((m[0] for a in args if (m := re.match(r".*/__srcs(?=/)", a)) and a.endswith(".rs")), None)
    if not sources:
        os.execv(rustc, [rustc, *args])
    sources = os.path.relpath(sources, here)
    place = re.search(r"-Cmetadata=(\S+)", " ".join(args))[1].replace("/", "_").replace(":", "-")
    root = Path(state) / "root"
    fixed = os.path.join(os.path.dirname(os.path.dirname(sources)), "0", "__srcs")
    if sys.platform == "darwin":
        env = {name: value.replace(sources, fixed) for name, value in os.environ.items()}
        kept = [] if "-Copt-level=3" in args else [f"-Cincremental={Path(state) / place}"]
        compile_here(state, sources, fixed, [rustc, *(arg.replace(sources, fixed) for arg in args), *kept], env)
    root.mkdir(parents=True, exist_ok=True)
    Path(here, fixed).mkdir(parents=True)

    def move(text):
        return text.replace(sources, fixed).replace(here, str(root))

    env = {name: move(value) for name, value in os.environ.items()}
    kept = Path(state) / place
    command = [rustc, *map(move, args), f"-Cincremental={kept}"]
    mounted = ["unshare", "--user", "--map-root-user", "--mount", "sh", "-c", MOUNT, "sh", here, str(root), sources, fixed]
    status = subprocess.run([*mounted, *command], env=env).returncode
    os.removedirs(Path(here, fixed))
    raise SystemExit(status)


if __name__ == "__main__":
    main(*sys.argv[1:])
