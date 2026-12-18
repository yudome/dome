import argparse
import importlib
import json
import os
import signal
import sys
import time
import random


def _perception_from_argv():
    args = sys.argv[1:]
    for index, arg in enumerate(args):
        if arg == "--perception" and index + 1 < len(args):
            return args[index + 1]
        if arg.startswith("--perception="):
            return arg.split("=", 1)[1]
    return "a11y"


_PERCEPTION = _perception_from_argv()
if _PERCEPTION == "pixels":
    os.environ["NO_AT_BRIDGE"] = "1"
else:
    os.environ.pop("NO_AT_BRIDGE", None)

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk


GAMES = {
    "aim": "aim",
    "balloons": "balloons",
    "2048": "game2048",
    "typing": "typing_test",
}


class EventLog:
    def __init__(self, path):
        self.path = path
        parent = os.path.dirname(os.path.abspath(path))
        if parent:
            os.makedirs(parent, exist_ok=True)
        self.file = open(path, "w", encoding="utf-8")

    def emit(self, event):
        self.file.write(json.dumps(event, separators=(",", ":")) + "\n")
        self.file.flush()

    def close(self):
        if self.file is not None:
            self.file.flush()
            self.file.close()
            self.file = None


class App:
    def __init__(self, args):
        self.args = args
        self.width = args.width
        self.height = args.height
        self.duration_ms = args.duration * 1000.0
        self.seed = args.seed
        self.perception = args.perception
        self.game_name = args.game
        self.rng = random.Random(self.seed)
        self.log = EventLog(args.log)
        self.window = None
        self.area = None
        self.bump_parent = None
        self.bump_button = None
        self.game = None
        self.t0_ns = 0
        self.finished = False
        self.started = False
        self.frame_file = getattr(args, "frame_file", None)
        self.frame_count = 0
        self.frame_handle = None
        if self.frame_file:
            parent = os.path.dirname(os.path.abspath(self.frame_file))
            if parent:
                os.makedirs(parent, exist_ok=True)
            self.frame_handle = open(self.frame_file, "w", encoding="utf-8")

    def now_ms(self):
        if self.t0_ns == 0:
            return 0.0
        return (time.monotonic_ns() - self.t0_ns) / 1e6

    def emit(self, kind, **fields):
        event = {"t_ms": round(self.now_ms(), 3), "type": kind}
        event.update(fields)
        self.log.emit(event)
        return event

    def canvas(self, draw_cb, press_cb=None):
        area = Gtk.DrawingArea()
        area.set_size_request(self.width, self.height)

        def _draw(widget, cr):
            if self.frame_handle is not None:
                self.frame_count += 1
                self.frame_handle.seek(0)
                self.frame_handle.write(f"{self.frame_count}\n")
                self.frame_handle.flush()
            return draw_cb(widget, cr)

        area.connect("draw", _draw)
        if press_cb is not None:
            area.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
            area.connect("button-press-event", press_cb)
        fixed = Gtk.Fixed()
        fixed.set_size_request(self.width, self.height)
        fixed.put(area, 0, 0)
        self.window.add(fixed)
        self.area = area
        self.bump_parent = fixed
        return area, fixed

    def overlay_with_base(self, base):
        fixed = Gtk.Fixed()
        fixed.set_size_request(self.width, self.height)
        fixed.put(base, 0, 0)
        self.window.add(fixed)
        self.bump_parent = fixed
        return fixed

    def add_button(self, fixed, x, y, width, height, name, callback=None, press=False):
        button = Gtk.Button()
        button.set_relief(Gtk.ReliefStyle.NONE)
        button.set_can_focus(False)
        button.set_opacity(0.0)
        button.set_size_request(int(width), int(height))
        if name is not None:
            button.get_accessible().set_name(name)
        if callback is not None:
            if press:
                button.add_events(Gdk.EventMask.BUTTON_PRESS_MASK)
                button.connect("button-press-event", callback)
            else:
                button.connect("clicked", callback)
        fixed.put(button, int(x), int(y))
        if self.started:
            button.show_all()
        return button

    def bump_a11y(self):
        if self.perception != "a11y" or self.bump_parent is None:
            return
        if self.bump_button is not None:
            self.bump_parent.remove(self.bump_button)
            self.bump_button.destroy()
        self.bump_button = Gtk.Button()
        self.bump_button.set_relief(Gtk.ReliefStyle.NONE)
        self.bump_button.set_can_focus(False)
        self.bump_button.set_opacity(0.0)
        self.bump_button.set_size_request(1, 1)
        self.bump_button.get_accessible().set_name("state")
        self.bump_parent.put(self.bump_button, 1, 1)
        if self.started:
            self.bump_button.show_all()

    def finish(self):
        if self.finished:
            return
        self.finished = True
        now = self.now_ms()
        summary = self.game.summary(now) if self.game is not None else {}
        event = {"t_ms": round(now, 3), "type": "finished"}
        event.update(summary)
        self.log.emit(event)
        self.log.close()
        Gtk.main_quit()

    def _on_delete(self, _widget, _event):
        self.finish()
        return True

    def _on_key(self, _widget, event):
        if self.game is None or self.finished:
            return False
        handler = getattr(self.game, "on_key", None)
        if handler is None:
            return False
        return bool(handler(event))

    def _on_press(self, _widget, event):
        if self.game is None or self.finished:
            return False
        handler = getattr(self.game, "on_window_press", None)
        if handler is None:
            return False
        return bool(handler(event))

    def _tick(self):
        if self.finished:
            return False
        now = self.now_ms()
        if self.game is not None:
            self.game.tick(now)
        if self.area is not None:
            self.area.queue_draw()
        if now >= self.duration_ms:
            self.finish()
            return False
        return True

    def run(self, game):
        self.game = game
        Gdk.set_program_class(f"lupa-bench-{self.game_name}")
        GLib.set_prgname(f"lupa-bench-{self.game_name}")
        self.window = Gtk.Window(title=f"lupa bench {self.game_name} {self.seed}")
        self.window.set_decorated(False)
        self.window.set_default_size(self.width, self.height)
        self.window.set_resizable(False)
        self.window.connect("delete-event", self._on_delete)
        self.window.connect("key-press-event", self._on_key)
        self.window.connect("button-press-event", self._on_press)
        game.build()
        self.window.show_all()
        self.window.present()
        self.started = True
        self.t0_ns = time.monotonic_ns()
        self.log.emit(
            {
                "t_ms": 0.0,
                "type": "started",
                "game": self.game_name,
                "seed": self.seed,
                "perception": self.perception,
                "duration_s": self.args.duration,
                "width": self.width,
                "height": self.height,
                "title": f"lupa bench {self.game_name} {self.seed}",
            }
        )
        game.start(0.0)
        GLib.timeout_add(16, self._tick)

        def _stop():
            self.finish()
            return False

        for signum in (signal.SIGTERM, signal.SIGINT):
            try:
                GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signum, _stop)
            except Exception:
                pass
        Gtk.main()
        if not self.finished:
            self.finish()
        self.log.close()


def _parser():
    parser = argparse.ArgumentParser()
    parser.add_argument("game", choices=sorted(GAMES))
    parser.add_argument("--log", required=True)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--duration", type=float, default=60.0)
    parser.add_argument("--perception", choices=["a11y", "pixels"], default="a11y")
    parser.add_argument("--frame-file", default=None)
    parser.add_argument("--width", type=int, default=900)
    parser.add_argument("--height", type=int, default=650)
    return parser


def main():
    args = _parser().parse_args()
    args.perception = _PERCEPTION if _PERCEPTION in ("a11y", "pixels") else args.perception
    if args.game == "aim":
        args.duration = 60.0
    module = importlib.import_module(GAMES[args.game])
    app = App(args)
    app.run(module.Game(app))


if __name__ == "__main__":
    main()
