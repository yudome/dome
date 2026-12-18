#!/usr/bin/env python3
import argparse
import json
import os
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
DATA_ROOT = Path(os.environ.get("LUPA_DATA") or (Path.home() / "lupa-data")).expanduser()
VM = os.environ.get("LUPA_VM", "detector")
GUEST = "/tmp/lupa_det"

ROLE_MAP = {
    "button": "button",
    "push button": "button",
    "link": "link",
    "check box": "checkbox",
    "radio button": "checkbox",
    "toggle button": "checkbox",
    "check menu item": "checkbox",
    "radio menu item": "checkbox",
    "text": "field",
    "password text": "field",
    "entry": "field",
    "combo box": "field",
    "spin button": "field",
    "editable text": "field",
    "slider": "slider",
    "label": "text",
    "static text": "text",
    "icon": "icon",
    "image": "icon",
    "graphic": "icon",
    "menu item": "other",
    "list item": "other",
    "page tab": "other",
}

GTK_APPS = [
    ("gtk-form", "form"),
    ("gtk-settings", "settings"),
    ("gtk-files", "files"),
    ("gtk-dialog", "dialog"),
]
QT_APPS = [
    ("qt-dashboard", "dashboard"),
    ("qt-media", "media"),
    ("qt-chat", "chat"),
    ("qt-settings", "settings"),
    ("qt-files", "files"),
]

THEMES = [
    {"name": "light", "gtk_theme": "Adwaita", "qt_dark": False, "qt_style": None, "css": None},
    {"name": "dark", "gtk_theme": "Adwaita:dark", "qt_dark": True, "qt_style": None, "css": None},
    {"name": "cool", "gtk_theme": "Adwaita", "qt_dark": False, "qt_style": "Windows", "css": "cool"},
    {"name": "warm", "gtk_theme": "Adwaita:dark", "qt_dark": True, "qt_style": "Fusion", "css": "warm"},
    {"name": "contrast", "gtk_theme": "Adwaita:dark", "qt_dark": True, "qt_style": "Fusion", "css": "contrast"},
]

GTK_CSS = {
    "cool": "window, .background { background-color: #eef4f8; color: #102a43; }\nlabel { color: #102a43; }\nbutton { background-image: none; background-color: #d9e2ec; color: #102a43; border: 1px solid #9fb3c8; }\nentry, combobox button { background-color: #ffffff; color: #102a43; }\n",
    "warm": "window, .background { background-color: #221a14; color: #f3e9dc; }\nlabel { color: #f3e9dc; }\nbutton { background-image: none; background-color: #3a2d23; color: #f3e9dc; border: 1px solid #6b5140; }\nentry, combobox button { background-color: #2d221a; color: #f3e9dc; }\n",
    "contrast": "window, .background { background-color: #000000; color: #ffff00; }\nlabel { color: #ffff00; }\nbutton { background-image: none; background-color: #222200; color: #ffff00; border: 2px solid #ffff00; }\nentry, combobox button { background-color: #000000; color: #ffff00; border: 1px solid #ffff00; }\n",
}

QT_CSS = {
    "cool": "QWidget { background-color: #eef4f8; color: #102a43; }\nQPushButton, QToolButton, QComboBox { background-color: #d9e2ec; color: #102a43; border: 1px solid #9fb3c8; padding: 3px; }\nQLineEdit, QTextEdit, QListWidget { background-color: #ffffff; color: #102a43; border: 1px solid #9fb3c8; }\nQGroupBox { border: 1px solid #9fb3c8; margin-top: 8px; }\nQProgressBar { background: #d9e2ec; border: 1px solid #9fb3c8; }\nQProgressBar::chunk { background: #0b7285; }\nQTabBar::tab { background: #d9e2ec; color: #102a43; }\nQTabBar::tab:selected { background: #ffffff; }\n",
    "warm": "QWidget { background-color: #221a14; color: #f3e9dc; }\nQPushButton, QToolButton, QComboBox { background-color: #3a2d23; color: #f3e9dc; border: 1px solid #6b5140; padding: 3px; }\nQLineEdit, QTextEdit, QListWidget { background-color: #2d221a; color: #f3e9dc; border: 1px solid #6b5140; }\nQGroupBox { border: 1px solid #6b5140; margin-top: 8px; }\nQProgressBar { background: #3a2d23; border: 1px solid #6b5140; }\nQProgressBar::chunk { background: #e08e3c; }\nQTabBar::tab { background: #3a2d23; color: #f3e9dc; }\nQTabBar::tab:selected { background: #4a392c; }\n",
    "contrast": "QWidget { background-color: #000000; color: #ffff00; }\nQPushButton, QToolButton, QComboBox { background-color: #222200; color: #ffff00; border: 2px solid #ffff00; padding: 3px; }\nQLineEdit, QTextEdit, QListWidget { background-color: #000000; color: #ffff00; border: 1px solid #ffff00; }\nQGroupBox { border: 1px solid #ffff00; margin-top: 8px; }\nQProgressBar { background: #222200; border: 1px solid #ffff00; }\nQProgressBar::chunk { background: #ffff00; }\nQTabBar::tab { background: #222200; color: #ffff00; }\nQTabBar::tab:selected { background: #444400; }\n",
}

ENV_SH = """export XDG_RUNTIME_DIR=/run/user/1000
export WAYLAND_DISPLAY=wayland-1
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
export QT_QPA_PLATFORM=wayland
export QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1
export NO_AT_BRIDGE=0
"""


def run(cmd, check=True, timeout=120):
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd} failed: {p.stdout}\n{p.stderr}")
    return p


def vm(*args, check=True, timeout=120):
    return run(["yudae", "vm", args[0], VM, *args[1:]], check=check, timeout=timeout)


def vm_exec(cmd, check=True, timeout=120):
    return vm("exec", cmd, check=check, timeout=timeout)


def ensure_awake():
    r = vm_exec("ls /run/user/1000/yudae-locked-* >/dev/null 2>&1", check=False)
    if r.returncode == 0:
        vm_exec("sudo rm -f /run/greetd.run; sudo systemd-run --no-block systemctl restart greetd", check=False)
        time.sleep(8)
        for _ in range(20):
            r = vm_exec("pgrep -x quickshell >/dev/null && ls /run/user/1000/yudae-locked-* >/dev/null 2>&1; echo $?", check=False)
            if r.stdout.strip() == "1":
                break
            time.sleep(1)


def setup_guest(out):
    vm_exec(f"mkdir -p {GUEST}")
    for name in ["atspi_dump.c", "gtk_demo.c", "qt_demo.cpp"]:
        vm("push", str(HERE / "guest" / name), f"{GUEST}/{name}")
    env_path = out / "env.sh"
    env_path.write_text(ENV_SH)
    vm("push", str(env_path), f"{GUEST}/env.sh")
    css_dir = out / "css"
    css_dir.mkdir(parents=True, exist_ok=True)
    for theme, css in GTK_CSS.items():
        p = css_dir / f"gtk_{theme}.css"
        p.write_text(css)
        vm("push", str(p), f"{GUEST}/gtk_{theme}.css")
    for theme, css in QT_CSS.items():
        p = css_dir / f"qt_{theme}.css"
        p.write_text(css)
        vm("push", str(p), f"{GUEST}/qt_{theme}.css")
    cmd = (
        f"cd {GUEST} && gcc -O2 atspi_dump.c -o atspi_dump $(pkg-config --cflags --libs atspi-2 gobject-2.0) && "
        "gcc -O2 gtk_demo.c -o gtk_demo $(pkg-config --cflags --libs gtk+-3.0) && "
        "g++ -O2 qt_demo.cpp -o qt_demo $(pkg-config --cflags --libs Qt6Widgets) -fPIC"
    )
    vm_exec(cmd, timeout=300)
    vm_exec(f"source {GUEST}/env.sh; pgrep -f '[a]t-spi-bus-launcher' >/dev/null || (setsid /usr/lib/at-spi-bus-launcher --launch-immediately >/tmp/atspi.log 2>&1 < /dev/null &); sleep 1")


def collect_tree(node, frame, out):
    if not node.get("showing") or not node.get("visible"):
        return
    role = node.get("role", "")
    cls = ROLE_MAP.get(role)
    if cls:
        x = node["x"] - frame["x"]
        y = node["y"] - frame["y"]
        w = node["w"]
        h = node["h"]
        x1 = max(0, x)
        y1 = max(0, y)
        x2 = min(frame["w"], x + w)
        y2 = min(frame["h"], y + h)
        if x2 - x1 >= 4 and y2 - y1 >= 4:
            out.append({"label": cls, "bbox": [x1, y1, x2 - x1, y2 - y1]})
    for child in node.get("children", []):
        collect_tree(child, frame, out)


def save_human_debug(img_path, labels, out_path):
    im = Image.open(img_path)
    dr = ImageDraw.Draw(im)
    for b in labels["boxes"]:
        x, y, w, h = b["bbox"]
        dr.rectangle([x, y, x + w, y + h], outline="red", width=2)
        dr.text((x + 2, max(0, y - 11)), b["label"], fill="yellow")
    im.save(out_path)


def process_run(app_id, variant, theme, out, debug=False):
    raw_dir = out / "raw"
    full_path = raw_dir / f"{app_id}__{theme}.png"
    vm("screenshot", str(full_path))
    vm("pull", f"{GUEST}/clients.json", str(raw_dir / "clients.json"))
    vm("pull", f"{GUEST}/dump.json", str(raw_dir / "dump.json"))
    clients = json.loads((raw_dir / "clients.json").read_text())
    dump = json.loads((raw_dir / "dump.json").read_text())
    titles = {app_id, variant, f"qt-{variant}"}
    client = None
    for w in clients:
        if w.get("title") in titles or w.get("class") in titles:
            client = w
            break
    if client is None:
        raise RuntimeError(f"client for {app_id} not found in {[w.get('title') for w in clients]}")
    app = None
    for a in dump.get("apps", []):
        if a.get("pid") == client.get("pid"):
            app = a
            break
    if app is None or not app.get("children"):
        raise RuntimeError(f"atspi app for {app_id} pid {client.get('pid')} not found")
    frame = app["children"][0]
    boxes = []
    for child in app["children"]:
        collect_tree(child, frame, boxes)
    seen = set()
    uniq = []
    for b in boxes:
        key = (b["label"], *[int(v) for v in b["bbox"]])
        if key in seen:
            continue
        seen.add(key)
        uniq.append(b)
    full = Image.open(full_path)
    ax, ay = client["at"]
    cw, ch = client["size"]
    crop = full.crop((int(ax), int(ay), int(ax) + int(cw), int(ay) + int(ch)))
    dest_dir = out / "images" / app_id
    dest_dir.mkdir(parents=True, exist_ok=True)
    img_path = dest_dir / f"{theme}.png"
    crop.save(img_path)
    meta = {"app": app_id, "theme": theme, "width": crop.width, "height": crop.height, "source": "vm", "boxes": uniq}
    (dest_dir / f"{theme}.json").write_text(json.dumps(meta))
    if debug:
        save_human_debug(img_path, meta, raw_dir / f"debug_{app_id}__{theme}.png")
    full_path.unlink()
    print(f"{app_id:14s} {theme:9s} {crop.width}x{crop.height} boxes={len(uniq)}", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(DATA_ROOT / "train/detector/data/vm"))
    ap.add_argument("--only", default="")
    ap.add_argument("--debug", action="store_true")
    args = ap.parse_args()
    out = Path(args.out)
    (out / "images").mkdir(parents=True, exist_ok=True)
    (out / "raw").mkdir(parents=True, exist_ok=True)
    ensure_awake()
    setup_guest(out)
    started = time.time()
    for app_id, variant in GTK_APPS:
        if args.only and args.only not in app_id:
            continue
        for theme in THEMES:
            envs = [f"GTK_THEME={shlex.quote(theme['gtk_theme'])}"]
            if theme["css"]:
                envs.append(f"GTK_DEMO_CSS={GUEST}/gtk_{theme['css']}.css")
            cmd = f"setsid {GUEST}/gtk_demo {variant}"
            full = f"source {GUEST}/env.sh; " + " ".join(envs) + " " + cmd + " >/tmp/lupa_det/app.log 2>&1 < /dev/null &"
            vm_exec(f"pkill -x gtk_demo 2>/dev/null; pkill -x qt_demo 2>/dev/null; sleep 0.4; " + full)
            time.sleep(2.2)
            vm_exec(f"source {GUEST}/env.sh; hyprctl clients -j > {GUEST}/clients.json; {GUEST}/atspi_dump > {GUEST}/dump.json")
            process_run(app_id, variant, theme["name"], out, debug=args.debug)
    for app_id, variant in QT_APPS:
        if args.only and args.only not in app_id:
            continue
        for theme in THEMES:
            envs = []
            if theme["css"]:
                envs.append(f"QT_DEMO_CSS={GUEST}/qt_{theme['css']}.css")
            argv = [f"{GUEST}/qt_demo", variant]
            if theme["qt_dark"]:
                argv.append("--dark")
            if theme["qt_style"]:
                argv += ["-style", theme["qt_style"]]
            prefix = (" ".join(envs) + " ") if envs else ""
            cmd = prefix + "setsid " + " ".join(argv) + " >/tmp/lupa_det/app.log 2>&1 < /dev/null &"
            vm_exec(f"source {GUEST}/env.sh; pkill -x gtk_demo 2>/dev/null; pkill -x qt_demo 2>/dev/null; sleep 0.4; " + cmd)
            time.sleep(2.2)
            vm_exec(f"source {GUEST}/env.sh; hyprctl clients -j > {GUEST}/clients.json; {GUEST}/atspi_dump > {GUEST}/dump.json")
            process_run(app_id, variant, theme["name"], out, debug=args.debug)
    vm_exec("pkill -x gtk_demo 2>/dev/null; pkill -x qt_demo 2>/dev/null; true", check=False)
    print(f"done in {time.time() - started:.1f}s -> {out}")


if __name__ == "__main__":
    main()
