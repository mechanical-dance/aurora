//! HTTP client — port of ytmusicapi helpers/context/headers + rate limiting
//! and backoff. No auth, no oauth; the production transport uses `ureq`.
//!
//! Tests inject `FakeTransport`; production builds `UreqTransport`.

use serde_json::Value;

use crate::ytm::YtmError;

/// Reference constants (ytmusicapi/constants.py).
pub(crate) const YTM_DOMAIN: &str = "https://music.youtube.com";
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:88.0) Gecko/20100101 Firefox/88.0";

/// A transport that can perform one browse POST and return parsed JSON.
pub trait Transport: Send + Sync {
    fn post(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError>;

    /// GET a full URL with documented query params (e.g. the history ping).
    /// Default: returns an error.
    fn get(&self, _url: &str, _params: &Value) -> Result<Value, YtmError> {
        Err(YtmError::Transport("GET not supported by transport".to_string()))
    }
}

/// Production transport — ureq-based.
pub struct UreqTransport {
    agent: ureq::Agent,
    base: String,
    /// Extra headers (auth) appended after the reference
    /// `initialize_headers()` ones.
    extra_headers: Vec<(String, String)>,
}

impl UreqTransport {
    pub fn new() -> Self {
        Self {
            agent: ureq::Agent::new_with_defaults(),
            base: YTM_DOMAIN.to_string(),
            extra_headers: Vec::new(),
        }
    }

    pub fn with_agent(agent: ureq::Agent, base: String) -> Self {
        Self {
            agent,
            base,
            extra_headers: Vec::new(),
        }
    }

    /// Transport carrying pre-parsed auth headers (from
    /// `auth::parse_auth_str`). The headers must already be encoded as the
    /// reference encodes them.
    pub fn with_extra_headers(extra_headers: Vec<(String, String)>) -> Self {
        Self {
            agent: ureq::Agent::new_with_defaults(),
            base: YTM_DOMAIN.to_string(),
            extra_headers,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }
}

impl Transport for UreqTransport {
    fn post(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError> {
        let base_url = format!("{}/youtubei/v1/{}?alt=json", self.base, endpoint);
        let url = match params {
            Some(p) => format!("{}{}", base_url, p),
            None => base_url,
        };
        let mut req = self.agent.post(&url);
        for (key, value) in initialize_headers() {
            req = req.header(key, value);
        }
        for (key, value) in &self.extra_headers {
            req = req.header(key, value);
        }
        let text = serde_json::to_string(body)
            .map_err(|e| YtmError::Transport(format!("body serialization failed: {e}")))?;
        let response = req.send(text).map_err(|e| match e {
            ureq::Error::StatusCode(status) => YtmError::Http {
                status,
                body: format!("http status: {status}"),
            },
            other => YtmError::Transport(other.to_string()),
        })?;
        let text = response
            .into_body()
            .read_to_string()
            .map_err(|e| YtmError::Transport(format!("read body failed: {e}")))?;
        serde_json::from_str::<Value>(&text)
            .map_err(|e| YtmError::Transport(format!("invalid json response: {e}")))
    }

    fn get(&self, url: &str, params: &Value) -> Result<Value, YtmError> {
        let mut full = url.to_string();
        let sep = if full.contains('?') { '&' } else { '?' };
        let mut parts: Vec<String> = Vec::new();
        if let Some(obj) = params.as_object() {
            for (k, v) in obj {
                let v = match v {
                    Value::String(s) => url_encode_query(s),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    other => url_encode_query(&other.to_string()),
                };
                parts.push(format!("{k}={v}"));
            }
        }
        full.push_str(&sep.to_string());
        full.push_str(&parts.join("&"));
        let mut req = self.agent.get(&full);
        for (key, value) in &self.extra_headers {
            req = req.header(key, value);
        }
        let response = req
            .header("user-agent", USER_AGENT)
            .header("accept", "*/*")
            .call()
            .map_err(|e| match e {
                ureq::Error::StatusCode(status) => YtmError::Http {
                    status,
                    body: format!("http status: {status}"),
                },
                other => YtmError::Transport(other.to_string()),
            })?;
        let _ = response.into_body().read_to_string().unwrap_or_default();
        Ok(Value::Null)
    }
}

/// Percent-encode a query-string value, keeping unreserved chars (`-_.~`
/// plus alphanumerics) unencoded (RFC 3986).
fn url_encode_query(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        let keep = b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' || b == b'~';
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Client-side headers and the WEB_REMIX context (reference helpers.py).
pub fn initialize_headers() -> Vec<(&'static str, String)> {
    vec![
        ("user-agent", USER_AGENT.to_string()),
        ("accept", "*/*".to_string()),
        ("accept-encoding", "gzip, deflate".to_string()),
        ("content-type", "application/json".to_string()),
        ("content-encoding", "gzip".to_string()),
        ("origin", YTM_DOMAIN.to_string()),
    ]
}

/// WEB_REMIX context used by the reference client.
pub fn initialize_context(client_version: &str) -> Value {
    serde_json::json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": client_version,
            },
            "user": {},
        }
    })
}

/// Days since the Unix epoch for `now` in UTC...
fn utc_days_since_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .div_euclid(86_400) as i64
}

/// Civil (year, month, day) from days since the Unix epoch (1970-01-01).
/// Port of the algorithm behind the reference's `strftime("%Y%m%d")`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

/// The WEB_REMIX client context with today's UTC date as the client
/// version — port of the reference's `initialize_context()`.
pub fn current_context() -> Value {
    let (year, month, day) = civil_from_days(utc_days_since_epoch());
    let version = format!("1.{year:04}{month:02}{day:02}.01.00");
    // initialize_context wraps the inner context under a "context" key;
    // the caller inserts that inner object directly into the body.
    initialize_context(&version)["context"].clone()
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

    /// Production client with a custom transport (e.g. auth headers) —
    /// keeps the default rate limiting and backoff settings.
    pub fn with_transport_default_interval(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            min_interval_ms: 250,
            max_attempts: 4,
        }
    }

    /// Build a client with browser-cookie auth from a spec (JSON string or
    /// header-file path, as accepted by `auth::parse_auth_str`). The cpn the
    /// spec yields is discarded here — history pings mint their own.
    pub fn client_for_auth(auth: Option<&str>) -> Self {
        let headers = auth.and_then(|spec| {
            crate::ytm::auth::parse_auth_str(spec)
                .ok()
                .map(|(headers, _cpn)| headers.into_iter().collect::<Vec<(String, String)>>())
        });
        let transport: Box<dyn Transport> = match headers {
            Some(h) if !h.is_empty() => Box::new(UreqTransport::with_extra_headers(h)),
            _ => Box::new(UreqTransport::new()),
        };
        Self::with_transport_default_interval(transport)
    }

    /// Send a POST to `<base>/youtubei/v1/<endpoint>`; the WEB_REMIX
    /// client context is added on every request (reference `_send_request`).
    /// Retries with exponential backoff on 429 / 5xx (`YtmError::Transport`
    /// otherwise).
    pub fn post(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError> {
        let mut body = body.clone();
        if let Some(obj) = body.as_object_mut() {
            obj.insert("context".to_string(), current_context());
        }
        let mut attempt = 0u32;
        let mut delay = self.min_interval_ms;
        loop {
            match self.transport.post(endpoint, &body, params) {
                Ok(value) => return Ok(value),
                Err(err) => {
                    let retryable = match &err {
                        YtmError::Http { status, .. } => *status == 429 || *status >= 500,
                        YtmError::Transport(_) => true,
                        _ => false,
                    };
                    attempt += 1;
                    if !retryable || attempt >= self.max_attempts {
                        return Err(err);
                    }
                    if delay > 0 {
                        std::thread::sleep(std::time::Duration::from_millis(delay));
                        delay = delay.saturating_mul(2);
                    }
                }
            }
        }
    }

    /// GET a full URL with documented query params (history ping).
    pub fn get(&self, url: &str, params: &Value) -> Result<Value, YtmError> {
        self.transport.get(url, params)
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
        fn post(&self, endpoint: &str, body: &Value, _params: Option<&str>) -> Result<Value, YtmError> {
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
    fn post_adds_web_remix_context_to_every_request() {
        let log: std::sync::Arc<Mutex<Vec<(String, Value)>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let client = YtmClient::with_transport(Box::new(Recorder {
            log: log.clone(),
            response: json!({"ok": true}),
            fail_first: Mutex::new(0),
        }));
        let out = client.post("search", &json!({"query": "hello"}), None).unwrap();
        assert_eq!(out["ok"], true);
        let calls = log.lock().unwrap();
        assert_eq!(calls[0].1["query"], "hello");
        let ctx = &calls[0].1["context"]["client"];
        assert_eq!(ctx["clientName"], "WEB_REMIX");
        let version = ctx["clientVersion"].as_str().unwrap();
        assert!(version.starts_with("1.20") && version.ends_with(".01.00"), "clientVersion {version}");
    }

    #[test]
    fn post_overrides_a_caller_supplied_context_like_the_reference() {
        let log: std::sync::Arc<Mutex<Vec<(String, Value)>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let client = YtmClient::with_transport(Box::new(Recorder {
            log: log.clone(),
            response: json!({"ok": true}),
            fail_first: Mutex::new(0),
        }));
        let out = client.post("search", &json!({"query": "x", "context": {"client": {"clientName": "STALE"}}}), None).unwrap();
        assert_eq!(out["ok"], true);
        let calls = log.lock().unwrap();
        assert_eq!(calls[0].1["context"]["client"]["clientName"], "WEB_REMIX");
    }

    #[test]
    fn civil_date_math_matches_known_dates() {
        // 1970-01-01 = day 0; 2026-12-05 = day 20792.
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_792), (2026, 12, 5));
        assert_eq!(civil_from_days(16_470), (2015, 2, 4));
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
        let out = client.post("search", &body, None).unwrap();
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
        let res = client.post("search", &json!({"query": "x"}), None);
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
        let out = client.post("search", &json!({"query": "x"}), None).unwrap();
        assert_eq!(out["ok"], true);
        assert_eq!(log.lock().unwrap().len(), 3, "two 429s then success");
    }
}
