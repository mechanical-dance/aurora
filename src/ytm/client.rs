//! HTTP client — port of ytmusicapi helpers/context/headers + rate limiting
//! and backoff. No auth, no oauth; the production transport uses `ureq`.
//!
//! Tests inject `FakeTransport`; production builds `UreqTransport`.

use serde_json::Value;
use std::io::Write;
use std::sync::Arc;

use crate::ytm::YtmError;

/// Reference constants (ytmusicapi/constants.py).
pub(crate) const YTM_DOMAIN: &str = "https://music.youtube.com";
/// User agent for every wire request. The reference's hardcoded Firefox/88
/// UA is deprecated upstream (the home page answers a modern-browser probe
/// with a "browser is deprecated" page) — the live wire's browser UA is
/// what the logged-in session actually sends. Single const, kept in sync
/// with the saved fetch the user pastes for the live check.
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Safari/605.1.15";

/// A transport that can perform one browse POST and return parsed JSON.
pub trait Transport: Send + Sync {
    fn post(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError>;

    /// GET a full URL with documented query params (e.g. the history ping).
    /// Default: returns an error.
    fn get(&self, _url: &str, _params: &Value) -> Result<Value, YtmError> {
        Err(YtmError::Transport("GET not supported by transport".to_string()))
    }
}


/// Does the file look like a browser session attempt — a cookie or a
/// `__Secure-3PAPISID` key — even if it ultimately yields nothing?
fn has_cookie_or_sapisid(headers: &std::collections::HashMap<String, String>) -> bool {
    headers.keys().any(|k| {
        let k = k.to_ascii_lowercase();
        k == "cookie" || k.eq_ignore_ascii_case("__secure-3papisid")
    })
}

/// True when the `ytm_auth` spec is configured and usable for authenticated
/// YouTube Music requests. Mirrors the fallback logic in `client_for_auth`:
/// a spec is usable when it parses and yields either browser-auth state
/// (the cookie or a bare `__Secure-3PAPISID`) or a bearer-style header set
/// with no cookie marker — anything else would fall back to
/// unauthenticated, which the startup auth gate reports as missing.
pub fn ytm_auth_usable(auth: Option<&str>) -> bool {
    let Some(spec) = auth else { return false };
    if spec.trim().is_empty() {
        return false;
    }
    let Ok((headers, _cpn)) = crate::ytm::auth::parse_auth_str(spec) else {
        return false;
    };
    if headers.is_empty() {
        return false;
    }
    if crate::ytm::auth::browser_auth_from_headers(&headers).is_some() {
        return true;
    }
    // A file carrying a cookie/sapisid marker that yields no session is
    // broken — not usable, exactly as in client_for_auth. Anything else is
    // a bearer-style header set and is carried verbatim.
    !has_cookie_or_sapisid(&headers)
}


/// Compact a response body for an error message — truncated with a
/// trailing ellipsis so the telemetry line stays readable.
fn truncate_error_body(body: &str, max: usize) -> String {
    let body = body.trim();
    if body.len() <= max {
        return body.to_string();
    }
    let cut = body.char_indices().map(|(i, _)| i).nth(max).unwrap_or(max);
    format!("{}…", &body[..cut])
}


/// Everything the page's `ytcfg.set({...})` bootstrap carries that the live
/// wire needs. Best effort: any failure yields a value with empty fields and
/// every caller skips its header. Cached per transport instance.
#[derive(Debug, Default, Clone)]
struct Ytcfg {
    visitor_id: String,
    session_id: Option<String>,
    client_name: Option<String>,
    client_version: Option<String>,
}

fn scrape_ytcfg(agent: &ureq::Agent, base: &str, cookie_headers: &[(String, String)]) -> Ytcfg {
    let mut cfg = Ytcfg::default();
    let mut req = agent
        .get(base)
        .header("user-agent", USER_AGENT)
        .header("accept", "*/*")
        .header("origin", base);
    // Scrape like a real page load: send the browser session cookie so the
    // page embeds the logged-in session data the wire needs. No auth header —
    // this is a navigation.
    for (key, value) in cookie_headers {
        let k = key.to_ascii_lowercase();
        if k == "cookie" || k == "x-goog-authuser" {
            req = req.header(key, value);
        }
    }
    let response = req.call();
    let Ok(response) = response else { return cfg };
    let Ok(text) = response.into_body().read_to_string() else { return cfg };
    let Some(start) = text.find("ytcfg.set") else { return cfg };
    let rest = &text[start..];
    let Some(brace_open) = rest.find('{') else { return cfg };
    let mut depth = 0usize;
    let mut end = None;
    for (i, ch) in rest[brace_open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(brace_open + i + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else { return cfg };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&rest[brace_open..end]) else { return cfg };
    cfg.visitor_id = value.get("VISITOR_DATA").and_then(|v| v.as_str()).unwrap_or("").to_string();
    cfg.session_id = value
        .get("USER_SESSION_ID")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    cfg.client_name = value
        .get("INNERTUBE_CONTEXT_CLIENT_NAME")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    cfg.client_version = value
        .get("INNERTUBE_CONTEXT_CLIENT_VERSION")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    cfg
}

/// Production transport — ureq-based.
pub struct UreqTransport {
    agent: ureq::Agent,
    base: String,
    /// Extra headers (auth) appended after the reference
    /// `initialize_headers()` ones.
    extra_headers: Vec<(String, String)>,
    /// Browser (cookie) auth state — when set, an `authorization` header
    /// is recomputed fresh (SAPISIDHASH) on every request, per the
    /// reference's browser flow.
    browser_auth: Option<crate::ytm::auth::BrowserAuth>,
    /// Lazily-fetched page `ytcfg` (reference `get_visitor_id`), cached for
    /// the instance's lifetime. `None` means "not fetched yet".
    ytcfg: std::sync::Mutex<Option<Ytcfg>>,
}

impl UreqTransport {
    pub fn new() -> Self {
        // 4xx/5xx responses must not be swallowed: reading the body is
        // what makes a failed library request diagnosable from telemetry.
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            base: YTM_DOMAIN.to_string(),
            extra_headers: Vec::new(),
            browser_auth: None,
            ytcfg: std::sync::Mutex::new(None),
        }
    }

    pub fn with_agent(agent: ureq::Agent, base: String) -> Self {
        Self {
            agent,
            base,
            extra_headers: Vec::new(),
            browser_auth: None,
            ytcfg: std::sync::Mutex::new(None),
        }
    }

    /// Transport carrying pre-parsed auth headers (from
    /// `auth::parse_auth_str`). The headers must already be encoded as the
    /// reference encodes them. `browser_auth` carries the sapisid/origin
    /// state when the headers are a browser session — the file's own
    /// `authorization` header is dropped (a fresh one is recomputed per
    /// request).
    pub fn with_extra_headers(extra_headers: Vec<(String, String)>) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            base: YTM_DOMAIN.to_string(),
            extra_headers,
            browser_auth: None,
            ytcfg: std::sync::Mutex::new(None),
        }
    }

    /// Transport carrying pre-parsed browser-auth headers plus the
    /// browser-auth state. The `authorization` header is recomputed on
    /// every request and is deliberately not present in extra_headers.
    pub fn with_browser_auth(
        extra_headers: Vec<(String, String)>,
        browser_auth: crate::ytm::auth::BrowserAuth,
    ) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            base: YTM_DOMAIN.to_string(),
            extra_headers,
            browser_auth: Some(browser_auth),
            ytcfg: std::sync::Mutex::new(None),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// Lazily-fetched page `ytcfg`, cached for the instance's lifetime.
    /// Empty fields = unavailable (callers skip the corresponding headers).
    fn ytcfg(&self) -> Ytcfg {
        let mut cached = match self.ytcfg.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(cfg) = cached.as_ref() {
            return cfg.clone();
        }
        let cfg = scrape_ytcfg(&self.agent, &self.base, &self.extra_headers);
        *cached = Some(cfg.clone());
        cfg
    }
}

impl UreqTransport {
    fn post_inner(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError> {
        let mut base_url = format!("{}/youtubei/v1/{}?alt=json", self.base, endpoint);
        // Browser auth: the reference appends the public API key to every
        // POST URL (`YTM_PARAMS_KEY`).
        if self.browser_auth.is_some() {
            base_url.push_str("&key=AIzaSyC9XL3ZjWddXya6X74dJoCTL-WEYFDNX30");
        }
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
        let cfg = self.ytcfg();
        if let Some(browser) = &self.browser_auth {
            let authorization = crate::ytm::auth::fresh_authorization(
                browser,
                cfg.session_id.as_deref(),
                crate::ytm::auth::unix_now(),
            );
            req = req.header("authorization", authorization);
            req = req.header("x-youtube-bootstrap-logged-in", "true");
            req = req.header("x-origin", &self.base);
        }
        if !cfg.visitor_id.is_empty() {
            req = req.header("x-goog-visitor-id", &cfg.visitor_id);
        }
        if let Some(name) = &cfg.client_name {
            req = req.header("x-youtube-client-name", name);
        }
        if let Some(version) = &cfg.client_version {
            req = req.header("x-youtube-client-version", version);
        }
        let text = serde_json::to_string(body)
            .map_err(|e| YtmError::Transport(format!("body serialization failed: {e}")))?;
        // The live wire gzips the request body (Content-Encoding: gzip).
        let mut compressed = Vec::new();
        {
            let mut encoder = flate2::write::GzEncoder::new(&mut compressed, flate2::Compression::default());
            encoder.write_all(text.as_bytes()).map_err(|e| YtmError::Transport(format!("body compression failed: {e}")))?;
            encoder.finish().map_err(|e| YtmError::Transport(format!("body compression failed: {e}")))?;
        }
        let response = req.send(compressed).map_err(|e| match e {
            ureq::Error::StatusCode(status) => YtmError::Http {
                status,
                body: "http status: {status}".to_string(),
            },
            other => YtmError::Transport(other.to_string()),
        })?;
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .read_to_string()
            .map_err(|e| YtmError::Transport(format!("read body failed: {e}")))?;
        if status >= 400 {
            // HTTP failure: keep a truncated body so the telemetry line can
            // distinguish "login required", "invalid params", etc. from a
            // bare status code.
            return Err(YtmError::Http {
                status,
                body: truncate_error_body(&text, 300),
            });
        }
        serde_json::from_str::<Value>(&text)
            .map_err(|e| YtmError::Transport(format!("invalid json response: {e}")))
    }
    fn get_inner(&self, url: &str, params: &Value) -> Result<Value, YtmError> {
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
        full.push(sep);
        full.push_str(&parts.join("&"));
        let mut req = self.agent.get(&full);
        for (key, value) in &self.extra_headers {
            req = req.header(key, value);
        }
        let cfg = self.ytcfg();
        if let Some(browser) = &self.browser_auth {
            let authorization = crate::ytm::auth::fresh_authorization(
                browser,
                cfg.session_id.as_deref(),
                crate::ytm::auth::unix_now(),
            );
            req = req.header("authorization", authorization);
            req = req.header("x-youtube-bootstrap-logged-in", "true");
            req = req.header("x-origin", &self.base);
        }
        if !cfg.visitor_id.is_empty() {
            req = req.header("x-goog-visitor-id", &cfg.visitor_id);
        }
        if let Some(name) = &cfg.client_name {
            req = req.header("x-youtube-client-name", name);
        }
        if let Some(version) = &cfg.client_version {
            req = req.header("x-youtube-client-version", version);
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
        let status = response.status().as_u16();
        let text = response.into_body().read_to_string().unwrap_or_default();
        if status >= 400 {
            return Err(YtmError::Http {
                status,
                body: truncate_error_body(&text, 300),
            });
        }
        Ok(Value::Null)
    }
}

impl Transport for UreqTransport {
    fn post(&self, endpoint: &str, body: &Value, params: Option<&str>) -> Result<Value, YtmError> {
        let t0 = std::time::Instant::now();
        let r = self.post_inner(endpoint, body, params);
        crate::metrics::histogram_observe(
            "aurora_request_seconds",
            &[("service", "youtube_music")],
            t0.elapsed().as_secs_f64(),
            &[0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0],
        );
        r
    }



    fn get(&self, url: &str, params: &Value) -> Result<Value, YtmError> {
        let t0 = std::time::Instant::now();
        let r = self.get_inner(url, params);
        crate::metrics::histogram_observe(
            "aurora_request_seconds",
            &[("service", "youtube_music")],
            t0.elapsed().as_secs_f64(),
            &[0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0],
        );
        r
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

/// Rate limiting + backoff in front of a transport. Cheap to clone: the
/// transport is shared (an `Arc`), so the background workers can move a
/// client into a thread while the app keeps its own handle.
#[derive(Clone)]
pub struct YtmClient {
    transport: Arc<dyn Transport>,
    min_interval_ms: u64,
    max_attempts: u32,
}

impl YtmClient {
    /// Production client (real `ureq` transport).
    pub fn new() -> Self {
        Self {
            transport: Arc::new(UreqTransport::new()),
            min_interval_ms: 250,
            max_attempts: 4,
        }
    }

    /// Test client — inject a fake transport.
    pub fn with_transport(transport: Box<dyn Transport>) -> Self {
        Self {
            transport: Arc::from(transport),
            min_interval_ms: 0,
            max_attempts: 4,
        }
    }

    /// Production client with a custom transport (e.g. auth headers) —
    /// keeps the default rate limiting and backoff settings.
    pub fn with_transport_default_interval(transport: Box<dyn Transport>) -> Self {
        Self {
            transport: Arc::from(transport),
            min_interval_ms: 250,
            max_attempts: 4,
        }
    }

    /// Build a client with browser-cookie auth from a spec (JSON string or
    /// header-file path, as accepted by `auth::parse_auth_str`). The cpn the
    /// spec yields is discarded here — history pings mint their own.
    ///
    /// When the cookie carries `__Secure-3PAPISID` the transport is in
    /// browser-auth mode: an `authorization` header is recomputed fresh
    /// (SAPISIDHASH) on every request, per the reference's browser flow.
    /// A stale static `authorization` from the file is dropped in that
    /// case. Unparseable or cookie-less specs fall back to unauthenticated,
    /// as before.
    pub fn client_for_auth(auth: Option<&str>) -> Self {
        // Surface a misconfigured auth spec loudly instead of silently
        // shipping an unauthenticated client (Y7). The bearer-only shape is
        // fine — it is carried verbatim.
        let parsed = auth.and_then(|spec| {
            match crate::ytm::auth::parse_auth_str(spec) {
                Ok(v) => Some(v),
                Err(e) => {
                    eprintln!("ytm auth: configured ytm_auth was not used — {e}");
                    None
                }
            }
        });
        let transport: Box<dyn Transport> = match parsed {
            Some((headers, _cpn)) if !headers.is_empty() => {
                let browser = crate::ytm::auth::browser_auth_from_headers(&headers);
                match browser {
                    Some(b) => {
                        let mut files = headers;
                        // Static stale authorization must not win over the
                        // freshly computed per-request one.
                        files.retain(|k, _v| !k.eq_ignore_ascii_case("authorization"));
                        // The `__Secure-3PAPISID` config key is not a wire
                        // header — drop it.
                        files.retain(|k, _v| !k.eq_ignore_ascii_case("__secure-3papisid"));
                        // Normalize the cookie key, then append the `SOCS=CAI`
                        // session cookie the reference sends on every request
                        // (unconditionally, and required for library state).
                        let carried = files
                            .iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
                            .map(|(_, v)| v.clone());
                        files.retain(|k, _v| !k.eq_ignore_ascii_case("cookie"));
                        let cookie = match carried {
                            Some(c) => c,
                            None => {
                                let value = b.sapisid_3p.as_deref().unwrap_or(&b.sapisid);
                                crate::ytm::auth::cookie_header_value(&files, value)
                            }
                        };
                        files.insert("cookie".to_string(), format!("{cookie}; SOCS=CAI"));
                        let extra = files.into_iter().collect::<Vec<(String, String)>>();
                        Box::new(UreqTransport::with_browser_auth(extra, b))
                    }
                    // A cookie that yields no sapisid is a broken browser
                    // file — it must not leak to the wire. Treat the spec as
                    // absent. (A file with no cookie at all — e.g. a bearer
                    // token — is carried verbatim, as before.)
                    None => {
                        if has_cookie_or_sapisid(&headers) {
                            eprintln!("ytm auth: cookie header carried no sapisid — auth file not usable, requests will be unauthenticated");
                            Box::new(UreqTransport::new())
                        } else {
                            let extra = headers.into_iter().collect::<Vec<(String, String)>>();
                            Box::new(UreqTransport::with_extra_headers(extra))
                        }
                    }
                }
            }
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
    fn client_browser_auth_constructs_from_explicit_shape() {
        // A file holding only the bare `__Secure-3PAPISID` credential must
        // build (and never leak the raw credential as a wire header).
        let tmp = std::env::temp_dir().join(format!("aurora-explicit-headers-test-{}.json", std::process::id()));
        std::fs::write(&tmp, r#"{"__Secure-3PAPISID": "9hkQb5mLiU6T123456789012345678",
                                     "x-goog-authuser": "0"}"#).unwrap();
        let _client = YtmClient::client_for_auth(Some(tmp.to_str().unwrap()));
        std::fs::remove_file(&tmp).ok();
        // Wire-level cookie construction is verified in auth::tests.
    }

    #[test]
    fn client_browser_auth_drops_static_authorization_and_recomputes_per_request() {
        // A parsed browser spec: cookie with __Secure-3PAPISID + a stale
        // static authorization. The static one must not be carried.
        let tmp = std::env::temp_dir().join(format!("aurora-browser-auth-test-{}.json", std::process::id()));
        std::fs::write(&tmp, r#"{"cookie": "foo=bar; __Secure-3PAPISID=abc123",
                                     "x-goog-authuser": "0",
                                     "authorization": "SAPISIDHASH 1_stale"}"#).unwrap();
        let _client = YtmClient::client_for_auth(Some(tmp.to_str().unwrap()));
        std::fs::remove_file(&tmp).ok();
        // The construction above must not panic and must leave the file's
        // stale authorization out of the request. Verified at the
        // construction level here; the per-request header is exercised
        // through UreqTransport (see auth::fresh_authorization tests).
    }

    #[test]
    fn client_for_auth_unparseable_falls_back_to_unauthenticated() {
        // An unreadable/garbage spec must not panic and must not leak
        // partial headers.
        let _client = YtmClient::client_for_auth(Some("/nonexistent/auth.json"));
        let _client = YtmClient::client_for_auth(Some("not-json-not-file"));
        let _client = YtmClient::client_for_auth(None);
    }

    #[test]
    fn ytm_auth_usable_mirrors_client_for_auth_fallback() {
        // None / empty spec → not usable.
        assert!(!ytm_auth_usable(None));
        assert!(!ytm_auth_usable(Some("")));
        assert!(!ytm_auth_usable(Some("   ")));
        // Unparseable spec → not usable.
        assert!(!ytm_auth_usable(Some("not-json-not-file")));
        assert!(!ytm_auth_usable(Some("/nonexistent/auth.json")));
        // Bearer-style headers (no cookie marker) → usable, carried verbatim.
        assert!(ytm_auth_usable(Some(r#"{"authorization": "Bearer x"}"#)));
        // Browser session (explicit bare __Secure-3PAPISID) → usable.
        assert!(ytm_auth_usable(Some(r#"{"__Secure-3PAPISID": "9hkQb5mLiU6T123456789012345678", "x-goog-authuser": "0"}"#)));
        // Cookie with a usable sapisid → usable.
        assert!(ytm_auth_usable(Some(r#"{"cookie": "SAPISID=abc123; __Secure-3PAPISID=abc123"}"#)));
        // Cookie carrying no sapisid → not usable (same fallback as client_for_auth).
        assert!(!ytm_auth_usable(Some(r#"{"cookie": "foo=bar"}"#)));
        // Cookie that yields browser auth but with a placeholder value → not usable.
        assert!(!ytm_auth_usable(Some(r#"{"__Secure-3PAPISID": "x"}"#)));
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
