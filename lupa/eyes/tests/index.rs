use lupa_eyes::{
    Detection, ElementId, ElementIndex, ElementKind, Rect, WaitCondition, WaiterId,
};

const W: u64 = 1;

fn det<'a>(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    kind: ElementKind,
    text: Option<&'a str>,
) -> Detection<'a> {
    Detection {
        rect: Rect::new(x, y, w, h),
        kind,
        score: 0.9,
        text,
        icon_label: None,
    }
}

fn id_of(ix: &ElementIndex, text: &str) -> ElementId {
    ix.elements(W)
        .iter()
        .find(|e| e.text.as_deref() == Some(text))
        .unwrap()
        .id
}

#[test]
fn ids_stable_across_jitter() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    ix.update(
        W,
        &[full],
        &[
            det(100, 100, 64, 28, ElementKind::Button, Some("Send")),
            det(300, 100, 64, 28, ElementKind::Icon, None),
        ],
    );
    let ids: Vec<ElementId> = ix.elements(W).iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), 2);
    ix.update(
        W,
        &[full],
        &[
            det(102, 101, 64, 28, ElementKind::Button, Some("Send")),
            det(299, 103, 64, 28, ElementKind::Icon, None),
        ],
    );
    let ids2: Vec<ElementId> = ix.elements(W).iter().map(|e| e.id).collect();
    assert_eq!(ids, ids2);
    assert_eq!(
        ix.get(W, ids[0]).unwrap().rect,
        Rect::new(102, 101, 64, 28)
    );
}

#[test]
fn kind_change_keeps_id() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    ix.update(
        W,
        &[full],
        &[det(100, 100, 64, 28, ElementKind::Text, Some("Send"))],
    );
    let id = ix.elements(W)[0].id;
    ix.update(
        W,
        &[full],
        &[det(101, 100, 64, 28, ElementKind::Button, Some("Send"))],
    );
    assert_eq!(ix.elements(W)[0].id, id);
    assert_eq!(ix.elements(W)[0].kind, ElementKind::Button);
}

#[test]
fn only_changed_tiles_replaced() {
    let mut ix = ElementIndex::new();
    let tile_a = Rect::new(0, 0, 500, 500);
    let tile_b = Rect::new(1000, 0, 500, 500);
    ix.update(
        W,
        &[tile_a, tile_b],
        &[
            det(10, 10, 64, 28, ElementKind::Button, Some("A")),
            det(1010, 10, 64, 28, ElementKind::Button, Some("B")),
        ],
    );
    let a = id_of(&ix, "A");
    let b = id_of(&ix, "B");
    ix.update(
        W,
        &[tile_a],
        &[det(10, 10, 64, 28, ElementKind::Button, Some("A2"))],
    );
    assert_eq!(ix.elements(W).len(), 2);
    assert_eq!(id_of(&ix, "B"), b);
    assert_eq!(id_of(&ix, "A2"), a);
    ix.update(
        W,
        &[tile_a],
        &[det(200, 200, 64, 28, ElementKind::Button, Some("A3"))],
    );
    let a3 = id_of(&ix, "A3");
    assert_ne!(a3, a);
    assert_eq!(ix.elements(W).len(), 2);
    ix.update(W, &[tile_a], &[]);
    assert_eq!(ix.elements(W).len(), 1);
    assert_eq!(id_of(&ix, "B"), b);
}

#[test]
fn detections_outside_changed_tiles_ignored() {
    let mut ix = ElementIndex::new();
    let tile_a = Rect::new(0, 0, 500, 500);
    let tile_b = Rect::new(1000, 0, 500, 500);
    ix.update(
        W,
        &[tile_a, tile_b],
        &[
            det(10, 10, 64, 28, ElementKind::Button, Some("A")),
            det(1010, 10, 64, 28, ElementKind::Button, Some("B")),
        ],
    );
    let a = id_of(&ix, "A");
    let b = id_of(&ix, "B");
    ix.update(
        W,
        &[tile_a],
        &[
            det(10, 10, 64, 28, ElementKind::Button, Some("A")),
            det(1010, 10, 64, 28, ElementKind::Button, Some("B")),
        ],
    );
    assert_eq!(ix.elements(W).len(), 2);
    assert_eq!(id_of(&ix, "B"), b);
    assert_eq!(id_of(&ix, "A"), a);
}

#[test]
fn marks_in_reading_order() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    ix.update(
        W,
        &[full],
        &[
            det(10, 50, 50, 20, ElementKind::Text, Some("A")),
            det(200, 10, 50, 20, ElementKind::Text, Some("B")),
            det(100, 10, 64, 28, ElementKind::Button, Some("Send")),
        ],
    );
    let mut marks = String::new();
    ix.render_marks(W, &mut marks);
    assert_eq!(
        marks,
        "#3 button \"Send\" (100,10 64x28)\n#2 text \"B\" (200,10 50x20)\n#1 text \"A\" (10,50 50x20)\n"
    );
}

#[test]
fn waiters_fire_on_condition() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    let appear = ix.add_waiter(W, WaitCondition::TextAppears("send".into()));
    let disappear = ix.add_waiter(W, WaitCondition::TextDisappears("Send".into()));
    let region = ix.add_waiter(W, WaitCondition::RegionChanges(Rect::new(900, 500, 100, 100)));
    let fired: Vec<WaiterId> = ix
        .update(
            W,
            &[full],
            &[det(100, 100, 64, 28, ElementKind::Button, Some("Send"))],
        )
        .to_vec();
    assert_eq!(fired, vec![appear, region]);
    assert!(
        ix.update(
            W,
            &[full],
            &[det(100, 100, 64, 28, ElementKind::Button, Some("Send"))],
        )
        .is_empty()
    );
    let fired: Vec<WaiterId> = ix.update(W, &[full], &[]).to_vec();
    assert_eq!(fired, vec![disappear]);
    assert!(ix.update(W, &[full], &[]).is_empty());
}

#[test]
fn forget_clears_window_elements_and_waiters() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    let waiter = ix.add_waiter(W, WaitCondition::TextAppears("Send".into()));
    ix.update(
        W,
        &[full],
        &[det(100, 100, 64, 28, ElementKind::Button, Some("Send"))],
    );
    assert!(!ix.elements(W).is_empty());
    ix.forget(W);
    assert!(ix.elements(W).is_empty());
    assert!(!ix.cancel_waiter(waiter));
}

#[test]
fn region_waiter_needs_intersecting_tile() {
    let mut ix = ElementIndex::new();
    let region = ix.add_waiter(W, WaitCondition::RegionChanges(Rect::new(1800, 900, 100, 100)));
    assert!(ix.update(W, &[Rect::new(0, 0, 100, 100)], &[]).is_empty());
    let fired: Vec<WaiterId> = ix
        .update(W, &[Rect::new(1800, 900, 10, 10)], &[])
        .to_vec();
    assert_eq!(fired, vec![region]);
}

#[test]
fn waiter_scoped_to_window_and_cancellable() {
    let mut ix = ElementIndex::new();
    let other = ix.add_waiter(2, WaitCondition::TextAppears("Send".into()));
    assert!(
        ix.update(
            W,
            &[Rect::new(0, 0, 1920, 1080)],
            &[det(100, 100, 64, 28, ElementKind::Button, Some("Send"))],
        )
        .is_empty()
    );
    assert!(ix.cancel_waiter(other));
    assert!(!ix.cancel_waiter(other));
}

#[test]
fn queries_by_text_kind_id_nearest() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 1920, 1080);
    ix.update(
        W,
        &[full],
        &[
            det(100, 100, 64, 28, ElementKind::Button, Some("Send")),
            det(200, 100, 64, 28, ElementKind::Button, Some("Cancel")),
            det(500, 500, 24, 24, ElementKind::Icon, None),
        ],
    );
    let send = id_of(&ix, "Send");
    let cancel = id_of(&ix, "Cancel");
    let mut out = Vec::new();
    ix.find_text(W, "END", &mut out);
    assert_eq!(out, vec![send]);
    out.clear();
    ix.find_text(W, "can", &mut out);
    assert_eq!(out, vec![cancel]);
    out.clear();
    ix.find_kind(W, ElementKind::Button, &mut out);
    assert_eq!(out, vec![send, cancel]);
    let nearest = ix.nearest(W, 520, 520).unwrap();
    assert_eq!(nearest.kind, ElementKind::Icon);
    assert_eq!(ix.get(W, send).unwrap().text.as_deref(), Some("Send"));
    assert!(ix.get(W, ElementId(9999)).is_none());
}
