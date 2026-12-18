import os

GRID = max(2, int(os.environ.get("LUPA_AIM_GRID", "12")))
CELL = min(42, 600 // GRID)


class Game:
    def __init__(self, app):
        self.app = app
        self.buttons = []
        self.target = -1
        self.target_shown_ms = 0.0
        self.hits = 0
        self.misses = 0
        self.serial = 0
        self.fixed = None
        self.x0 = (app.width - GRID * CELL) // 2
        self.y0 = (app.height - GRID * CELL) // 2

    def build(self):
        area, fixed = self.app.canvas(self.draw, self.on_canvas_press)
        self.fixed = fixed
        for row in range(GRID):
            for col in range(GRID):
                button = self.app.add_button(
                    fixed,
                    self.x0 + col * CELL,
                    self.y0 + row * CELL,
                    CELL,
                    CELL,
                    f"cell row {row + 1} col {col + 1}",
                )
                self.buttons.append(button)
        self._connect_cells()

    def _connect_cells(self):
        for index, button in enumerate(self.buttons):
            button.connect("button-press-event", self.on_cell_press, index)

    def start(self, _t_ms):
        self.target = self.app.rng.randrange(GRID * GRID)
        self._show_target()

    def _show_target(self):
        row, col = divmod(self.target, GRID)
        for index, button in enumerate(self.buttons):
            r, c = divmod(index, GRID)
            name = f"target row {r + 1} col {c + 1}" if index == self.target else f"cell row {r + 1} col {c + 1}"
            button.get_accessible().set_name(name)
        self.serial += 1
        event = self.app.emit("target", index=self.serial, row=row + 1, col=col + 1)
        self.target_shown_ms = event["t_ms"]
        if self.fixed is not None and self.app.started:
            self.app.bump_a11y()

    def _choose_next(self):
        nxt = self.app.rng.randrange(GRID * GRID - 1)
        if nxt >= self.target:
            nxt += 1
        return nxt

    def _click(self, index, x, y, now):
        hit = index == self.target
        row, col = divmod(index, GRID) if index is not None else (-1, -1)
        target_row, target_col = divmod(self.target, GRID)
        reaction = max(0.0, now - self.target_shown_ms)
        self.app.emit(
            "click",
            hit=hit,
            row=row + 1,
            col=col + 1,
            target_row=target_row + 1,
            target_col=target_col + 1,
            target_index=self.target,
            reaction_ms=round(reaction, 3),
            x=round(x, 2),
            y=round(y, 2),
        )
        if hit:
            self.hits += 1
            self.target = self._choose_next()
            self._show_target()
        else:
            self.misses += 1

    def on_cell_press(self, _button, event, index):
        if event.button != 1:
            return False
        if not self.app.started:
            return True
        row, col = divmod(index, GRID)
        self._click(index, self.x0 + col * CELL + CELL / 2, self.y0 + row * CELL + CELL / 2, self.app.now_ms())
        return True

    def on_canvas_press(self, _area, event):
        if event.button != 1 or not self.app.started:
            return False
        self._grid_click(event.x, event.y)
        return True

    def on_window_press(self, event):
        if event.button != 1 or not self.app.started:
            return False
        self._grid_click(event.x, event.y)
        return True

    def _grid_click(self, x, y):
        col = int((x - self.x0) // CELL)
        row = int((y - self.y0) // CELL)
        if 0 <= row < GRID and 0 <= col < GRID:
            self._click(row * GRID + col, x, y, self.app.now_ms())
        else:
            self._click(None, x, y, self.app.now_ms())

    def tick(self, _t_ms):
        pass

    def draw(self, _widget, cr):
        width = self.app.width
        height = self.app.height
        cr.set_source_rgb(0.055, 0.065, 0.09)
        cr.rectangle(0, 0, width, height)
        cr.fill()
        for index in range(GRID * GRID):
            row, col = divmod(index, GRID)
            x = self.x0 + col * CELL
            y = self.y0 + row * CELL
            if index == self.target:
                cr.set_source_rgb(1.0, 0.78, 0.28)
            else:
                cr.set_source_rgb(0.13, 0.16, 0.22)
            cr.rectangle(x + 1.5, y + 1.5, CELL - 3, CELL - 3)
            cr.fill()

    def summary(self, t_ms):
        return {
            "hits": self.hits,
            "misses": self.misses,
            "targets": self.serial,
            "duration_ms": round(t_ms, 3),
        }
