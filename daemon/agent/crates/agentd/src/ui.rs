use dome_core::{Rect, serde_json::{Value, json}};

pub const GAP: i32 = 12;

pub const ROOM: (i32, i32) = (420, 132);
pub const ASK: (i32, i32) = (520, 104);
pub const PICK: (i32, i32) = (300, 44);

fn screen_of(t: Rect, screens: &[Rect]) -> Rect {
    let (x, y) = t.center();
    screens.iter().copied().find(|s| x >= s.x && y >= s.y && x < s.x + s.w && y < s.y + s.h).or(screens.first().copied()).unwrap_or(Rect { x: 0, y: 0, w: 1920, h: 1080 })
}

fn cross(a: Rect, b: Rect) -> bool { a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h }

fn shown(b: Rect, side: &str) -> Value { json!({"x": b.x, "y": b.y, "w": b.w, "h": b.h, "side": side}) }

pub fn near(t: Rect, room: (i32, i32), screens: &[Rect]) -> Value {
    let (x, y, side) = place(t, room, screen_of(t, screens));
    shown(Rect { x, y, w: room.0, h: room.1 }, side)
}

pub fn spread(targets: &[Option<Rect>], screens: &[Rect]) -> Vec<Value> {
    let mut taken: Vec<Rect> = targets.iter().flatten().copied().collect();
    targets.iter().map(|t| {
        let Some(t) = *t else { return Value::Null };
        let s = screen_of(t, screens);
        let (x, y, side) = place(t, PICK, s);
        let spot = |y: i32| Rect { x, y, w: PICK.0, h: PICK.1 };
        let free = |b: &Rect| b.y >= s.y && b.y + b.h <= s.y + s.h && !taken.iter().any(|o| cross(*b, *o));
        let b = (0..s.h / 4).flat_map(|i| [spot(y + i * 4), spot(y - i * 4)]).find(free).unwrap_or(spot(y));
        taken.push(b);
        shown(b, side)
    }).collect()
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
    fn boxed(v: &Value) -> Rect { let n = |k: &str| v[k].as_i64().unwrap() as i32; r(n("x"), n("y"), n("w"), n("h")) }
    #[test]
    fn choices_never_cover_each_other_or_a_target() {
        for (gap, x) in [(20, 100), (30, 0), (48, 1500), (24, 1800)] {
            let rows: Vec<Rect> = (0..6).map(|i| r(x, 300 + i * gap, 90, 18)).collect();
            let all: Vec<Rect> = spread(&rows.iter().map(|t| Some(*t)).collect::<Vec<_>>(), &[S]).iter().map(boxed).collect();
            for (i, a) in all.iter().enumerate() {
                assert!(!rows.iter().any(|t| cross(*a, *t)), "{gap} covers a target");
                assert!(!all[i + 1..].iter().any(|b| cross(*a, *b)), "{gap} covers a choice");
                assert!(a.y >= 0 && a.y + a.h <= 1080);
            }
        }
        assert!(spread(&[None], &[S])[0].is_null());
    }
    #[test]
    fn a_bubble_stays_on_the_screen_of_its_target() {
        let b = boxed(&near(r(2000, 400, 80, 30), ROOM, &[S, r(1920, 0, 2560, 1440)]));
        assert_eq!((b.x, b.x + b.w <= 4480), (2092, true));
    }
    #[test]
    fn fit_order() {
        assert_eq!(place(r(100, 500, 80, 30), (300, 60), S), (192, 485, "right"));
        assert_eq!(place(r(1700, 500, 100, 30), (300, 60), S), (1388, 485, "left"));
        assert_eq!(place(r(0, 100, 1920, 40), (300, 60), S), (810, 152, "below"));
        assert_eq!(place(r(0, 900, 1920, 170), (300, 60), S), (810, 828, "above"));
        assert_eq!(place(r(100, 1060, 50, 20), (300, 60), S).1, 1020, "kept on screen");
    }
}
