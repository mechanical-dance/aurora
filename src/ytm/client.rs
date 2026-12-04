//! HTTP client — port of ytmusicapi helpers/context/headers + rate limiting
//! and backoff. No auth, no oauth; the production transport uses `ureq`.
//!
//! Tests inject `FakeTransport`; production builds `UreqTransport`.

use serde_json::Value;

use crate::ytm::YtmError;

/// A transport that can perform one browse POST and return parsed JSON.
pub trait Transport: Send + Sync {
    fn post(&self, endpoint: &str, body: &Value) -> Result<Value, YtmError>;
}

/// Production transport — ureq-based.
pub struct UreqTransport {
    agent: ureq::Agent,
    base: String,
}

impl UreqTransport {
    pub fn new() -> Self {
        todo!()
    }

    pub fn with_agent(agent: ureq::Agent, base: String) -> Self {
        Self { agent, base }
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }
}

impl Transport for UreqTransport {
    fn post(&self, endpoint: &str, body: &Value) -> Result<Value, YtmError> {
        todo!()
    }
}

/// Client-side headers and the WEB_REMIX context (reference helpers.py).
pub fn initialize_headers() -> Vec<(&'static str, String)> {
    todo!()
}

/// WEB_REMIX context used by the reference client.
pub fn initialize_context(client_version: &str) -> Value {
    todo!()
}

/// Rate limiting + backoff in front of a transport.
pub struct YtmClient {
    transport: Box<dyn Transport>,
    min_interval_ms: u64,
    max_attempts: u32,
}

impl YtmClient {
    /// Production client (real `ureq` transport).
    pub fn new() -> Self {
        Self {
            transport: Box::new(UreqTransport::new()),
            min_interval_ms: 250,
            max_attempts: 4,
        }
    }

    /// Test client — inject a fake transport.
    pub fn with_transport(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            min_interval_ms: 0,
            max_attempts: 4,
        }
    }

    /// Send a POST to `<base>/youtubei/v1/<endpoint>` with the context added
    /// by the caller; returns parsed JSON. Retries with exponential backoff
    /// on 429 / 5xx (`YtmError::Transport` otherwise).
    pub fn post(&self, endpoint: &str, body: &Value) -> Result<Value, YtmError> {
        todo!()
    }
}

impl Default for YtmClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    struct Recorder {
        log: std::sync::Arc<Mutex<Vec<(String, Value)>>>,
        response: Value,
        fail_first: Mutex<usize>,
    }

    impl Transport for Recorder {
        fn post(&self, endpoint: &str, body: &Value) -> Result<Value, YtmError> {
            self.log.lock().unwrap().push((endpoint.to_string(), body.clone()));
            let mut fails = self.fail_first.lock().unwrap();
            if *fails > 0 {
                *fails -= 1;
                return Err(YtmError::Transport("429 Too Many Requests".to_string()));
            }
            Ok(self.response.clone())
        }
    }

    #[test]
    fn headers_and_context_match_reference() {
        let headers = initialize_headers();
        let names: Vec<&str> = headers.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"user-agent"));
        assert!(names.contains(&"origin"));
        assert!(names.contains(&"content-type"));

        let ctx = initialize_context("1.20260101.01.00");
        let client = &ctx["context"]["client"];
        assert_eq!(client["clientName"], "WEB_REMIX");
        assert_eq!(client["clientVersion"], "1.20260101.01.00");
    }

    #[test]
    fn client_records_endpoint_and_body() {
        let log: std::sync::Arc<Mutex<Vec<(String, Value)>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let client = YtmClient::with_transport(Box::new(Recorder {
            log: log.clone(),
            response: json!({"contents": [{"ok": true}]}),
            fail_first: Mutex::new(0),
        }));
        let body = json!({"query": "Wonderwall", "context": {"client": {"clientName": "WEB_REMIX"}}});
        let out = client.post("search", &body).unwrap();
        assert_eq!(out["contents"][0]["ok"], true);
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "search");
        assert_eq!(calls[0].1["query"], "Wonderwall");
    }

    #[test]
    fn client_retries_429_then_gives_up_after_max_attempts() {
        let log: std::sync::Arc<Mutex<Vec<(String, Value)>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let client = YtmClient::with_transport(Box::new(Recorder {
            log: log.clone(),
            response: json!({"ok": true}),
            fail_first: Mutex::new(100),
        }));
        let res = client.post("search", &json!({"query": "x"}));
        assert!(res.is_err());
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 4, "should retry exactly max_attempts times");
    }

    #[test]
    fn client_recovers_when_a_retry_succeeds() {
        let log: std::sync::Arc<Mutex<Vec<(String, Value)>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let client = YtmClient::with_transport(Box::new(Recorder {
            log: log.clone(),
            response: json!({"ok": true}),
            fail_first: Mutex::new(2),
        }));
        let out = client.post("search", &json!({"query": "x"})).unwrap();
        assert_eq!(out["ok"], true);
        assert_eq!(log.lock().unwrap().len(), 3, "two 429s then success");
    }
}
