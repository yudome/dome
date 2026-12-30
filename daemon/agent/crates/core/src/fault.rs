use crate::Usage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Key, Limit, Outage, Offline, TooLong, Rejected, TimedOut, BadReply, LocalOnly, Unready }

#[derive(Clone, Debug)]
pub struct Fault { pub kind: Kind, pub detail: String, pub usage: Usage }

impl Fault {
    pub fn new(kind: Kind, detail: impl Into<String>) -> Self { Fault { kind, detail: detail.into(), usage: Usage::default() } }
    pub fn of(e: &anyhow::Error) -> Option<&Fault> { e.downcast_ref() }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self.kind {
            Kind::Key => "The model provider did not accept the key",
            Kind::Limit => "The model provider is limiting requests",
            Kind::Outage => "The model provider is having trouble",
            Kind::Offline => "The model could not be reached",
            Kind::TooLong => "This conversation is too long for the model",
            Kind::Rejected => "The model provider rejected the request",
            Kind::TimedOut => "The model stopped answering",
            Kind::BadReply => "The model gave an unusable answer",
            Kind::LocalOnly => "This has to stay on this computer and no local model is ready",
            Kind::Unready => "The local model did not start",
        };
        if self.detail.is_empty() { write!(f, "{what}.") } else { write!(f, "{what}: {}", self.detail) }
    }
}

impl std::error::Error for Fault {}
