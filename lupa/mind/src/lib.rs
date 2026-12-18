use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub mod daemon;
pub mod dsl;
mod grammar;
pub mod grounding;
mod http;
pub mod llama;
pub mod opencode;
pub mod prompt;

pub use daemon::{Catalog as DaemonCatalog, Safety as DaemonSafety};
pub use dsl::{Action, ParseError, ScrollDirection, action_grammar, action_grammar_with_catalog};
pub use grammar::validate_grammar;
pub use llama::{
    LlamaServerBackend, LocalServer, LocalServerOptions, default_llama_server_binary,
    default_model_path,
};
pub use opencode::{Client, Events, OpencodeBackend, SessionSpec, ensure_free_model};
pub use prompt::{
    ElementMark, Scene, build_request, build_request_with_window,
    build_request_with_window_and_daemon, build_user_message, build_user_message_with_window,
    system_prompt, system_prompt_with_catalog,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grammar(pub String);

impl Grammar {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub mime: String,
    pub data: Vec<u8>,
}

impl Image {
    pub fn png(data: Vec<u8>) -> Self {
        Self {
            mime: "image/png".to_owned(),
            data,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub system: String,
    pub messages: Vec<Message>,
    pub image: Option<Image>,
    pub grammar: Option<Grammar>,
    pub max_tokens: Option<u32>,
    pub stop: Vec<String>,
    pub cancel: CancelToken,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            system: String::new(),
            messages: Vec::new(),
            image: None,
            grammar: None,
            max_tokens: None,
            stop: Vec::new(),
            cancel: CancelToken::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    PaidModelRejected(String),
    Cancelled,
    Timeout,
    Http(String),
    Status(u16, String),
    Json(String),
    Protocol(String),
    Backend(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PaidModelRejected(model) => write!(f, "paid model rejected: {model}"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Timeout => f.write_str("timed out"),
            Self::Http(message) => write!(f, "http error: {message}"),
            Self::Status(code, body) => write!(f, "http status {code}: {body}"),
            Self::Json(message) => write!(f, "json error: {message}"),
            Self::Protocol(message) => write!(f, "protocol error: {message}"),
            Self::Backend(message) => write!(f, "backend error: {message}"),
        }
    }
}

impl std::error::Error for Error {}

pub trait Backend {
    fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, Error>;

    fn accepts_images(&self) -> bool {
        false
    }

    fn end_session(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend;

    impl Backend for FakeBackend {
        fn complete(&self, req: &Request, sink: &mut dyn FnMut(Token)) -> Result<Usage, Error> {
            if req.cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            for chunk in ["click", " ", "#1"] {
                if req.cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                sink(Token(chunk.to_owned()));
            }
            Ok(Usage { input_tokens: 12, output_tokens: 3, cached_tokens: 0 })
        }
    }

    fn scene() -> Scene {
        Scene {
            screen_text: "Menu\nFile Edit".to_owned(),
            elements: vec![ElementMark { id: 1, text: "Save".to_owned() }],
        }
    }

    #[test]
    fn fake_backend_streams_tokens_and_usage() {
        let backend: &dyn Backend = &FakeBackend;
        let req = build_request(&scene(), "Save the file");
        let mut out = String::new();
        let usage = backend.complete(&req, &mut |Token(text)| out.push_str(&text)).unwrap();
        assert_eq!(out, "click #1");
        assert_eq!(usage, Usage { input_tokens: 12, output_tokens: 3, cached_tokens: 0 });
        assert_eq!(Action::parse(&out), Ok(Action::Click { element: 1 }));
    }

    #[test]
    fn cancellation_stops_fake_stream() {
        let backend: &dyn Backend = &FakeBackend;
        let req = build_request(&scene(), "Save the file");
        req.cancel.cancel();
        let mut calls = 0;
        let result = backend.complete(&req, &mut |_| calls += 1);
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(calls, 0);

        let req = build_request(&scene(), "Save the file");
        let token = req.cancel.clone();
        let mut calls = 0;
        let result = backend.complete(&req, &mut |_| {
            calls += 1;
            token.cancel();
        });
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(calls, 1);
    }

    #[test]
    fn error_display_is_human_readable() {
        assert_eq!(Error::PaidModelRejected("opencode/gpt-5.4".to_owned()).to_string(), "paid model rejected: opencode/gpt-5.4");
        assert_eq!(Error::Cancelled.to_string(), "cancelled");
        assert_eq!(Error::Timeout.to_string(), "timed out");
    }
}
