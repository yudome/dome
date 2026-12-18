use lupa_eyes::a11y::{
    A11yEvent, A11yEventKind, A11yNode, A11ySnapshot, A11yTarget, Coverage, ExtentIssue, Refresh,
    WindowQuery, check_extents, node_kind,
};
use lupa_eyes::{Detection, ElementId, ElementIndex, ElementKind, Rect, Source};

fn node(
    path: &str,
    role: &str,
    name: &str,
    states: &[&str],
    interfaces: &[&str],
    rect: Rect,
    text: Option<&str>,
) -> A11yNode {
    let states: Vec<String> = states.iter().map(|s| (*s).to_owned()).collect();
    let interfaces: Vec<String> = interfaces.iter().map(|s| (*s).to_owned()).collect();
    A11yNode {
        target: A11yTarget::new(":1.7", path),
        parent: None,
        role: role.to_owned(),
        kind: node_kind(role, &states, &interfaces),
        name: name.to_owned(),
        description: String::new(),
        states,
        interfaces,
        rect,
        text: text.map(str::to_owned),
    }
}

fn app() -> Option<A11yTarget> {
    Some(A11yTarget::new(":1.7", "/org/a11y/atspi/accessible/root"))
}

#[test]
fn filters_visible_showing_interactive_and_maps_kinds() {
    let raw = vec![
        node(
            "/b1",
            "button",
            "Run",
            &["showing", "visible", "enabled"],
            &["Action"],
            Rect::new(10, 10, 80, 24),
            None,
        ),
        node(
            "/hidden",
            "entry",
            "Hidden",
            &["visible"],
            &["EditableText"],
            Rect::new(10, 50, 120, 24),
            Some("nope"),
        ),
        node(
            "/defunct",
            "link",
            "Gone",
            &["showing", "visible", "defunct"],
            &["Action"],
            Rect::new(10, 90, 80, 20),
            None,
        ),
        node(
            "/label",
            "label",
            "Settings",
            &["showing", "visible"],
            &["Text"],
            Rect::new(10, 110, 80, 20),
            None,
        ),
        node(
            "/check",
            "check box",
            "Remember",
            &["showing", "visible"],
            &["Action"],
            Rect::new(20, 140, 18, 18),
            None,
        ),
        node(
            "/slider",
            "slider",
            "Volume",
            &["showing", "visible"],
            &["Value"],
            Rect::new(20, 170, 200, 18),
            None,
        ),
        node(
            "/entry",
            "entry",
            "Display name",
            &["showing", "visible", "editable"],
            &["EditableText", "Text"],
            Rect::new(20, 200, 220, 30),
            Some("Desktop User"),
        ),
        node(
            "/text",
            "text",
            "Notes",
            &["showing", "visible", "editable"],
            &["EditableText", "Text"],
            Rect::new(20, 240, 200, 80),
            Some("hello"),
        ),
        node(
            "/static",
            "text",
            "Read only",
            &["showing", "visible"],
            &["Text"],
            Rect::new(20, 330, 100, 20),
            Some("static"),
        ),
        node(
            "/tab",
            "page tab",
            "General",
            &["showing", "visible", "selectable"],
            &["Action"],
            Rect::new(20, 360, 90, 28),
            None,
        ),
    ];
    let snap = A11ySnapshot::from_nodes(9, app(), raw, Some((800, 600)), Some((100, 80)));
    assert_eq!(snap.coverage, Coverage::Accessibility);
    assert_eq!(snap.source(), Source::Accessibility);
    assert!(snap.bogus.is_empty());
    let names: Vec<&str> = snap.nodes.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "Run",
            "Remember",
            "Volume",
            "Display name",
            "Notes",
            "General"
        ]
    );
    let kinds: Vec<ElementKind> = snap.nodes.iter().map(|n| n.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ElementKind::Button,
            ElementKind::Checkbox,
            ElementKind::Slider,
            ElementKind::Field,
            ElementKind::Field,
            ElementKind::Button
        ]
    );
    assert_eq!(snap.nodes[3].label().as_deref(), Some("Desktop User"));
    assert_eq!(snap.nodes[4].label().as_deref(), Some("hello"));
    assert_eq!(snap.nodes[0].label().as_deref(), Some("Run"));
}

#[test]
fn coverage_falls_back_without_sane_interactive_nodes() {
    let label = node(
        "/label",
        "label",
        "Just text",
        &["showing", "visible"],
        &[],
        Rect::new(5, 5, 100, 20),
        None,
    );
    let snap = A11ySnapshot::from_nodes(1, app(), vec![label], Some((640, 480)), None);
    assert!(snap.nodes.is_empty());
    assert_eq!(snap.coverage, Coverage::Ocr);
    assert_eq!(snap.source(), Source::Ocr);

    let zero = node(
        "/zero",
        "button",
        "Zero",
        &["showing", "visible"],
        &["Action"],
        Rect::new(0, 0, 0, 0),
        None,
    );
    let snap = A11ySnapshot::from_nodes(1, app(), vec![zero], Some((640, 480)), None);
    assert_eq!(snap.coverage, Coverage::Ocr);
    assert_eq!(snap.bogus.len(), 1);
    assert_eq!(snap.bogus[0].issue, ExtentIssue::AllZero);
    assert!(snap.usable_nodes().is_empty());

    let degenerate = node(
        "/deg",
        "entry",
        "Bad",
        &["showing", "visible"],
        &["EditableText"],
        Rect::new(5, 5, -10, 20),
        None,
    );
    let snap = A11ySnapshot::from_nodes(1, app(), vec![degenerate], None, None);
    assert_eq!(snap.bogus[0].issue, ExtentIssue::Degenerate);
    assert_eq!(snap.coverage, Coverage::Ocr);
}

#[test]
fn detects_screen_absolute_and_out_of_window_extents() {
    assert_eq!(
        check_extents(Rect::new(0, 0, 0, 0), Some((800, 600)), None),
        Err(ExtentIssue::AllZero)
    );
    assert_eq!(
        check_extents(Rect::new(0, 0, 800, 600), Some((800, 600)), None),
        Ok(())
    );
    assert_eq!(
        check_extents(
            Rect::new(850, 120, 80, 30),
            Some((800, 600)),
            Some((800, 80))
        ),
        Err(ExtentIssue::ScreenAbsolute)
    );
    assert_eq!(
        check_extents(
            Rect::new(900, 500, 80, 30),
            Some((800, 600)),
            Some((100, 80))
        ),
        Err(ExtentIssue::OutOfWindow)
    );
    let raw = vec![
        node(
            "/shifted",
            "button",
            "Shifted",
            &["showing", "visible"],
            &["Action"],
            Rect::new(850, 120, 80, 30),
            None,
        ),
        node(
            "/local",
            "button",
            "Local",
            &["showing", "visible"],
            &["Action"],
            Rect::new(40, 50, 80, 24),
            None,
        ),
    ];
    let snap = A11ySnapshot::from_nodes(2, app(), raw, Some((800, 600)), Some((800, 80)));
    assert_eq!(snap.coverage, Coverage::Accessibility);
    assert_eq!(snap.bogus.len(), 1);
    assert_eq!(snap.bogus[0].issue, ExtentIssue::ScreenAbsolute);
    assert_eq!(snap.bogus[0].target.path, "/shifted");
    assert_eq!(
        snap.issue_for(&A11yTarget::new(":1.7", "/shifted")),
        Some(ExtentIssue::ScreenAbsolute)
    );
    assert_eq!(snap.usable_nodes().len(), 1);
    assert_eq!(snap.usable_nodes()[0].name, "Local");
}

#[test]
fn event_updates_state_and_focus_in_place_and_requests_refresh() {
    let raw = vec![
        node(
            "/b1",
            "button",
            "Run",
            &["showing", "visible", "focused"],
            &["Action"],
            Rect::new(10, 10, 80, 24),
            None,
        ),
        node(
            "/e1",
            "entry",
            "Name",
            &["showing", "visible"],
            &["EditableText"],
            Rect::new(10, 50, 120, 24),
            None,
        ),
    ];
    let mut snap = A11ySnapshot::from_nodes(3, app(), raw, Some((400, 300)), None);
    let b1 = A11yTarget::new(":1.7", "/b1");
    let e1 = A11yTarget::new(":1.7", "/e1");
    let other = A11yTarget::new(":1.99", "/x");
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: b1.clone(),
            kind: A11yEventKind::NameChanged("Stop".to_owned()),
        }),
        None
    );
    assert_eq!(snap.nodes[0].label().as_deref(), Some("Stop"));
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: other,
            kind: A11yEventKind::BoundsChanged,
        }),
        None
    );
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: b1.clone(),
            kind: A11yEventKind::StateChanged {
                state: "checked".to_owned(),
                enabled: true,
            },
        }),
        None
    );
    assert!(snap.nodes[0].states.iter().any(|s| s == "checked"));
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: e1.clone(),
            kind: A11yEventKind::Focus,
        }),
        None
    );
    assert!(snap.nodes[1].states.iter().any(|s| s == "focused"));
    assert!(!snap.nodes[0].states.iter().any(|s| s == "focused"));
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: b1.clone(),
            kind: A11yEventKind::BoundsChanged,
        }),
        Some(Refresh::Node(b1.clone()))
    );
    assert_eq!(
        snap.apply_event(&A11yEvent {
            target: b1.clone(),
            kind: A11yEventKind::ChildrenChanged {
                operation: "insert".to_owned(),
                index: 0,
                child: None,
            },
        }),
        Some(Refresh::Children(b1.clone()))
    );
    let _ = snap.apply_event(&A11yEvent {
        target: b1.clone(),
        kind: A11yEventKind::StateChanged {
            state: "showing".to_owned(),
            enabled: false,
        },
    });
    assert!(snap.nodes.iter().all(|n| n.target != b1));
    assert_eq!(snap.coverage, Coverage::Accessibility);
    let _ = snap.apply_event(&A11yEvent {
        target: e1,
        kind: A11yEventKind::StateChanged {
            state: "visible".to_owned(),
            enabled: false,
        },
    });
    assert!(snap.nodes.is_empty());
    assert_eq!(snap.coverage, Coverage::Ocr);
}

#[test]
fn element_index_ingests_accessibility_with_source_and_stable_ids() {
    let mut ix = ElementIndex::new();
    let raw = vec![
        node(
            "/b1",
            "button",
            "Save",
            &["showing", "visible"],
            &["Action"],
            Rect::new(10, 10, 80, 24),
            None,
        ),
        node(
            "/e1",
            "entry",
            "Name",
            &["showing", "visible"],
            &["EditableText"],
            Rect::new(20, 50, 200, 30),
            Some("Ada"),
        ),
    ];
    let snap = A11ySnapshot::from_nodes(4, app(), raw, Some((400, 300)), None);
    ix.ingest_accessibility(4, &snap);
    let elements = ix.elements(4);
    assert_eq!(elements.len(), 2);
    assert!(elements.iter().all(|e| e.source == Source::Accessibility));
    assert_eq!(elements[0].id, ElementId(1));
    assert_eq!(elements[0].text.as_deref(), Some("Save"));
    assert_eq!(elements[1].text.as_deref(), Some("Ada"));
    let ids: Vec<ElementId> = elements.iter().map(|e| e.id).collect();

    let moved = vec![
        node(
            "/b1",
            "button",
            "Save",
            &["showing", "visible"],
            &["Action"],
            Rect::new(11, 11, 80, 24),
            None,
        ),
        node(
            "/e1",
            "entry",
            "Name",
            &["showing", "visible"],
            &["EditableText"],
            Rect::new(21, 51, 200, 30),
            Some("Ada"),
        ),
    ];
    let snap2 = A11ySnapshot::from_nodes(4, app(), moved, Some((400, 300)), None);
    ix.ingest_accessibility(4, &snap2);
    let ids2: Vec<ElementId> = ix.elements(4).iter().map(|e| e.id).collect();
    assert_eq!(ids, ids2);

    let empty = A11ySnapshot::empty(4);
    ix.ingest_accessibility(4, &empty);
    assert!(ix.elements(4).is_empty());
}

#[test]
fn sourced_updates_tag_detector_and_ocr() {
    let mut ix = ElementIndex::new();
    let full = Rect::new(0, 0, 400, 300);
    let dets = [
        Detection {
            rect: Rect::new(10, 10, 80, 24),
            kind: ElementKind::Button,
            score: 0.9,
            text: Some("Detector"),
            icon_label: None,
        },
        Detection {
            rect: Rect::new(10, 60, 120, 20),
            kind: ElementKind::Text,
            score: 0.8,
            text: Some("Ocr"),
            icon_label: None,
        },
    ];
    ix.update_sourced(5, &[full], &dets, &[Source::Detector, Source::Ocr]);
    let elements = ix.elements(5);
    assert_eq!(elements[0].source, Source::Detector);
    assert_eq!(elements[1].source, Source::Ocr);
    ix.update(5, &[full], &dets[..1]);
    assert_eq!(ix.elements(5)[0].source, Source::Ocr);
}

#[test]
fn window_query_carries_bounds() {
    let query = WindowQuery::new(12, 345, "Settings").with_bounds((100, 80), (800, 600));
    assert_eq!(query.window, 12);
    assert_eq!(query.pid, 345);
    assert_eq!(query.title, "Settings");
    assert_eq!(query.origin, Some((100, 80)));
    assert_eq!(query.size, Some((800, 600)));
}
