import gi

gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk


SENTENCES = [
    "the quick brown fox jumps over the lazy dog",
    "pack my box with five dozen liquor jugs",
    "how vexingly quick daft zebras jump",
    "sphinx of black quartz judge my vow",
    "bright vixens jump dozy fowl quack",
    "the five boxing wizards jump quickly",
    "jackdaws love my big sphinx of quartz",
    "the public is wonderfully tolerant of new ideas",
    "a journey of a thousand miles begins with a single step",
    "simplicity is the soul of efficiency in software design",
]


class Game:
    def __init__(self, app):
        self.app = app
        self.entry = None
        self.sentence_label = None
        self.sentence_button = None
        self.sentence = ""
        self.index = 0
        self.deck = []
        self.advancing = False
        self.sentence_shown_ms = 0.0
        self.first_input_ms = None
        self.completed = 0
        self.typed_chars = 0
        self.correct_chars = 0
        self.perceptions = []
        self._shuffle()

    def _shuffle(self):
        self.deck = list(range(len(SENTENCES)))
        self.app.rng.shuffle(self.deck)

    def _next_from_deck(self):
        if not self.deck:
            self._shuffle()
        return SENTENCES[self.deck.pop()]

    def build(self):
        base = Gtk.EventBox()
        base.set_size_request(self.app.width, self.app.height)
        rgba = Gdk.RGBA()
        rgba.parse("#10141c")
        base.override_background_color(Gtk.StateFlags.NORMAL, rgba)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=24)
        box.set_size_request(self.app.width, self.app.height)
        box.set_border_width(40)
        self.sentence_label = Gtk.Label()
        self.sentence_label.set_size_request(self.app.width - 80, 220)
        self.sentence_label.set_line_wrap(True)
        self.sentence_label.set_justify(Gtk.Justification.CENTER)
        self.sentence_label.set_xalign(0.5)
        self.sentence_label.set_yalign(0.5)
        self.entry = Gtk.Entry()
        self.entry.set_size_request(self.app.width - 80, 70)
        self.entry.set_placeholder_text("Type here")
        self.entry.get_accessible().set_name("typing input")
        self.entry.connect("changed", self.on_changed)
        box.pack_start(self.sentence_label, False, False, 0)
        box.pack_start(self.entry, False, False, 0)
        base.add(box)
        fixed = self.app.overlay_with_base(base)
        provider = Gtk.CssProvider()
        provider.load_from_data(
            b"label { color: #e8edf5; font-size: 24px; font-family: DejaVu Sans Mono; } entry { font-size: 22px; font-family: DejaVu Sans Mono; }"
        )
        screen = Gdk.Screen.get_default()
        if screen is not None:
            Gtk.StyleContext.add_provider_for_screen(screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.sentence_button = self.app.add_button(fixed, 30, 30, self.app.width - 60, 240, "sentence")

    def start(self, _t_ms):
        self._show_next(0.0)
        self.app.window.set_focus(None)

    def _show_next(self, _t_ms):
        self.sentence = self._next_from_deck()
        self.index += 1
        self.first_input_ms = None
        self.sentence_label.set_text(self.sentence)
        if self.sentence_button is not None:
            self.sentence_button.get_accessible().set_name(f"sentence {self.sentence}")
        self.advancing = True
        self.entry.set_text("")
        self.advancing = False
        event = self.app.emit("sentence_shown", index=self.index, sentence=self.sentence)
        self.sentence_shown_ms = event["t_ms"]
        self.app.bump_a11y()

    def on_changed(self, entry):
        if self.advancing or not self.app.started or self.app.finished:
            return
        text = entry.get_text()
        now = self.app.now_ms()
        if self.first_input_ms is None and text:
            self.first_input_ms = now
            self.app.emit(
                "first_key",
                index=self.index,
                latency_ms=round(max(0.0, now - self.sentence_shown_ms), 3),
            )
        self.app.emit("input", index=self.index, typed=text, length=len(text))
        if len(text) >= len(self.sentence):
            correct = sum(1 for a, b in zip(text[: len(self.sentence)], self.sentence) if a == b)
            elapsed = max(0.0, now - self.sentence_shown_ms)
            self.completed += 1
            self.typed_chars += len(text)
            self.correct_chars += correct
            self.app.emit(
                "sentence_done",
                index=self.index,
                typed=text,
                correct_chars=correct,
                elapsed_ms=round(elapsed, 3),
            )
            if self.first_input_ms is not None:
                self.perceptions.append(max(0.0, self.first_input_ms - self.sentence_shown_ms))
            self._show_next(now)

    def tick(self, _t_ms):
        pass

    def draw(self, _widget, _cr):
        pass

    def summary(self, t_ms):
        mean_perception = sum(self.perceptions) / len(self.perceptions) if self.perceptions else 0.0
        return {
            "completed": self.completed,
            "sentences": self.index,
            "typed_chars": self.typed_chars,
            "correct_chars": self.correct_chars,
            "perception_ms": round(mean_perception, 3),
            "duration_ms": round(t_ms, 3),
        }
