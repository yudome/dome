#!/usr/bin/env python3
import sys

from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from common import outside_slice, root, run


def main():
    args = sys.argv[1:]
    if not args:
        print("usage: ./dome run vm -- images|ensure|overlay|snapshot|restore|backup|list|bench [tag] (running VMs: yudae vm)")
        raise SystemExit("missing vm verb")
    run(outside_slice([root() / "vm" / "images", *args]), cwd=root())


if __name__ == "__main__":
    main()
