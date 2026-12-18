import math


RADIUS = 34
ACTIVE = 4
MARGIN = 60
COLORS = [
    (0.91, 0.35, 0.29),
    (0.26, 0.72, 0.65),
    (0.96, 0.65, 0.26),
    (0.48, 0.55, 0.95),
    (0.78, 0.45, 0.86),
    (0.65, 0.82, 0.34),
]


class Game:
    def __init__(self, app):
        self.app = app
        self.fixed = None
        self.balloons = {}
        self.buttons = {}
        self.next_id = 1
        self.pops = 0
        self.misses = 0
        self.spawned = 0
        self.last_tick_ms = 0.0
        self.last_bump_ms = 0.0

    def build(self):
        _area, fixed = self.app.canvas(self.draw, self.on_canvas_press)
        self.fixed = fixed

    def start(self, _t_ms):
        for _ in range(ACTIVE):
            self._spawn()

    def _spawn(self):
        margin = MARGIN
        r = RADIUS
        x = self.app.rng.uniform(margin + r, self.app.width - margin - r)
        y = self.app.rng.uniform(margin + r, self.app.height - margin - r)
        speed = self.app.rng.uniform(10.0, 25.0)
        angle = self.app.rng.uniform(0.0, math.tau)
        vx = math.cos(angle) * speed
        vy = math.sin(angle) * speed
        bid = self.next_id
        self.next_id += 1
        event = self.app.emit(
            "spawn",
            id=bid,
            x=round(x, 2),
            y=round(y, 2),
            vx=round(vx, 2),
            vy=round(vy, 2),
            r=r,
        )
        self.balloons[bid] = {
            "id": bid,
            "x": x,
            "y": y,
            "vx": vx,
            "vy": vy,
            "r": r,
            "spawn_ms": event["t_ms"],
            "color": COLORS[bid % len(COLORS)],
        }
        button = self.app.add_button(
            self.fixed,
            x - r,
            y - r,
            2 * r,
            2 * r,
            f"Balloon {bid}",
        )
        button.connect("button-press-event", self.on_balloon_press, bid)
        self.buttons[bid] = button
        self.spawned += 1
        self.app.bump_a11y()

    def _move_balloon(self, balloon, dt):
        r = balloon["r"]
        x = balloon["x"] + balloon["vx"] * dt
        y = balloon["y"] + balloon["vy"] * dt
        if x - r < 0:
            x = r
            balloon["vx"] = abs(balloon["vx"])
        elif x + r > self.app.width:
            x = self.app.width - r
            balloon["vx"] = -abs(balloon["vx"])
        if y - r < 0:
            y = r
            balloon["vy"] = abs(balloon["vy"])
        elif y + r > self.app.height:
            y = self.app.height - r
            balloon["vy"] = -abs(balloon["vy"])
        balloon["x"] = x
        balloon["y"] = y

    def tick(self, now_ms):
        dt_ms = max(0.0, min(now_ms - self.last_tick_ms, 100.0))
        self.last_tick_ms = now_ms
        dt = dt_ms / 1000.0
        for bid, balloon in list(self.balloons.items()):
            self._move_balloon(balloon, dt)
            button = self.buttons.get(bid)
            if button is not None:
                self.fixed.move(button, int(round(balloon["x"] - balloon["r"])), int(round(balloon["y"] - balloon["r"])))
        if self.app.started and now_ms - self.last_bump_ms >= 100.0:
            self.last_bump_ms = now_ms
            self.app.bump_a11y()

    def _pop(self, bid, x, y):
        balloon = self.balloons.pop(bid, None)
        if balloon is None:
            return
        now = self.app.now_ms()
        latency = max(0.0, now - balloon["spawn_ms"])
        self.app.emit(
            "pop",
            id=bid,
            x=round(x, 2),
            y=round(y, 2),
            spawn_ms=balloon["spawn_ms"],
            latency_ms=round(latency, 3),
        )
        self.pops += 1
        button = self.buttons.pop(bid, None)
        if button is not None:
            self.fixed.remove(button)
            button.destroy()
        self._spawn()

    def _miss(self, x, y):
        self.app.emit("miss", x=round(x, 2), y=round(y, 2))
        self.misses += 1

    def on_balloon_press(self, _button, event, bid):
        if event.button != 1:
            return False
        balloon = self.balloons.get(bid)
        if balloon is None:
            return True
        dx = event.x - balloon["r"]
        dy = event.y - balloon["r"]
        if dx * dx + dy * dy > balloon["r"] * balloon["r"]:
            self._miss(balloon["x"] + dx, balloon["y"] + dy)
            return True
        self._pop(bid, balloon["x"], balloon["y"])
        return True

    def on_canvas_press(self, _area, event):
        if event.button != 1 or not self.app.started:
            return False
        self._miss(event.x, event.y)
        return True

    def on_window_press(self, event):
        if event.button != 1 or not self.app.started:
            return False
        for bid, balloon in list(self.balloons.items()):
            dx = event.x - balloon["x"]
            dy = event.y - balloon["y"]
            if dx * dx + dy * dy <= balloon["r"] * balloon["r"]:
                self._pop(bid, balloon["x"], balloon["y"])
                return True
        self._miss(event.x, event.y)
        return True

    def draw(self, _widget, cr):
        cr.set_source_rgb(0.055, 0.07, 0.095)
        cr.rectangle(0, 0, self.app.width, self.app.height)
        cr.fill()
        for balloon in self.balloons.values():
            x = balloon["x"]
            y = balloon["y"]
            r = balloon["r"]
            cr.set_source_rgb(*balloon["color"])
            cr.arc(x, y, r, 0.0, math.tau)
            cr.fill()
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.25)
            cr.arc(x - r * 0.3, y - r * 0.3, r * 0.18, 0.0, math.tau)
            cr.fill()
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.18)
            cr.set_line_width(2.0)
            cr.arc(x, y, r - 1.0, 0.0, math.tau)
            cr.stroke()

    def summary(self, t_ms):
        return {
            "pops": self.pops,
            "misses": self.misses,
            "spawned": self.spawned,
            "duration_ms": round(t_ms, 3),
        }
