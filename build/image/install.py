import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from launcher import pins, setup

DEST = Path("/opt/dome")
BUCK2_URL = f"https://github.com/meta/buck2/releases/download/{pins.BUCK2}/buck2-x86_64-unknown-linux-gnu.zst"


def toolchain(kind):
    source = setup.toolchain(kind)
    target = DEST / kind
    if target.exists():
        shutil.rmtree(target)
    shutil.move(str(source), str(target))


def buck2():
    with tempfile.TemporaryDirectory() as folder:
        archive = setup._download(BUCK2_URL, pins.BUCK2_SHA256, Path(folder))
        target = Path("/usr/local/bin/buck2")
        target.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["zstd", "-d", "-f", str(archive), "-o", str(target)], check=True)
        target.chmod(0o755)


DEST.mkdir(parents=True, exist_ok=True)
toolchain("rust")
toolchain("zig")
buck2()
shutil.rmtree(Path.home() / ".cache" / "dome", ignore_errors=True)
