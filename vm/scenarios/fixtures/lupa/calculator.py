#!/usr/bin/env python3
import sys
import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gtk


def compute(entry, result, out_path):
    text = entry.get_text().strip()
    if not text or any(ch not in "0123456789+-*/(). " for ch in text):
        value = "0"
    else:
        try:
            value = eval(text, {"__builtins__": {}}, {})
            value = int(value) if isinstance(value, float) and value.is_integer() else value
            value = str(value)
        except Exception:
            value = "error"
    result.set_text(value)
    if out_path:
        with open(out_path, "w") as handle:
            handle.write(value + "\n")


window = Gtk.Window(title="Lupa Calculator")
window.set_default_size(260, 180)
window.connect("destroy", Gtk.main_quit)
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
box.set_border_width(12)
entry = Gtk.Entry()
entry.set_hexpand(True)
result = Gtk.Label(label="0")
button = Gtk.Button(label="=")
button.connect("clicked", lambda _: compute(entry, result, sys.argv[1] if len(sys.argv) > 1 else None))
box.pack_start(entry, False, False, 0)
box.pack_start(button, False, False, 0)
box.pack_start(result, False, False, 0)
window.add(box)
window.show_all()
Gtk.main()
