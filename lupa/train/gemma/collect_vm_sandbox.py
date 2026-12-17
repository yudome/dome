import importlib.util
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load():
    p = HERE.parent / "detector" / "collect_vm.py"
    spec = importlib.util.spec_from_file_location("collect_vm", p)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def main():
    mod = load()
    mod.ENV_SH = "export XDG_RUNTIME_DIR=/run/user/1000\nexport WAYLAND_DISPLAY=wayland-1\nexport HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)\nexport QT_QPA_PLATFORM=wayland\nexport QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1\nexport NO_AT_BRIDGE=0\n"
    sys.argv[0] = str(HERE.parent / "detector" / "collect_vm.py")
    mod.main()


if __name__ == "__main__":
    main()
