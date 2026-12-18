use crate::error::{EyesError, Result};
use crate::{Detection, Element, ElementId, ElementIndex, ElementKind, Rect, Source, WaiterId};
use async_io::Timer;
use atspi::events::{Event, FocusEvents, ObjectEvents};
use atspi::proxy::accessible::AccessibleProxy;
use atspi::proxy::action::ActionProxy;
use atspi::proxy::component::ComponentProxy;
use atspi::proxy::editable_text::EditableTextProxy;
use atspi::proxy::text::TextProxy;
use atspi::{
    AccessibilityConnection, CoordType, Interface, InterfaceSet, ObjectRefOwned, State, StateSet,
};
use futures_lite::future;
use futures_lite::stream::StreamExt;
use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zbus::Connection;
use zbus::names::BusName;
use zbus::proxy::CacheProperties;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 4000;
const EXTENT_TOLERANCE: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    Accessibility,
    Ocr,
}

impl fmt::Display for Coverage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Accessibility => "a11y",
            Self::Ocr => "ocr",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExtentIssue {
    AllZero,
    Degenerate,
    OutOfWindow,
    ScreenAbsolute,
}

impl fmt::Display for ExtentIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllZero => "all-zero",
            Self::Degenerate => "degenerate",
            Self::OutOfWindow => "out-of-window",
            Self::ScreenAbsolute => "screen-absolute",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtentReport {
    pub target: A11yTarget,
    pub rect: Rect,
    pub issue: ExtentIssue,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct A11yTarget {
    pub bus: String,
    pub path: String,
}

impl A11yTarget {
    pub fn new(bus: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            bus: bus.into(),
            path: path.into(),
        }
    }

    fn from_ref(object: &ObjectRefOwned) -> Option<Self> {
        if object.is_null() {
            return None;
        }
        let bus = object.name_as_str()?;
        let path = object.path_as_str();
        if bus.is_empty() || path.is_empty() {
            return None;
        }
        Some(Self::new(bus, path))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowQuery {
    pub window: u64,
    pub pid: u32,
    pub title: String,
    pub size: Option<(u32, u32)>,
    pub origin: Option<(i32, i32)>,
}

impl WindowQuery {
    pub fn new(window: u64, pid: u32, title: impl Into<String>) -> Self {
        Self {
            window,
            pid,
            title: title.into(),
            size: None,
            origin: None,
        }
    }

    pub fn with_bounds(mut self, origin: (i32, i32), size: (u32, u32)) -> Self {
        self.origin = Some(origin);
        self.size = Some(size);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub target: A11yTarget,
    pub parent: Option<A11yTarget>,
    pub role: String,
    pub kind: ElementKind,
    pub name: String,
    pub description: String,
    pub states: Vec<String>,
    pub interfaces: Vec<String>,
    pub rect: Rect,
    pub text: Option<String>,
}

impl A11yNode {
    pub fn is_interactive(&self) -> bool {
        interactive(&self.role, &self.states, &self.interfaces)
    }

    pub fn label(&self) -> Option<String> {
        if let Some(text) = &self.text
            && !text.is_empty()
        {
            return Some(text.clone());
        }
        if !self.name.is_empty() {
            return Some(self.name.clone());
        }
        if !self.description.is_empty() {
            return Some(self.description.clone());
        }
        None
    }

    pub fn element(&self, id: ElementId) -> Element {
        Element {
            id,
            rect: self.rect,
            kind: self.kind,
            score: 1.0,
            text: self.label(),
            icon_label: None,
            source: Source::Accessibility,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum A11yEventKind {
    NameChanged(String),
    ChildrenChanged {
        operation: String,
        index: i32,
        child: Option<A11yTarget>,
    },
    StateChanged {
        state: String,
        enabled: bool,
    },
    BoundsChanged,
    Focus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yEvent {
    pub target: A11yTarget,
    pub kind: A11yEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refresh {
    Node(A11yTarget),
    Children(A11yTarget),
}

#[derive(Clone, Debug, PartialEq)]
pub struct A11ySnapshot {
    pub window: u64,
    pub app: Option<A11yTarget>,
    pub nodes: Vec<A11yNode>,
    pub coverage: Coverage,
    pub bogus: Vec<ExtentReport>,
}

impl A11ySnapshot {
    pub fn empty(window: u64) -> Self {
        Self {
            window,
            app: None,
            nodes: Vec::new(),
            coverage: Coverage::Ocr,
            bogus: Vec::new(),
        }
    }

    pub fn from_nodes(
        window: u64,
        app: Option<A11yTarget>,
        raw: Vec<A11yNode>,
        size: Option<(u32, u32)>,
        origin: Option<(i32, i32)>,
    ) -> Self {
        let mut nodes = Vec::new();
        let mut bogus = Vec::new();
        for node in raw {
            if !visible_showing(&node.states) || !node.is_interactive() {
                continue;
            }
            if let Err(issue) = check_extents(node.rect, size, origin) {
                bogus.push(ExtentReport {
                    target: node.target.clone(),
                    rect: node.rect,
                    issue,
                });
            }
            nodes.push(node);
        }
        let coverage = if nodes
            .iter()
            .any(|node| !bogus.iter().any(|report| report.target == node.target))
        {
            Coverage::Accessibility
        } else {
            Coverage::Ocr
        };
        Self {
            window,
            app,
            nodes,
            coverage,
            bogus,
        }
    }

    pub fn usable_nodes(&self) -> Vec<&A11yNode> {
        self.nodes
            .iter()
            .filter(|node| !self.bogus.iter().any(|report| report.target == node.target))
            .collect()
    }

    pub fn issue_for(&self, target: &A11yTarget) -> Option<ExtentIssue> {
        self.bogus
            .iter()
            .find(|report| &report.target == target)
            .map(|report| report.issue)
    }

    pub fn source(&self) -> Source {
        match self.coverage {
            Coverage::Accessibility => Source::Accessibility,
            Coverage::Ocr => Source::Ocr,
        }
    }

    pub fn apply_event(&mut self, event: &A11yEvent) -> Option<Refresh> {
        if let Some(app) = &self.app
            && app.bus != event.target.bus
        {
            return None;
        }
        match &event.kind {
            A11yEventKind::NameChanged(name) => {
                if let Some(node) = self.nodes.iter_mut().find(|node| node.target == event.target) {
                    node.name.clone_from(name);
                }
                None
            }
            A11yEventKind::StateChanged { state, enabled } => {
                let mut refresh = None;
                let mut found = false;
                for node in &mut self.nodes {
                    if node.target == event.target {
                        found = true;
                        if *enabled {
                            if !node.states.iter().any(|s| s == state) {
                                node.states.push(state.clone());
                            }
                        } else {
                            node.states.retain(|s| s != state);
                        }
                    }
                }
                if !found && *enabled && matches!(state.as_str(), "showing" | "visible") {
                    refresh = Some(Refresh::Node(event.target.clone()));
                }
                if !*enabled && matches!(state.as_str(), "showing" | "visible" | "defunct") {
                    self.nodes.retain(|node| node.target != event.target);
                    self.bogus.retain(|report| report.target != event.target);
                }
                self.recompute_coverage();
                refresh
            }
            A11yEventKind::Focus => {
                for node in &mut self.nodes {
                    if node.target == event.target {
                        if !node.states.iter().any(|s| s == "focused") {
                            node.states.push("focused".to_owned());
                        }
                    } else {
                        node.states.retain(|s| s != "focused");
                    }
                }
                None
            }
            A11yEventKind::BoundsChanged => Some(Refresh::Node(event.target.clone())),
            A11yEventKind::ChildrenChanged { .. } => Some(Refresh::Children(event.target.clone())),
        }
    }

    fn recompute_coverage(&mut self) {
        self.nodes
            .retain(|node| visible_showing(&node.states) && node.is_interactive());
        self.bogus
            .retain(|report| self.nodes.iter().any(|node| node.target == report.target));
        self.coverage = if self
            .nodes
            .iter()
            .any(|node| !self.bogus.iter().any(|report| report.target == node.target))
        {
            Coverage::Accessibility
        } else {
            Coverage::Ocr
        };
    }
}

pub fn check_extents(
    rect: Rect,
    size: Option<(u32, u32)>,
    origin: Option<(i32, i32)>,
) -> std::result::Result<(), ExtentIssue> {
    if rect.x == 0 && rect.y == 0 && rect.w == 0 && rect.h == 0 {
        return Err(ExtentIssue::AllZero);
    }
    if rect.w <= 0 || rect.h <= 0 {
        return Err(ExtentIssue::Degenerate);
    }
    let Some((width, height)) = size else {
        return Ok(());
    };
    let width = width as i32;
    let height = height as i32;
    let out = rect.x < -EXTENT_TOLERANCE
        || rect.y < -EXTENT_TOLERANCE
        || rect.right() > width + EXTENT_TOLERANCE
        || rect.bottom() > height + EXTENT_TOLERANCE;
    if !out {
        return Ok(());
    }
    if let Some((ox, oy)) = origin
        && (ox != 0 || oy != 0)
    {
        let shifted = Rect::new(rect.x - ox, rect.y - oy, rect.w, rect.h);
        let fits = shifted.x >= -EXTENT_TOLERANCE
            && shifted.y >= -EXTENT_TOLERANCE
            && shifted.right() <= width + EXTENT_TOLERANCE
            && shifted.bottom() <= height + EXTENT_TOLERANCE;
        if fits {
            return Err(ExtentIssue::ScreenAbsolute);
        }
    }
    Err(ExtentIssue::OutOfWindow)
}

fn visible_showing(states: &[String]) -> bool {
    let has = |name: &str| states.iter().any(|s| s == name);
    has("showing") && has("visible") && !has("defunct")
}

pub fn is_interactive_role(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "push button"
            | "toggle button"
            | "check box"
            | "radio button"
            | "menu item"
            | "check menu item"
            | "radio menu item"
            | "link"
            | "entry"
            | "password text"
            | "combo box"
            | "spin button"
            | "slider"
            | "list item"
            | "page tab"
            | "tree item"
    )
}

fn has_str(values: &[String], needle: &str) -> bool {
    values.iter().any(|value| value == needle)
}

fn interactive(role: &str, states: &[String], interfaces: &[String]) -> bool {
    if is_interactive_role(role) {
        return true;
    }
    role == "text" && (has_str(states, "editable") || has_str(interfaces, "EditableText"))
}

pub fn node_kind(role: &str, states: &[String], interfaces: &[String]) -> ElementKind {
    match role {
        "check box" | "radio button" | "check menu item" | "radio menu item" | "toggle button" => {
            ElementKind::Checkbox
        }
        "slider" | "spin button" | "dial" | "scroll bar" => ElementKind::Slider,
        "entry" | "password text" | "combo box" => ElementKind::Field,
        "text" if has_str(states, "editable") || has_str(interfaces, "EditableText") => {
            ElementKind::Field
        }
        "text" | "label" | "heading" | "paragraph" | "caption" => ElementKind::Text,
        "link" => ElementKind::Link,
        "icon" | "image" => ElementKind::Icon,
        "button" | "push button" | "menu item" | "list item" | "page tab" | "tree item" => {
            ElementKind::Button
        }
        _ => ElementKind::Other,
    }
}

impl ElementIndex {
    pub fn ingest_accessibility(&mut self, window: u64, snapshot: &A11ySnapshot) -> &[WaiterId] {
        let nodes = snapshot.usable_nodes();
        let labels: Vec<Option<String>> = nodes.iter().map(|node| node.label()).collect();
        let detections: Vec<Detection<'_>> = nodes
            .iter()
            .zip(labels.iter())
            .map(|(node, label)| Detection {
                rect: node.rect,
                kind: node.kind,
                score: 1.0,
                text: label.as_deref(),
                icon_label: None,
            })
            .collect();
        let sources = vec![Source::Accessibility; detections.len()];
        let mut cover: Option<Rect> = None;
        let mut include = |rect: Rect| {
            if rect.w <= 0 || rect.h <= 0 {
                return;
            }
            cover = Some(match cover {
                None => rect,
                Some(c) => {
                    let x = c.x.min(rect.x);
                    let y = c.y.min(rect.y);
                    let right = c.right().max(rect.right());
                    let bottom = c.bottom().max(rect.bottom());
                    Rect::new(x, y, right - x, bottom - y)
                }
            });
        };
        for element in self.elements(window) {
            include(element.rect);
        }
        for node in &nodes {
            include(node.rect);
        }
        match cover {
            Some(rect) => self.update_sourced(window, &[rect], &detections, &sources),
            None => {
                let empty: [Detection<'_>; 0] = [];
                self.update_sourced(window, &[], &empty, &[])
            }
        }
    }
}

pub struct A11yReader {
    conn: AccessibilityConnection,
    timeout: Duration,
    events: Receiver<A11yEvent>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl A11yReader {
    pub fn new(timeout: Duration) -> Result<Self> {
        let conn = block(timeout, AccessibilityConnection::new())
            .ok_or_else(|| err("connect timeout"))?
            .map_err(err)?;
        block(timeout, async {
            conn.register_event::<ObjectEvents>().await?;
            conn.register_event::<FocusEvents>().await?;
            Ok::<(), atspi::AtspiError>(())
        })
        .ok_or_else(|| err("register timeout"))?
        .map_err(err)?;
        let (tx, rx) = mpsc::channel();
        let ev_conn = conn.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("lupa-a11y-events".to_owned())
            .spawn(move || {
                future::block_on(async move {
                    let mut stream = Box::pin(ev_conn.event_stream());
                    while !thread_stop.load(Ordering::Relaxed) {
                        let Some(item) = stream.next().await else {
                            break;
                        };
                        let Ok(event) = item else {
                            continue;
                        };
                        if let Some(event) = condense_event(event)
                            && tx.send(event).is_err()
                        {
                            break;
                        }
                    }
                });
            })?;
        Ok(Self {
            conn,
            timeout,
            events: rx,
            stop,
            thread: Some(thread),
        })
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn snapshot(&self, query: &WindowQuery) -> Result<A11ySnapshot> {
        future::block_on(self.snapshot_async(query))
    }

    pub fn walk(&self, query: &WindowQuery) -> Result<Vec<A11yNode>> {
        Ok(self.snapshot(query)?.nodes)
    }

    pub fn next_event(&self, timeout: Duration) -> Option<A11yEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    pub fn wait_update(
        &self,
        query: &WindowQuery,
        current: &mut A11ySnapshot,
        timeout: Duration,
    ) -> Result<Option<A11yEvent>> {
        let start = std::time::Instant::now();
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(None);
            }
            let Some(event) = self.next_event(remaining) else {
                return Ok(None);
            };
            if let Some(app) = &current.app
                && app.bus != event.target.bus
            {
                continue;
            }
            let mut refresh = current.apply_event(&event).is_some();
            if !refresh {
                let deadline = Instant::now() + Duration::from_millis(10);
                loop {
                    for pending in self.events.try_iter().take(4096) {
                        if let Some(app) = &current.app
                            && app.bus != pending.target.bus
                        {
                            continue;
                        }
                        refresh |= current.apply_event(&pending).is_some();
                    }
                    if refresh {
                        break;
                    }
                    let now = Instant::now();
                    if now >= deadline || start.elapsed() >= timeout {
                        break;
                    }
                    let wait = (deadline - now).min(timeout.saturating_sub(start.elapsed()));
                    let Ok(pending) = self.events.recv_timeout(wait) else {
                        break;
                    };
                    if let Some(app) = &current.app
                        && app.bus != pending.target.bus
                    {
                        continue;
                    }
                    refresh |= current.apply_event(&pending).is_some();
                }
            }
            if refresh {
                *current = self.snapshot(query)?;
            }
            return Ok(Some(event));
        }
    }

    pub fn update(
        &self,
        query: &WindowQuery,
        current: &mut A11ySnapshot,
        timeout: Duration,
    ) -> Result<Option<A11yEvent>> {
        self.wait_update(query, current, timeout)
    }

    pub fn activate(&self, target: &A11yTarget) -> Result<String> {
        future::block_on(self.activate_async(target))
    }

    pub fn set_text(&self, target: &A11yTarget, text: &str) -> Result<bool> {
        future::block_on(self.set_text_async(target, text))
    }

    async fn snapshot_async(&self, query: &WindowQuery) -> Result<A11ySnapshot> {
        let Some((app, frame)) = self.find_frame(query).await? else {
            return Ok(A11ySnapshot::empty(query.window));
        };
        let nodes = self.walk_tree(&frame).await?;
        Ok(A11ySnapshot::from_nodes(
            query.window,
            Some(app),
            nodes,
            query.size,
            query.origin,
        ))
    }

    async fn find_frame(&self, query: &WindowQuery) -> Result<Option<(A11yTarget, A11yTarget)>> {
        let timeout = self.timeout;
        let conn = self.conn.connection();
        let Some(root) = timed(timeout, self.conn.root_accessible_on_registry()).await else {
            return Ok(None);
        };
        let Ok(root) = root else {
            return Ok(None);
        };
        let Some(Ok(apps)) = timed(timeout, root.get_children()).await else {
            return Ok(None);
        };
        let Some(Ok(dbus)) = timed(timeout, zbus::fdo::DBusProxy::new(conn)).await else {
            return Ok(None);
        };
        for app in apps {
            let Some(app_target) = A11yTarget::from_ref(&app) else {
                continue;
            };
            let Ok(bus) = BusName::try_from(app_target.bus.as_str()) else {
                continue;
            };
            let Some(pid) = rpc(timeout, async {
                dbus.get_connection_unix_process_id(bus)
                    .await
                    .map_err(zbus::Error::from)
            })
            .await
            else {
                continue;
            };
            if pid != query.pid {
                continue;
            }
            let Some(app_proxy) = build_accessible(conn, &app_target, timeout).await else {
                continue;
            };
            let Some(Ok(children)) = timed(timeout, app_proxy.get_children()).await else {
                continue;
            };
            let frames: Vec<A11yTarget> =
                children.iter().filter_map(A11yTarget::from_ref).collect();
            let mut best: Option<(u8, A11yTarget)> = None;
            for frame in &frames {
                let Some(proxy) = build_accessible(conn, frame, timeout).await else {
                    continue;
                };
                let Some(name) = rpc(timeout, proxy.name()).await else {
                    continue;
                };
                let score = title_score(&query.title, &name);
                if score > 0 && best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((score, frame.clone()));
                }
            }
            if let Some((_, frame)) = best {
                return Ok(Some((app_target, frame)));
            }
            if frames.len() == 1 {
                return Ok(Some((app_target, frames[0].clone())));
            }
            if frames.is_empty() {
                return Ok(None);
            }
            return Ok(None);
        }
        Ok(None)
    }

    async fn walk_tree(&self, root: &A11yTarget) -> Result<Vec<A11yNode>> {
        let timeout = self.timeout;
        let conn = self.conn.connection();
        let mut nodes = Vec::new();
        let mut stack = vec![(root.clone(), None::<A11yTarget>, 0usize)];
        let mut visited: HashSet<(String, String)> = HashSet::new();
        let mut count = 0usize;
        while let Some((target, parent, depth)) = stack.pop() {
            if count >= MAX_NODES || depth > MAX_DEPTH {
                break;
            }
            if !visited.insert((target.bus.clone(), target.path.clone())) {
                continue;
            }
            count += 1;
            let Some(proxy) = build_accessible(conn, &target, timeout).await else {
                continue;
            };
            let component = build_component(conn, &target, timeout).await;
            let (role, (states, (interfaces, (name, (description, (children, extents)))))) =
                future::zip(
                    rpc(timeout, proxy.get_role()),
                    future::zip(
                        rpc(timeout, proxy.get_state()),
                        future::zip(
                            rpc(timeout, proxy.get_interfaces()),
                            future::zip(
                                rpc(timeout, proxy.name()),
                                future::zip(
                                    rpc(timeout, proxy.description()),
                                    future::zip(rpc(timeout, proxy.get_children()), async {
                                        match &component {
                                            Some(component) => {
                                                rpc(
                                                    timeout,
                                                    component.get_extents(CoordType::Window),
                                                )
                                                .await
                                            }
                                            None => None,
                                        }
                                    }),
                                ),
                            ),
                        ),
                    ),
                )
                .await;
            let Some(role) = role else {
                continue;
            };
            let role = role.name().to_owned();
            let state_set = states.unwrap_or_else(StateSet::empty);
            let interface_set = interfaces.unwrap_or_else(InterfaceSet::empty);
            let name = name.unwrap_or_default();
            let description = description.unwrap_or_default();
            let children = children.unwrap_or_default();
            let states: Vec<String> = state_set
                .iter()
                .map(|state| state.to_static_str().to_owned())
                .collect();
            let interfaces: Vec<String> = interface_set
                .iter()
                .map(|interface| format!("{interface:?}"))
                .collect();
            let hidden = state_set.contains(State::Defunct)
                || (!state_set.contains(State::Showing) && !state_set.contains(State::Visible));
            if hidden {
                continue;
            }
            let visible = state_set.contains(State::Showing) && state_set.contains(State::Visible);
            let is_interactive = interactive(&role, &states, &interfaces);
            let rect = extents.map_or(Rect::new(0, 0, 0, 0), |(x, y, w, h)| Rect::new(x, y, w, h));
            let text = if is_interactive
                && (interface_set.contains(Interface::Text)
                    || interface_set.contains(Interface::EditableText))
            {
                match build_text(conn, &target, timeout).await {
                    Some(text_proxy) => rpc(timeout, text_proxy.get_text(0, 4096))
                        .await
                        .filter(|text| !text.is_empty()),
                    None => None,
                }
            } else {
                None
            };
            if visible && is_interactive {
                nodes.push(A11yNode {
                    target: target.clone(),
                    parent: parent.clone(),
                    kind: node_kind(&role, &states, &interfaces),
                    role,
                    name,
                    description,
                    states,
                    interfaces,
                    rect,
                    text,
                });
            }
            if depth < MAX_DEPTH {
                for child in children.iter().rev() {
                    if let Some(child_target) = A11yTarget::from_ref(child) {
                        stack.push((child_target, Some(target.clone()), depth + 1));
                    }
                }
            }
        }
        Ok(nodes)
    }

    async fn activate_async(&self, target: &A11yTarget) -> Result<String> {
        let timeout = self.timeout;
        let conn = self.conn.connection();
        let proxy = build_action(conn, target, timeout)
            .await
            .ok_or_else(|| err("action proxy timeout"))?;
        let actions = rpc(timeout, proxy.get_actions())
            .await
            .ok_or_else(|| err("get_actions failed or timed out"))?;
        let chosen = ["click", "press", "activate"]
            .iter()
            .find_map(|wanted| {
                actions
                    .iter()
                    .position(|action| action.name.eq_ignore_ascii_case(wanted))
                    .map(|index| (index, action_name(wanted, actions[index].name.as_str())))
            })
            .or_else(|| {
                let first = actions.first()?;
                (actions.len() == 1 || first.name.is_empty())
                    .then(|| (0, action_name("click", first.name.as_str())))
            })
            .ok_or_else(|| {
                let names: Vec<&str> = actions.iter().map(|a| a.name.as_str()).collect();
                err(format!("no click/press/activate action: {names:?}"))
            })?;
        let executed = rpc(timeout, proxy.do_action(chosen.0 as i32))
            .await
            .ok_or_else(|| err("do_action failed or timed out"))?;
        if executed {
            Ok(chosen.1)
        } else {
            Err(err("do_action returned false"))
        }
    }

    async fn set_text_async(&self, target: &A11yTarget, text: &str) -> Result<bool> {
        let timeout = self.timeout;
        let conn = self.conn.connection();
        let proxy = build_editable(conn, target, timeout)
            .await
            .ok_or_else(|| err("editable proxy timeout"))?;
        rpc(timeout, proxy.set_text_contents(text))
            .await
            .ok_or_else(|| err("set_text_contents failed or timed out"))
    }
}

impl Drop for A11yReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let conn = self.conn.connection().clone();
        future::block_on(future::or(
            async {
                let _ = conn.close().await;
            },
            async {
                Timer::after(Duration::from_millis(50)).await;
            },
        ));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn action_name(wanted: &str, actual: &str) -> String {
    if actual.is_empty() {
        wanted.to_owned()
    } else {
        actual.to_owned()
    }
}

fn title_score(query: &str, candidate: &str) -> u8 {
    if query.is_empty() {
        return 1;
    }
    if query == candidate {
        return 3;
    }
    if query.eq_ignore_ascii_case(candidate) {
        return 2;
    }
    if !candidate.is_empty() && (candidate.contains(query) || query.contains(candidate)) {
        return 1;
    }
    0
}

fn err(error: impl fmt::Display) -> EyesError {
    EyesError::A11y(error.to_string())
}

async fn timed<F: Future>(timeout: Duration, future: F) -> Option<F::Output> {
    future::or(async { Some(future.await) }, async {
        Timer::after(timeout).await;
        None
    })
    .await
}

fn block<F: Future>(timeout: Duration, future: F) -> Option<F::Output> {
    future::block_on(timed(timeout, future))
}

async fn rpc<T>(timeout: Duration, future: impl Future<Output = zbus::Result<T>>) -> Option<T> {
    timed(timeout, future)
        .await
        .and_then(std::result::Result::ok)
}

async fn build_accessible<'a>(
    conn: &'a Connection,
    target: &A11yTarget,
    timeout: Duration,
) -> Option<AccessibleProxy<'a>> {
    let proxy = timed(timeout, async {
        AccessibleProxy::builder(conn)
            .destination(BusName::try_from(target.bus.clone())?)?
            .path(target.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await
    })
    .await?
    .ok()?;
    Some(proxy)
}

async fn build_component<'a>(
    conn: &'a Connection,
    target: &A11yTarget,
    timeout: Duration,
) -> Option<ComponentProxy<'a>> {
    let proxy = timed(timeout, async {
        ComponentProxy::builder(conn)
            .destination(BusName::try_from(target.bus.clone())?)?
            .path(target.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await
    })
    .await?
    .ok()?;
    Some(proxy)
}

async fn build_text<'a>(
    conn: &'a Connection,
    target: &A11yTarget,
    timeout: Duration,
) -> Option<TextProxy<'a>> {
    let proxy = timed(timeout, async {
        TextProxy::builder(conn)
            .destination(BusName::try_from(target.bus.clone())?)?
            .path(target.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await
    })
    .await?
    .ok()?;
    Some(proxy)
}

async fn build_action<'a>(
    conn: &'a Connection,
    target: &A11yTarget,
    timeout: Duration,
) -> Option<ActionProxy<'a>> {
    let proxy = timed(timeout, async {
        ActionProxy::builder(conn)
            .destination(BusName::try_from(target.bus.clone())?)?
            .path(target.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await
    })
    .await?
    .ok()?;
    Some(proxy)
}

async fn build_editable<'a>(
    conn: &'a Connection,
    target: &A11yTarget,
    timeout: Duration,
) -> Option<EditableTextProxy<'a>> {
    let proxy = timed(timeout, async {
        EditableTextProxy::builder(conn)
            .destination(BusName::try_from(target.bus.clone())?)?
            .path(target.path.clone())?
            .cache_properties(CacheProperties::No)
            .build()
            .await
    })
    .await?
    .ok()?;
    Some(proxy)
}

fn condense_event(event: Event) -> Option<A11yEvent> {
    match event {
        Event::Object(ObjectEvents::PropertyChange(event)) => {
            let atspi::events::object::Property::Name(name) = event.value else {
                return None;
            };
            Some(A11yEvent {
                target: A11yTarget::from_ref(&event.item)?,
                kind: A11yEventKind::NameChanged(name),
            })
        }
        Event::Object(ObjectEvents::ChildrenChanged(event)) => {
            let target = A11yTarget::from_ref(&event.item)?;
            let operation = match event.operation {
                atspi::Operation::Insert => "insert",
                atspi::Operation::Delete => "delete",
            }
            .to_owned();
            Some(A11yEvent {
                target,
                kind: A11yEventKind::ChildrenChanged {
                    operation,
                    index: event.index_in_parent,
                    child: A11yTarget::from_ref(&event.child),
                },
            })
        }
        Event::Object(ObjectEvents::StateChanged(event)) => Some(A11yEvent {
            target: A11yTarget::from_ref(&event.item)?,
            kind: A11yEventKind::StateChanged {
                state: event.state.to_static_str().to_owned(),
                enabled: event.enabled,
            },
        }),
        Event::Object(ObjectEvents::BoundsChanged(event)) => Some(A11yEvent {
            target: A11yTarget::from_ref(&event.item)?,
            kind: A11yEventKind::BoundsChanged,
        }),
        Event::Focus(FocusEvents::Focus(event)) => Some(A11yEvent {
            target: A11yTarget::from_ref(&event.item)?,
            kind: A11yEventKind::Focus,
        }),
        _ => None,
    }
}
