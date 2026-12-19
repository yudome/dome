use dome_core::Rect;

pub const GAP: i32 = 12;

pub fn size(text: &str) -> (i32, i32) {
    let chars = text.chars().count() as i32;
    let w = (chars * 8 + 24).clamp(80, 360);
    let lines = (chars * 8 / 336).max(0) + 1;
    (w, lines * 20 + 16)
}

pub fn place(t: Rect, b: (i32, i32), screen: Rect) -> (i32, i32, &'static str) {
    let y = (t.y + t.h / 2 - b.1 / 2).clamp(screen.y, screen.y + screen.h - b.1);
    let x = (t.x + t.w / 2 - b.0 / 2).clamp(screen.x, screen.x + screen.w - b.0);
    if t.x + t.w + GAP + b.0 <= screen.x + screen.w { return (t.x + t.w + GAP, y, "right") }
    if t.x - GAP - b.0 >= screen.x { return (t.x - GAP - b.0, y, "left") }
    if t.y + t.h + GAP + b.1 <= screen.y + screen.h { return (x, t.y + t.h + GAP, "below") }
    (x, (t.y - GAP - b.1).max(screen.y), "above")
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };
    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect { Rect { x, y, w, h } }
    #[test]
    fn fit_order() {
        assert_eq!(place(r(100, 500, 80, 30), (300, 60), S), (192, 485, "right"));
        assert_eq!(place(r(1700, 500, 100, 30), (300, 60), S), (1388, 485, "left"));
        assert_eq!(place(r(0, 100, 1920, 40), (300, 60), S), (810, 152, "below"));
        assert_eq!(place(r(0, 900, 1920, 170), (300, 60), S), (810, 828, "above"));
        assert_eq!(place(r(100, 1060, 50, 20), (300, 60), S).1, 1020, "kept on screen");
    }
    #[test]
    fn sizes() {
        assert_eq!(size("ok"), (80, 36));
        assert_eq!(size(&"x".repeat(200)).0, 360);
    }
}
