use crate::stroke::Stroke;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry<'a> {
    pub stroke: &'a Stroke,
    pub fading_until: Option<u64>,
}

#[derive(Clone, Debug)]
struct BoardEntry {
    stroke: Stroke,
    fading_until: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct InkBoard {
    entries: Vec<BoardEntry>,
    next_id: u64,
}

impl InkBoard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn push(&mut self, stroke: Stroke) {
        self.next_id = self.next_id.max(stroke.id);
        self.entries.push(BoardEntry {
            stroke,
            fading_until: None,
        });
    }

    pub fn consume(&mut self, ids: &[u64], now_ns: u64, fade_ns: u64) -> usize {
        let deadline = now_ns.saturating_add(fade_ns);
        let mut marked = 0;
        for e in &mut self.entries {
            if e.fading_until.is_none() && ids.contains(&e.stroke.id) {
                e.fading_until = Some(deadline);
                marked += 1;
            }
        }
        marked
    }

    pub fn fade(&mut self, ids: &[u64], now_ns: u64, fade_ns: u64) -> usize {
        let deadline = now_ns.saturating_add(fade_ns);
        let mut marked = 0;
        for e in &mut self.entries {
            if ids.contains(&e.stroke.id)
                && e.fading_until.is_none_or(|current| deadline < current)
            {
                e.fading_until = Some(deadline);
                marked += 1;
            }
        }
        marked
    }

    pub fn expire(&mut self, now_ns: u64) -> usize {
        let before = self.entries.len();
        self.entries
            .retain(|e| e.fading_until.is_none_or(|d| now_ns < d));
        before - self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = Entry<'_>> {
        self.entries.iter().map(|e| Entry {
            stroke: &e.stroke,
            fading_until: e.fading_until,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stroke::Point;

    fn stroke(id: u64) -> Stroke {
        Stroke {
            id,
            agent: None,
            points: vec![Point {
                x: 1.0,
                y: 2.0,
                t_ns: 0,
                pressure: 1.0,
            }],
        }
    }

    #[test]
    fn ids_are_monotonic_and_skip_pushed_ids() {
        let mut board = InkBoard::new();
        assert_eq!(board.next_id(), 1);
        assert_eq!(board.next_id(), 2);
        board.push(stroke(10));
        assert_eq!(board.next_id(), 11);
    }

    #[test]
    fn consume_marks_fading_once() {
        let mut board = InkBoard::new();
        board.push(stroke(1));
        board.push(stroke(2));
        assert_eq!(board.consume(&[2], 1_000, 500), 1);
        assert_eq!(board.consume(&[2], 1_200, 500), 0);
        let entries: Vec<_> = board.iter().collect();
        assert_eq!(entries[0].fading_until, None);
        assert_eq!(entries[1].fading_until, Some(1_500));
        assert_eq!(board.len(), 2);
    }

    #[test]
    fn expire_removes_only_faded() {
        let mut board = InkBoard::new();
        board.push(stroke(1));
        board.push(stroke(2));
        board.push(stroke(3));
        assert_eq!(board.consume(&[1, 3], 1_000, 100), 2);
        assert_eq!(board.expire(1_099), 0);
        assert_eq!(board.len(), 3);
        assert_eq!(board.expire(1_100), 2);
        assert_eq!(board.len(), 1);
        assert_eq!(board.iter().next().unwrap().stroke.id, 2);
        assert_eq!(board.expire(u64::MAX), 0);
    }

    #[test]
    fn consume_saturates_deadline() {
        let mut board = InkBoard::new();
        board.push(stroke(1));
        assert_eq!(board.consume(&[1], u64::MAX - 10, 100), 1);
        assert_eq!(board.iter().next().unwrap().fading_until, Some(u64::MAX));
        assert_eq!(board.expire(u64::MAX - 1), 0);
        assert_eq!(board.expire(u64::MAX), 1);
        assert!(board.is_empty());
    }

    #[test]
    fn fade_shortens_deadline_once() {
        let mut board = InkBoard::new();
        board.push(stroke(1));
        board.consume(&[1], 1_000, 10_000);
        assert_eq!(board.fade(&[1], 2_000, 500), 1);
        assert_eq!(board.iter().next().unwrap().fading_until, Some(2_500));
        assert_eq!(board.fade(&[1], 2_100, 500), 0);
        assert_eq!(board.expire(2_499), 0);
        assert_eq!(board.expire(2_500), 1);
    }

    #[test]
    fn duplicate_ids_are_consumed_together() {
        let mut board = InkBoard::new();
        board.push(stroke(4));
        board.push(stroke(4));
        assert_eq!(board.consume(&[4], 0, 10), 2);
        assert_eq!(board.expire(10), 2);
    }
}
