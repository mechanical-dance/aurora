//! YouTube Music client.
//!
//! Scaffolding is intentionally not yet wired into the app; Wave 1/2 workers
//! fill in this module. Dead-code allows are removed as functions get used.
#![allow(dead_code)]
//!
//! Parsers are ported from ytmusicapi (https://github.com/sigma67/ytmusicapi),
//! release 1.12.4 (commit 86fcd17ee3ff0d19bc807558d4e1a637df395143), MIT licensed.
//! The upstream MIT notice ships with the parsers; see `NOTICE` for the
//! attribution (`tests/ytm/` fixtures are not published).
//!
//! Design:
//! - Raw responses are first-class: every endpoint returns the parsed result
//!   and the raw JSON (`Response<T>`).
//! - Typed structs only at the output boundary; parsers walk `serde_json::Value`
//!   and return `Option` everywhere; malformed items are skipped and logged.

pub mod nav;
pub mod parse;

pub mod client;
pub mod continuation;
pub mod auth;
pub mod endpoints;
pub mod radio;

/// Parsed result + raw JSON, kept side by side.
#[derive(Debug, Clone)]
pub struct Response<T> {
    pub parsed: T,
    pub raw: serde_json::Value,
}

impl<T> Response<T> {
    pub fn new(parsed: T, raw: serde_json::Value) -> Self {
        Self { parsed, raw }
    }
}

/// Error type for all ytm operations.
#[derive(Debug)]
pub enum YtmError {
    Transport(String),
    Http { status: u16, body: String },
    Parse(String),
    Auth(String),
}

impl std::fmt::Display for YtmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            YtmError::Transport(m) => write!(f, "transport error: {m}"),
            YtmError::Http { status, body } => write!(f, "http {status}: {body}"),
            YtmError::Parse(m) => write!(f, "parse error: {m}"),
            YtmError::Auth(m) => write!(f, "auth error: {m}"),
        }
    }
}

impl std::error::Error for YtmError {}

pub type Result<T> = std::result::Result<T, YtmError>;
