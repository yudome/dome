from gi.repository import Gdk


SIZE = 4
TILE = 110
GAP = 10
BOARD = SIZE * TILE + (SIZE + 1) * GAP
COLORS = {
    0: ((0.22, 0.25, 0.31), (0.75, 0.78, 0.84)),
    2: ((0.93, 0.89, 0.82), (0.22, 0.20, 0.18)),
    4: ((0.93, 0.86, 0.75), (0.22, 0.20, 0.18)),
    8: ((0.94, 0.69, 0.47), (0.96, 0.96, 0.96)),
    16: ((0.93, 0.56, 0.38), (0.96, 0.96, 0.96)),
    32: ((0.92, 0.45, 0.33), (0.96, 0.96, 0.96)),
    64: ((0.90, 0.33, 0.23), (0.96, 0.96, 0.96)),
    128: ((0.93, 0.80, 0.37), (0.96, 0.96, 0.96)),
    256: ((0.92, 0.75, 0.29), (0.96, 0.96, 0.96)),
    512: ((0.91, 0.69, 0.21), (0.96, 0.96, 0.96)),
    1024: ((0.91, 0.62, 0.15), (0.96, 0.96, 0.96)),
    2048: ((0.89, 0.52, 0.10), (0.96, 0.96, 0.96)),
}


def _slide(line):
    values = [value for value in line if value != 0]
    output = []
    gained = 0
    reached = False
    index = 0
    while index < len(values):
        if index + 1 < len(values) and values[index] == values[index + 1]:
            merged = values[index] * 2
            output.append(merged)
            gained += merged
            if merged >= 2048:
                reached = True
            index += 2
        else:
            output.append(values[index])
            index += 1
    output.extend([0] * (SIZE - len(output)))
    return output, gained, reached


def _can_move(board):
    for row in range(SIZE):
        for col in range(SIZE):
            value = board[row][col]
            if value == 0:
                return True
            if col + 1 < SIZE and board[row][col + 1] == value:
                return True
            if row + 1 < SIZE and board[row + 1][col] == value:
                return True
    return False


class Game:
    def __init__(self, app):
        self.app = app
        self.board = [[0] * SIZE for _ in range(SIZE)]
        self.cell_buttons = []
        self.status_button = None
        self.score = 0
        self.moves = 0
        self.valid_moves = 0
        self.invalid_moves = 0
        self.reached_2048 = False
        self.ending = "duration"
        self.x0 = (app.width - BOARD) // 2
        self.y0 = (app.height - BOARD) // 2 + 20

    def build(self):
        _area, fixed = self.app.canvas(self.draw)
        self.fixed = fixed
        self.status_button = self.app.add_button(fixed, 20, 8, self.app.width - 40, 58, "score 0 max tile 0")
        for row in range(SIZE):
            for col in range(SIZE):
                x = self.x0 + GAP + col * (TILE + GAP)
                y = self.y0 + GAP + row * (TILE + GAP)
                button = self.app.add_button(fixed, x, y, TILE, TILE, f"empty row {row + 1} col {col + 1}")
                self.cell_buttons.append(button)

    def start(self, _t_ms):
        self._spawn()
        self._spawn()
        self._sync_labels()
        self.app.window.set_can_focus(True)
        self.app.window.grab_focus()

    def _spawn(self):
        empty = [(row, col) for row in range(SIZE) for col in range(SIZE) if self.board[row][col] == 0]
        if not empty:
            return None
        row, col = empty[self.app.rng.randrange(len(empty))]
        value = 4 if self.app.rng.random() < 0.1 else 2
        self.board[row][col] = value
        return row, col, value

    def _max_tile(self):
        return max(max(row) for row in self.board)

    def _sync_labels(self):
        for row in range(SIZE):
            for col in range(SIZE):
                value = self.board[row][col]
                name = f"tile row {row + 1} col {col + 1} value {value}" if value else f"empty row {row + 1} col {col + 1}"
                self.cell_buttons[row * SIZE + col].get_accessible().set_name(name)
        if self.status_button is not None:
            self.status_button.get_accessible().set_name(f"score {self.score} max tile {self._max_tile()}")
        if self.app.started:
            self.app.bump_a11y()

    def on_key(self, event):
        key = event.keyval
        if key in (Gdk.KEY_Up, Gdk.KEY_KP_Up):
            direction = "up"
        elif key in (Gdk.KEY_Down, Gdk.KEY_KP_Down):
            direction = "down"
        elif key in (Gdk.KEY_Left, Gdk.KEY_KP_Left):
            direction = "left"
        elif key in (Gdk.KEY_Right, Gdk.KEY_KP_Right):
            direction = "right"
        else:
            return False
        if not self.app.started or self.app.finished:
            return True
        self._move(direction)
        return True

    def _move(self, direction):
        previous = [row[:] for row in self.board]
        result = [row[:] for row in self.board]
        gained = 0
        reached = False
        if direction in ("left", "right"):
            for row in range(SIZE):
                line = self.board[row][:]
                if direction == "right":
                    line.reverse()
                slid, add, hit = _slide(line)
                if direction == "right":
                    slid.reverse()
                result[row] = slid
                gained += add
                reached = reached or hit
        else:
            for col in range(SIZE):
                line = [self.board[row][col] for row in range(SIZE)]
                if direction == "down":
                    line.reverse()
                slid, add, hit = _slide(line)
                if direction == "down":
                    slid.reverse()
                for row in range(SIZE):
                    result[row][col] = slid[row]
                gained += add
                reached = reached or hit
        valid = result != previous
        self.moves += 1
        spawned = None
        if valid:
            self.valid_moves += 1
            self.board = result
            self.score += gained
            self.reached_2048 = self.reached_2048 or reached
            spawned = self._spawn()
        else:
            self.invalid_moves += 1
        self.app.emit(
            "move",
            direction=direction,
            valid=valid,
            score=self.score,
            max_tile=self._max_tile(),
            spawned=None if spawned is None else {"row": spawned[0] + 1, "col": spawned[1] + 1, "value": spawned[2]},
        )
        self._sync_labels()
        if self.reached_2048:
            self.ending = "won"
            self.app.finish()
        elif not _can_move(self.board):
            self.ending = "game_over"
            self.app.finish()

    def tick(self, _t_ms):
        pass

    def _draw_text(self, cr, text, x, y, size, color, bold=False):
        cr.select_font_face(
            "DejaVu Sans",
            0,
            1 if bold else 0,
        )
        cr.set_font_size(size)
        extents = cr.text_extents(text)
        cr.set_source_rgb(*color)
        cr.move_to(x - extents.width / 2 - extents.x_bearing, y - extents.height / 2 - extents.y_bearing)
        cr.show_text(text)

    def draw(self, _widget, cr):
        cr.set_source_rgb(0.07, 0.08, 0.105)
        cr.rectangle(0, 0, self.app.width, self.app.height)
        cr.fill()
        self._draw_text(cr, f"Score {self.score}   Max tile {self._max_tile()}", self.app.width / 2, 38, 26, (0.92, 0.94, 0.97), True)
        cr.set_source_rgb(0.16, 0.19, 0.25)
        cr.rectangle(self.x0, self.y0, BOARD, BOARD)
        cr.fill()
        for row in range(SIZE):
            for col in range(SIZE):
                value = self.board[row][col]
                background, foreground = COLORS.get(value, COLORS[2048])
                x = self.x0 + GAP + col * (TILE + GAP)
                y = self.y0 + GAP + row * (TILE + GAP)
                cr.set_source_rgb(*background)
                cr.rectangle(x, y, TILE, TILE)
                cr.fill()
                if value:
                    size = 46 if value < 100 else (38 if value < 1000 else 30)
                    self._draw_text(cr, str(value), x + TILE / 2, y + TILE / 2, size, foreground, True)

    def summary(self, t_ms):
        return {
            "score": self.score,
            "max_tile": self._max_tile(),
            "moves": self.moves,
            "valid_moves": self.valid_moves,
            "invalid_moves": self.invalid_moves,
            "reached_2048": self.reached_2048,
            "ending": self.ending,
            "duration_ms": round(t_ms, 3),
            "board": self.board,
        }
