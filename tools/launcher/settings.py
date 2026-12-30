import configparser
import os
import sys
from pathlib import Path

MAC = sys.platform == "darwin"


def _root():
    env = os.environ.get("DOME_WORKSPACE") or os.environ.get("BUILD_WORKSPACE_DIRECTORY")
    if env:
        return Path(env).resolve()
    return Path(__file__).resolve().parent.parent.parent


ROOT = _root()
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "dome" / "buck2"
FILE = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "dome" / "build.conf"
GB = 1000**3

DEFAULTS = {
    "cpus": str(os.cpu_count() or 2),
    "memory_percent": "45",
    "disk_gb": "40",
    "idle_minutes": "10",
    "slice_memory_high": "58%",
    "slice_memory_max": "60%",
    "slice_swap_max": "4G",
    "slice_cpu_weight": "20",
    "slice_io_weight": "20",
}


def load():
    parser = configparser.ConfigParser()
    parser.read(FILE)
    found = dict(DEFAULTS)
    if parser.has_section("build"):
        unknown = set(parser["build"]) - set(DEFAULTS)
        if unknown:
            raise SystemExit(f"dome: {FILE} has unknown settings: {', '.join(sorted(unknown))}")
        found.update(parser["build"])
    for name in DEFAULTS:
        found[name] = os.environ.get(f"DOME_BUILD_{name.upper()}") or found[name]
    return found


SETTINGS = load()


def number(name):
    try:
        value = int(SETTINGS[name])
    except ValueError:
        value = 0
    if value <= 0:
        raise SystemExit(f"dome: {name} must be a whole number above zero, not {SETTINGS[name]!r}")
    return value


def memory_total():
    return os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES")
