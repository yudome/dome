import os
import re
import subprocess
import sys
from pathlib import Path

MOUNT = 'mount --bind "$1" "$2" && mount --bind "$3" "$2/$4" && cd "$2" && shift 4 && exec "$@"'


def spread(args):
    for arg in args:
        if arg.startswith("@"):
            yield from spread(Path(arg[1:]).read_text().splitlines())
        else:
            yield arg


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
