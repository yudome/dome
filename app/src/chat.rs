use dome_core::{Choice, End, Event, Front, Login, Offer, Plan, State, Talk};
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn { session: String, id: u64, pub text: String, pub said: Vec<String>, cut: bool, pub end: Option<End> }

#[derive(Clone, Debug, PartialEq)]
pub struct Question { pub id: u64, pub q: String, pub choices: Vec<String>, pub fill: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood { Idle, Listening, Thinking, Working, Blocked, Error, Done, Controlling }

#[derive(Default)]
pub struct Chat {
    session: String, pub turns: Vec<Turn>, pub queue: VecDeque<String>, sent: bool, pub question: Option<Question>, pub answered: Vec<(usize, String)>,
    state: Option<State>, status: String, pub model: Offer, pub models: Vec<Offer>, pub logins: Vec<Login>, pub chats: Option<Vec<Talk>>, pub loaded: bool, pub plan: Option<Plan>, pub tokens: u64, pub error: String, pub cheer: bool, pub bad: bool, pub lost: bool,
}

impl Turn {
    fn say(&mut self, text: &str) {
        match self.said.last_mut() { Some(s) if !self.cut => s.push_str(text), _ => self.said.push(text.into()) }
        self.cut = false;
    }

    fn finish(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.said.iter().any(|s| s.trim() == text) { return }
        match self.said.last_mut() { Some(s) if text.starts_with(s.trim()) => *s = text.into(), _ => self.said.push(text.into()) }
    }

    pub fn ending(&self) -> Option<&'static str> {
        match self.end? {
            End::Completed => None,
            End::Cancelled => Some("Stopped"),
            End::Refused => Some("Not done"),
            End::Partial => Some("Not finished"),
            End::TimedOut => Some("No answer in time"),
            End::Failed => Some("Something went wrong"),
        }
    }
}

impl Turn { pub fn failed(&self) -> bool { matches!(self.end, Some(End::Failed | End::TimedOut)) } }

impl Chat {
    pub fn empty(&self) -> bool { self.turns.is_empty() && self.queue.is_empty() && self.question.is_none() }

    pub fn busy(&self) -> bool { self.sent || self.turns.iter().any(|t| t.end.is_none()) }

    pub fn mood(&self) -> Mood {
        if self.lost { Mood::Error }
        else if self.question.is_some() { Mood::Blocked }
        else if self.busy() { if matches!(self.state, Some(State::Acting | State::Looking)) { Mood::Working } else { Mood::Thinking } }
        else if self.bad { Mood::Error }
        else if self.cheer { Mood::Done }
        else { Mood::Idle }
    }

    pub fn doing(&self) -> &str { if self.status.is_empty() { "Thinking" } else { &self.status } }

    pub fn next(&mut self) -> Option<String> {
        if self.lost || self.busy() || self.question.is_some() { return None }
        let text = self.queue.front()?.clone();
        (self.sent, self.cheer, self.bad, self.state) = (true, false, false, None);
        self.error.clear();
        Some(text)
    }

    pub fn stop(&mut self) { if self.sent { self.queue.truncate(1) } else { self.queue.clear() } }

    pub fn clear(&mut self) {
        let old = std::mem::take(self);
        *self = Chat { model: old.model, models: old.models, logins: old.logins, loaded: old.loaded, plan: old.plan, tokens: old.tokens, lost: old.lost, session: old.session, ..Default::default() };
    }

    pub fn hide(&mut self) { self.turns.retain(|t| t.end.is_none()); self.answered.clear() }

    pub fn older(&self, back: Option<usize>, up: bool) -> Option<(usize, String)> {
        let said: Vec<&str> = self.turns.iter().map(|t| t.text.as_str()).filter(|t| !t.is_empty()).collect();
        let i = match (back, up) { (None, true) => said.len().checked_sub(1)?, (Some(i), true) => i.saturating_sub(1), (Some(i), false) => i + 1, (None, false) => return None };
        said.get(i).map(|t| (i, t.to_string()))
    }

    pub fn drop_line(&mut self) -> Option<String> {
        self.lost = true;
        self.question = None;
        self.status.clear();
        if std::mem::take(&mut self.sent) { self.queue.pop_front() } else { None }
    }

    fn halt(&mut self, end: End) {
        self.status.clear();
        for t in self.turns.iter_mut().filter(|t| t.end.is_none()) { t.end = Some(end) }
    }

    pub fn answer(&mut self, said: Option<String>) -> Option<serde_json::Value> {
        let q = self.question.as_ref()?;
        Some(serde_json::json!({"confirm": {"id": q.id, "yes": said.is_some(), "text": said.unwrap_or_default()}}))
    }

    pub fn apply(&mut self, e: Event) {
        match e {
            Event::Session { session, turns } => {
                self.lost = false;
                self.question = None;
                if self.session == session || self.session.is_empty() { self.turns.clear(); self.answered.clear() }
                for t in turns.into_iter().filter(|t| t.from != Front::Job || !t.reply.trim().is_empty()) {
                    self.turns.push(Turn { session: session.clone(), id: t.id, text: t.text, end: t.end, said: if t.reply.trim().is_empty() { vec![] } else { vec![t.reply] }, cut: false });
                }
                if self.session != session { self.halt(End::Cancelled) }
                self.session = session;
            }
            Event::Ask { id, text, .. } => {
                if self.sent && self.queue.front() == Some(&text) { self.queue.pop_front(); self.sent = false }
                (self.cheer, self.bad, self.state) = (false, false, None);
                self.status.clear();
                self.error.clear();
                self.turns.push(Turn { session: self.session.clone(), id, text, ..Default::default() });
            }
            Event::Reply { text, done, .. } => if let Some(t) = self.turns.iter_mut().find(|t| t.end.is_none()) { if done { t.finish(&text); t.cut = true } else { t.say(&text) } },
            Event::Status { text } | Event::Show { text, .. } => if text != "say" { self.status = text },
            Event::End { id, end, text } => {
                let session = &self.session;
                if let Some(t) = self.turns.iter_mut().find(|t| t.session == *session && t.id == id) {
                    if end != End::Cancelled { t.finish(&text) }
                    t.end = Some(end);
                    self.bad = t.failed();
                    self.cheer = end == End::Completed;
                }
                self.status.clear();
            }
            Event::Confirm { id, q, choices, fill, .. } => self.question = Some(Question { id, q, fill, choices: choices.into_iter().map(|c: Choice| c.label).collect() }),
            Event::Answered { id, yes, text } => if let Some(q) = self.question.take_if(|q| q.id == id) {
                let said = if !yes { "You said no".into() } else if text.is_empty() { "You said yes".into() } else { format!("You said: {text}") };
                self.answered.push((self.turns.len(), format!("{}\n{said}", q.q)));
            },
            Event::Models { now, loaded, plan } => (self.model, self.loaded, self.plan) = (now, loaded, Some(plan)),
            Event::Offers { list } => self.models = list,
            Event::Logins { list } => self.logins = list,
            Event::Chats { list } => self.chats = Some(list),
            Event::Usage { today, .. } => self.tokens = today.total(),
            Event::State { s: State::Closed } => {
                if self.sent || self.turns.iter().any(|t| t.end.is_none()) { self.error = "Lupa stopped before the end. Ask again.".into() }
                self.halt(End::Failed);
                self.question = None;
                if std::mem::take(&mut self.sent) { self.queue.pop_front(); }
            }
            Event::State { s } => { self.state = Some(s); if s == State::Acting && let Some(t) = self.turns.iter_mut().find(|t| t.end.is_none()) { t.cut = true } }
            Event::Error { text } => { if std::mem::take(&mut self.sent) { self.queue.pop_front(); } self.chats.get_or_insert_default(); self.error = text }
            Event::Open { .. } | Event::Job { .. } | Event::Window { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hear(c: &mut Chat, v: serde_json::Value) { c.apply(serde_json::from_value(v).unwrap()) }
    fn ready() -> Chat { let mut c = Chat::default(); hear(&mut c, json!({"ev": "session", "session": "s1", "turns": []})); c }
    fn ask(c: &mut Chat, text: &str) -> Option<String> { c.queue.push_back(text.into()); c.next() }

    #[test]
    fn a_good_request_is_silent_and_the_next_one_waits_its_turn() {
        let mut c = ready();
        assert!(c.empty());
        assert_eq!(ask(&mut c, "a").as_deref(), Some("a"));
        assert_eq!((c.mood(), ask(&mut c, "b")), (Mood::Thinking, None));
        hear(&mut c, json!({"ev": "ask", "id": 1, "from": "shell", "text": "a"}));
        hear(&mut c, json!({"ev": "state", "s": "acting"}));
        hear(&mut c, json!({"ev": "status", "text": "Moving files"}));
        assert_eq!((c.mood(), c.doing()), (Mood::Working, "Moving files"));
        assert_eq!(c.next(), None);
        hear(&mut c, json!({"ev": "end", "id": 1, "end": "completed", "text": ""}));
        assert_eq!(c.mood(), Mood::Done);
        assert!(c.turns[0].said.is_empty() && c.turns[0].ending().is_none());
        assert_eq!(c.next().as_deref(), Some("b"));
        assert_eq!(c.mood(), Mood::Thinking);
    }

    #[test]
    fn an_answer_is_shown_once() {
        let mut c = ready();
        ask(&mut c, "a");
        hear(&mut c, json!({"ev": "ask", "id": 1, "from": "shell", "text": "a"}));
        for part in ["It is ", "nine"] { hear(&mut c, json!({"ev": "reply", "text": part, "done": false})) }
        hear(&mut c, json!({"ev": "reply", "text": "It is nine.", "done": true}));
        hear(&mut c, json!({"ev": "end", "id": 1, "end": "completed", "text": "It is nine."}));
        assert_eq!(c.turns[0].said, ["It is nine."]);
    }

    #[test]
    fn a_question_holds_everything_until_it_is_answered() {
        let mut c = ready();
        hear(&mut c, json!({"ev": "confirm", "id": 4, "q": "Delete it?", "from": "shell"}));
        assert_eq!((c.mood(), ask(&mut c, "b")), (Mood::Blocked, None));
        assert_eq!(c.answer(None).unwrap(), json!({"confirm": {"id": 4, "yes": false, "text": ""}}));
        hear(&mut c, json!({"ev": "answered", "id": 4, "yes": false}));
        assert_eq!(c.answered[0].1, "Delete it?\nYou said no");
        assert_eq!(c.next().as_deref(), Some("b"));
    }

    #[test]
    fn nothing_hangs_when_lupa_closes() {
        let mut c = ready();
        hear(&mut c, json!({"ev": "state", "s": "closed"}));
        assert!(c.error.is_empty() && c.mood() == Mood::Idle, "closing when idle is not news");
        ask(&mut c, "a");
        hear(&mut c, json!({"ev": "session", "session": "s2", "turns": []}));
        hear(&mut c, json!({"ev": "ask", "id": 1, "from": "shell", "text": "a"}));
        assert!(c.busy());
        hear(&mut c, json!({"ev": "state", "s": "closed"}));
        assert!(!c.busy() && !c.error.is_empty());
    }

    #[test]
    fn a_request_is_never_sent_twice_when_the_line_drops() {
        let mut c = ready();
        ask(&mut c, "delete a");
        c.queue.push_back("b".into());
        assert_eq!(c.drop_line().as_deref(), Some("delete a"), "it goes back to the user, not to Lupa");
        assert_eq!((c.mood(), c.next()), (Mood::Error, None));
        hear(&mut c, json!({"ev": "session", "session": "s1", "turns": [{"id": 1, "from": "shell", "text": "delete a", "reply": "", "end": "completed"}]}));
        assert_eq!(c.turns.len(), 1);
        assert_eq!(c.next().as_deref(), Some("b"));
    }
}
