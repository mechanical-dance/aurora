//! SAPISIDHASH auth — port of ytmusicapi helpers.py (helpers.py functions
//! `sapisid_from_cookie` and `get_authorization`, plus the header-file
//! handling in `auth/auth_parse.py`).

use sha1::{Digest, Sha1};

use crate::ytm::YtmError;

/// Returns the main `SAPISID` cookie value from a raw cookie string — the
/// value the page's cookie reader uses for the SAPISIDHASH part (it reads
/// `SAPISID` first, falling back to `__Secure-3PAPISID` and `__Secure-3PSIDCC`).
pub fn sapisid_from_cookie(raw_cookie: &str) -> Result<String, YtmError> {
    let cookie = parse_cookie_string(raw_cookie)?;
    let value = cookie
        .get("SAPISID")
        .or_else(|| cookie.get("__Secure-3PAPISID"))
        .or_else(|| cookie.get("__Secure-3PSIDCC"))
        .map(|v| v.to_string());
    value.ok_or_else(|| YtmError::Auth("Your cookie is missing the required value SAPISID (or __Secure-3PAPISID)".to_string()))
}

/// Cookie value for the SAPISID3PHASH part (`__Secure-3PAPISID`).
pub fn sapisid_3p_from_cookie(raw_cookie: &str) -> Option<String> {
    let cookie = parse_cookie_string(raw_cookie).ok()?;
    cookie.get("__Secure-3PAPISID")
        .or_else(|| cookie.get("__Secure-3PSIDCC"))
        .map(|v| v.to_string())
}

/// Cookie value for the SAPISID1PHASH part (`__Secure-1PAPISID`).
pub fn sapisid_1p_from_cookie(raw_cookie: &str) -> Option<String> {
    let cookie = parse_cookie_string(raw_cookie).ok()?;
    cookie.get("__Secure-1PAPISID")
        .or_else(|| cookie.get("__Secure-1PSIDCC"))
        .map(|v| v.to_string())
}

/// Parse a cookie string like `foo=bar; __Secure-3PAPISID="xyz"` into a map.
/// Handles unquoted values, quoted values (i.e. a quoted value may contain
/// commas or spaces) and whitespace around `;`. Matches Python's SimpleCookie
/// for the simple cookie shapes the reference sees.
fn parse_cookie_string(raw: &str) -> Result<std::collections::HashMap<String, String>, YtmError> {
    let mut out = std::collections::HashMap::new();
    let mut parts: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in raw.char_indices() {
        if ch == '"' {
            depth ^= 1usize;
        } else if ch == ';' && depth == 0 {
            parts.push(&raw[start..i]);
            start = i + 1;
        }
    }
    parts.push(&raw[start..]);
    let _ = depth;
    for part in parts {
        let part = part.trim();
        if part.is_empty() { continue; }
        if let Some((name, value)) = part.split_once('=') {
            let name = name.trim().to_string();
            let value = value.trim().trim_matches('"').to_string();
            if !name.is_empty() {
                out.insert(name, value);
            }
        }
    }
    Ok(out)
}

/// Compute a SAPISIDHASH value for the given `auth` string (SAPISID and
/// Origin joined by a space) at the given unix timestamp.
/// Port of `get_authorization`; timestamp is injectable for fixed tests.
pub fn sapisid_hash(auth: &str, unix_timestamp: i64) -> String {
    let ts = unix_timestamp.to_string();
    let mut hasher = Sha1::new();
    hasher.update(format!("{ts} {auth}").as_bytes());
    format!("SAPISIDHASH {ts}_{}", hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

/// Percent-encode characters outside printable ASCII (0x20..=0x7E) —
/// port of Python's `urllib.parse.quote` with `safe=printable`.
pub fn url_encode_header(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if (0x20..=0x7E).contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Inverse of `url_encode_header` — decoding `%XX` back into bytes.
fn url_decode_header(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1] as char);
            let lo = hex_val(bytes[i + 2] as char);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(c: char) -> Option<u8> {
    match c {
        '0'..='9' => Some(c as u8 - b'0'),
        'a'..='f' => Some(c as u8 - b'a' + 10),
        'A'..='F' => Some(c as u8 - b'A' + 10),
        _ => None,
    }
}

/// Write a Netscape-format cookies.txt (read by yt-dlp via mpv's
/// `--ytdl-raw-options=cookies=<file>`) from an auth spec — same input
/// rules as `parse_auth_str` (JSON object string or file path).
///
/// Cookies get domain `.youtube.com` (the reference value for
/// music.youtube.com, which is served from a subdomain of youtube.com),
/// path `/`, session-lifetime expiry (0), and `secure` set for
/// cookies whose name starts with `__Secure-`. Returns the number of
/// cookies written.
///
/// Returns Ok(0) when the spec carries no usable cookie (a bearer-token
/// shape, or a file with no cookie header) — the caller treats that as
/// "no cookies", not an error. The error return is reserved for the spec
/// itself being unreadable.
pub fn write_cookies_file(auth: &str, path: &std::path::Path) -> Result<usize, YtmError> {
    let (headers, _cpn) = parse_auth_str(auth)?;

    // Raw cookie string: the cookie header (percent-encoded on the wire),
    // decoded back; or, for the template shape (a bare __Secure-3PAPISID
    // value), a synthesized full cookie.
    let explicit_3p = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("__secure-3papisid"))
        .map(|(_, v)| url_decode_header(v));
    let raw_cookie = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| url_decode_header(v))
        .filter(|v| v.contains("=") && !v.trim().is_empty())
        .map(|v| {
            let t = v.trim();
            // A cookie field holding a bare value is a template-shape
            // file — synthesize the full cookie.
            if t.contains('=') { t.to_string() } else { format!("__Secure-3PAPISID={}", t) }
        })
        .or_else(|| explicit_3p.map(|v| format!("__Secure-3PAPISID={}", v.trim())));

    let Some(raw_cookie) = raw_cookie else {
        return Ok(0);
    };

    let parsed = parse_cookie_string(&raw_cookie)?;
    if parsed.is_empty() {
        return Ok(0);
    }

    let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
    for (name, value) in &parsed {
        let secure = name.starts_with("__Secure-");
        lines.push(format!(
            ".youtube.com\tTRUE\t/\t{}\t0\t{}\t{}",
            if secure { "TRUE" } else { "FALSE" },
            name,
            value,
        ));
    }
    std::fs::write(path, lines.join("\n") + "\n")
        .map_err(|e| YtmError::Auth(format!("writing cookies file: {e}")))?;
    Ok(parsed.len())
}

/// Authorization types the reference recognizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthType {
    /// OAuth-style custom client auth (unknown by default).
    OAuthCustomClient,
    /// Browser/session auth — authorization header contains SAPISIDHASH.
    Browser,
    /// OAuth bearer-token auth (authorization starts with "Bearer").
    OAuthCustomFull,
}

impl AuthType {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthType::OAuthCustomClient => "oauth_custom_client",
            AuthType::Browser => "browser",
            AuthType::OAuthCustomFull => "oauth_custom_full",
        }
    }
}

/// Determine the auth type from parsed auth headers
/// (port of `determine_auth_type`).
pub fn determine_auth_type(auth_headers: &std::collections::HashMap<String, String>) -> AuthType {
    if let Some(authorization) = auth_headers
        .iter()
        .find(|(k, _v)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v)
    {
        if authorization.contains("SAPISIDHASH") {
            return AuthType::Browser;
        }
        if authorization.starts_with("Bearer") {
            return AuthType::OAuthCustomFull;
        }
    }
    AuthType::OAuthCustomClient
}

/// Parse an auth specification — either a JSON string or a file path to
/// JSON (port of `parse_auth_str`). Header values are URL-encoded
/// (printable ASCII kept as-is).
pub fn parse_auth_str(auth: &str) -> Result<(std::collections::HashMap<String, String>, Option<String>), YtmError> {
    if auth.trim_start().starts_with('{') {
        let headers = parse_auth_json(auth)?;
        parse_auth_json_encoding(headers, None)
    } else {
        let path = std::path::PathBuf::from(auth);
        if !path.is_file() {
            return Err(YtmError::Auth("Invalid auth JSON string or file path provided.".to_string()));
        }
        let text = std::fs::read_to_string(&path).map_err(|e| YtmError::Auth(format!("cannot read auth file: {e}")))?;
        let headers = parse_auth_json(&text)?;
        parse_auth_json_encoding(headers, Some(auth.to_string()))
    }
}

fn parse_auth_json(text: &str) -> Result<std::collections::HashMap<String, String>, YtmError> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| YtmError::Auth(format!("invalid auth JSON: {e}")))?;
    let obj = value
        .as_object()
        .ok_or_else(|| YtmError::Auth("auth JSON must be an object".to_string()))?;
    let mut headers = std::collections::HashMap::new();
    for (key, v) in obj {
        match v {
            serde_json::Value::String(s) => {
                headers.insert(key.clone(), s.clone());
            }
            _ => {
                return Err(YtmError::Auth(format!("auth header {key} must be a string")));
            }
        }
    }
    Ok(headers)
}

/// Browser (cookie) auth state — the SAPISIDHASH is recomputed per request.
/// The three parts hash from three different cookies, exactly as the page's
/// `ih` function does: main `SAPISID`, 1P `__Secure-1PAPISID`, 3P
/// `__Secure-3PAPISID`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserAuth {
    /// Main `SAPISID` value from the cookie (with `__Secure-3PAPISID` fallback).
    pub sapisid: String,
    /// `__Secure-1PAPISID` value for the SAPISID1PHASH part (optional).
    pub sapisid_1p: Option<String>,
    /// `__Secure-3PAPISID` value for the SAPISID3PHASH part (optional).
    pub sapisid_3p: Option<String>,
    /// Origin used for the hash input (defaults to the YTM domain).
    pub origin: String,
}

/// Build browser-auth state from parsed (percent-encoded) headers. Returns
/// `Some` only when the cookie carries `__Secure-3PAPISID` — i.e. when the
/// file actually looks like a browser session. The file's static
/// `authorization` header (if any) is deliberately not used: a fresh one is
/// recomputed per request.
/// Does a bare value look like an `__Secure-3PAPISID` credential?
/// Placeholders and pasted prose must not pass as sessions: no whitespace,
/// no bracket/punctuation characters, and at least a short token.
fn plausible_bare_sapisid(value: &str) -> bool {
    let value = value.trim();
    value.len() >= 10
        && value.len() <= 500
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'/')
}

fn origin_from_headers(headers: &std::collections::HashMap<String, String>) -> String {
    headers
        .iter()
        .find(|(k, _)| {
            let k = k.to_ascii_lowercase();
            k == "origin" || k == "x-origin"
        })
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| "https://music.youtube.com".to_string())
}

pub fn browser_auth_from_headers(headers: &std::collections::HashMap<String, String>) -> Option<BrowserAuth> {
    // Explicit shape: a bare `__Secure-3PAPISID` value in the file — what
    // the template asks for. Case-insensitive key lookup. An explicit but
    // invalid value is broken config, not a session.
    if let Some((_, value)) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("__secure-3papisid"))
    {
        let v = value.trim();
        if plausible_bare_sapisid(v) {
            // The explicit template shape carries one credential; the page's
            // cookie reader would use it for the main SAPISIDHASH part and the
            // 3P part alike (no 1P cookie to work from).
            return Some(BrowserAuth {
                sapisid: v.to_string(),
                sapisid_1p: None,
                sapisid_3p: Some(v.to_string()),
                origin: origin_from_headers(headers),
            });
        }
        return None;
    }
    // Reference shape: a full cookie string in the `cookie` field. A bare
    // value (no `__Secure-3PAPISID=` marker) is accepted too — the reference
    // doesn't have this shape, aurora does.
    let cookie = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| v)?;
    let sapisid = if cookie.contains("=") {
        sapisid_from_cookie(cookie).ok()?
    } else {
        let v = cookie.trim();
        if plausible_bare_sapisid(v) { v.to_string() } else { return None; }
    };
    let sapisid_1p = sapisid_1p_from_cookie(cookie);
    let sapisid_3p = if cookie.contains("=") {
        sapisid_3p_from_cookie(cookie)
    } else {
        // Bare-value shape: treat the credential as the 3P value too.
        Some(sapisid.clone())
    };
    Some(BrowserAuth {
        sapisid,
        sapisid_1p,
        sapisid_3p,
        origin: origin_from_headers(headers),
    })
}

/// The `cookie` header value aurora sends — a synthesized one when the file
/// carries a bare `__Secure-3PAPISID` value (the explicit template shape),
/// the file's own full cookie when present, or a synthesized one when the
/// cookie field holds a bare value.
pub fn cookie_header_value(headers: &std::collections::HashMap<String, String>, sapisid: &str) -> String {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("cookie"))
        .map(|(_, v)| v.clone())
        .filter(|v| v.contains("=") && !v.trim().is_empty())
        .unwrap_or_else(|| format!("__Secure-3PAPISID={sapisid}"))
}

/// Fresh three-part `authorization` value for one request — the live wire's
/// shape, derived from the page's `ytcfg` and the `ih` function in the
/// shipped JS (`Rha`/`Qha`): each part hashes its own cookie, `<sessionId> <ts>
/// <cookie> <origin>` (or `<ts> <cookie> <origin>` without a session ID), the
/// `_u` suffix is appended when a session ID is present, and a part is omitted
/// when its cookie is absent. Same shared timestamp across all parts.
pub fn fresh_authorization(browser: &BrowserAuth, session_id: Option<&str>, unix_timestamp: i64) -> String {
    let ts = unix_timestamp.to_string();
    let session = session_id.map(str::trim).filter(|s| !s.is_empty());
    let suffix = if session.is_some() { "_u" } else { "" };
    let hash_part = |cookie: &str| -> String {
        let hash_input = match session {
            Some(s) => format!("{s} {ts} {cookie} {}", browser.origin),
            None => format!("{ts} {cookie} {}", browser.origin),
        };
        let mut hasher = Sha1::new();
        hasher.update(hash_input.as_bytes());
        format!("{ts}_{}{suffix}", hex_lower(&hasher.finalize()))
    };
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!("SAPISIDHASH {}", hash_part(&browser.sapisid)));
    if let Some(p) = &browser.sapisid_1p {
        parts.push(format!("SAPISID1PHASH {}", hash_part(p)));
    }
    if let Some(p) = &browser.sapisid_3p {
        parts.push(format!("SAPISID3PHASH {}", hash_part(p)));
    }
    parts.join(" ")
}

/// Seconds since the Unix epoch (UTC).
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn parse_auth_json_encoding(
    headers: std::collections::HashMap<String, String>,
    auth_path: Option<String>,
) -> Result<(std::collections::HashMap<String, String>, Option<String>), YtmError> {
    let encoded: std::collections::HashMap<String, String> = headers
        .into_iter()
        .map(|(k, v)| (k, url_encode_header(&v)))
        .collect();
    Ok((encoded, auth_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sapisid_hash_matches_fixed_input() {
        // Fixed input: the reference formula outputs SAPISIDHASH
        // <timestamp>_<sha1("<timestamp> <auth>")>.
        let auth = "SAPISID-VALUE ORIGIN-VALUE";
        let ts = 1700000000i64;
        let hash = sapisid_hash(auth, ts);
        assert!(hash.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(hash.len(), "SAPISIDHASH 1700000000_".len() + 40);
        // fixed timestamp → stable digest
        assert_eq!(sapisid_hash(auth, ts), hash);
        // different timestamps → different hashes
        assert_ne!(sapisid_hash(auth, ts), sapisid_hash(auth, ts + 1));
        // different auth → different hashes
        assert_ne!(sapisid_hash(auth, ts), sapisid_hash("OTHER-AUTH", ts));
    }

    #[test]
    fn sapisid_hash_known_sha1_vector() {
        // Independently verify the digest: sha1 of "1700000000 " + auth.
        let ts = 1700000000i64;
        let auth = "SAPISID ORIGIN";
        let mut hasher = Sha1::new();
        hasher.update(format!("{ts} {auth}").as_bytes());
        let expected = format!("SAPISIDHASH {ts}_{}", hex_lower(&hasher.finalize()));
        assert_eq!(sapisid_hash(auth, ts), expected);
    }

    #[test]
    fn sapisid_from_cookie_extracts_value() {
        let cookie = "CONSENT=1; __Secure-3PAPISID=abc123; other=value";
        let value = sapisid_from_cookie(cookie).unwrap();
        assert_eq!(value, "abc123");
    }

    #[test]
    fn sapisid_from_cookie_unquoted_and_quoted() {
        let quoted = sapisid_from_cookie("__Secure-3PAPISID=\"qqqq\"").unwrap();
        assert_eq!(quoted, "qqqq");
        let unquoted = sapisid_from_cookie("__Secure-3PAPISID=qqqq2").unwrap();
        assert_eq!(unquoted, "qqqq2");
    }

    #[test]
    fn sapisid_from_cookie_missing_errors() {
        let err = sapisid_from_cookie("a=b; c=d");
        assert!(err.is_err());
    }

    #[test]
    fn determine_auth_type_recognizes_sapisid_and_bearer() {
        let mut browser = std::collections::HashMap::new();
        browser.insert("authorization".to_string(), "SAPISIDHASH 123_abc".to_string());
        assert_eq!(determine_auth_type(&browser), AuthType::Browser);

        let mut full = std::collections::HashMap::new();
        full.insert("authorization".to_string(), "Bearer tok123".to_string());
        assert_eq!(determine_auth_type(&full), AuthType::OAuthCustomFull);

        let mut custom = std::collections::HashMap::new();
        custom.insert("authorization".to_string(), "OAuth abc".to_string());
        assert_eq!(determine_auth_type(&custom), AuthType::OAuthCustomClient);
    }

    #[test]
    fn url_encode_header_keeps_printable_and_encodes_rest() {
        assert_eq!(url_encode_header("plain ASCII 123!"), "plain ASCII 123!");
        assert_eq!(url_encode_header("non-ascii: héllo"), "non-ascii: h%C3%A9llo");
        assert_eq!(url_encode_header("tab\there"), "tab%09here");
    }

    #[test]
    fn parse_auth_str_accepts_json_string() {
        let (headers, path) = parse_auth_str("{\"authorization\":\"Bearer x\",\"cookie\":\"a=b\"}").unwrap();
        assert_eq!(headers.get("authorization").map(|s| s.as_str()), Some("Bearer x"));
        assert_eq!(headers.get("cookie").map(|s| s.as_str()), Some("a=b"));
        assert_eq!(path, None);
    }

    #[test]
    fn parse_auth_str_accepts_file_path() {
        let tmp = std::env::temp_dir().join(format!("aurora-auth-test-{}.json", std::process::id()));
        std::fs::write(&tmp, "{\"authorization\":\"Bearer Y\"}").unwrap();
        let (headers, path) = parse_auth_str(tmp.to_str().unwrap()).unwrap();
        assert_eq!(headers.get("authorization").map(|s| s.as_str()), Some("Bearer Y"));
        assert!(path.is_some(), "file auth should report the path");
        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn parse_auth_str_rejects_unknown_input() {
        let err = parse_auth_str("/nonexistent/auth.json");
        assert!(err.is_err());
        let err = parse_auth_str("not-json-not-file");
        assert!(err.is_err());
    }

    #[test]
    fn browser_auth_extracts_sapisid_and_defaults_origin() {
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "foo=bar; __Secure-3PAPISID=abc123".to_string()),
            ("x-goog-authuser".to_string(), "0".to_string()),
        ]
        .into_iter()
        .collect();
        let auth = browser_auth_from_headers(&headers).unwrap();
        assert_eq!(auth.sapisid, "abc123");
        assert_eq!(auth.origin, "https://music.youtube.com");
    }

    #[test]
    fn browser_auth_uses_file_origin_when_present() {
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "__Secure-3PAPISID=abc123".to_string()),
            ("origin".to_string(), "https://music.youtube.com/watch".to_string()),
        ]
        .into_iter()
        .collect();
        let auth = browser_auth_from_headers(&headers).unwrap();
        assert_eq!(auth.origin, "https://music.youtube.com/watch");
    }

    #[test]
    fn browser_auth_is_none_without_sapisid() {
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "foo=bar".to_string()),
        ]
        .into_iter()
        .collect();
        assert!(browser_auth_from_headers(&headers).is_none());
        let empty: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        assert!(browser_auth_from_headers(&empty).is_none());
    }

    #[test]
    fn browser_auth_is_none_on_placeholder_cookie() {
        // The explicit template's placeholder must not look like a session.
        let headers: std::collections::HashMap<String, String> = [
            ("__Secure-3PAPISID".to_string(), "<<< PASTE_YOUR___Secure-3PAPISID_VALUE_HERE >>>".to_string()),
        ]
        .into_iter()
        .collect();
        assert!(browser_auth_from_headers(&headers).is_none());
        // Same placeholder in the legacy cookie field.
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "<<< PASTE_YOUR___Secure-3PAPISID_VALUE_HERE >>>".to_string()),
        ]
        .into_iter()
        .collect();
        assert!(browser_auth_from_headers(&headers).is_none());
    }

    #[test]
    fn browser_auth_accepts_bare_value_in_explicit_and_cookie_fields() {
        // The template's explicit shape: bare value in the __Secure-3PAPISID key.
        let headers: std::collections::HashMap<String, String> = [
            ("__Secure-3PAPISID".to_string(), "9hkQb5mLiU6T123456789012345678".to_string()),
            ("x-goog-authuser".to_string(), "0".to_string()),
        ]
        .into_iter()
        .collect();
        let auth = browser_auth_from_headers(&headers).unwrap();
        assert_eq!(auth.sapisid, "9hkQb5mLiU6T123456789012345678");
        // Legacy shape: bare value in the cookie field (no marker).
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "9hkQb5mLiU6T123456789012345678".to_string()),
        ]
        .into_iter()
        .collect();
        let auth = browser_auth_from_headers(&headers).unwrap();
        assert_eq!(auth.sapisid, "9hkQb5mLiU6T123456789012345678");
    }

    #[test]
    fn cookie_header_value_synthesizes_from_sapisid() {
        // File with only the explicit field (no cookie) → synthesized header.
        let headers: std::collections::HashMap<String, String> = [
            ("__Secure-3PAPISID".to_string(), "SAPISID123".to_string()),
        ]
        .into_iter()
        .collect();
        assert_eq!(cookie_header_value(&headers, "SAPISID123"), "__Secure-3PAPISID=SAPISID123");
        // Full cookie string is sent as-is.
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "SID=x; __Secure-3PAPISID=SAPISID123; other=y".to_string()),
        ]
        .into_iter()
        .collect();
        assert_eq!(cookie_header_value(&headers, "SAPISID123"), "SID=x; __Secure-3PAPISID=SAPISID123; other=y");
        // Bare value in the cookie field is also synthesized.
        let headers: std::collections::HashMap<String, String> = [
            ("cookie".to_string(), "SAPISID12345678901234567890123".to_string()),
        ]
        .into_iter()
        .collect();
        assert_eq!(cookie_header_value(&headers, "SAPISID12345678901234567890123"), "__Secure-3PAPISID=SAPISID12345678901234567890123");
    }

    #[test]
    fn fresh_authorization_shape_and_freshness() {
        // All three cookies present → three named parts, distinct hashes.
        let browser = BrowserAuth {
            sapisid: "S".to_string(),
            sapisid_1p: Some("ONE".to_string()),
            sapisid_3p: Some("THR".to_string()),
            origin: "https://music.youtube.com".to_string(),
        };
        let a = fresh_authorization(&browser, None, 1700000000);
        let parts: Vec<&str> = a.split(" ").collect();
        assert_eq!(parts.len(), 6, "three named parts, each '<ts>_<hash>'");
        assert_eq!(parts[0], "SAPISIDHASH");
        assert_eq!(parts[2], "SAPISID1PHASH");
        assert_eq!(parts[4], "SAPISID3PHASH");
        // each part hashes its own cookie — the three values differ
        assert_ne!(parts[1], parts[3]);
        assert_ne!(parts[1], parts[5]);
        assert_ne!(parts[3], parts[5]);
        // every part carries the shared timestamp shape
        for idx in [1, 3, 5] {
            assert!(parts[idx].starts_with("1700000000_"));
            assert_eq!(parts[idx].len(), "1700000000_".len() + 40);
        }
        // fresh timestamps must produce fresh hashes
        let b = fresh_authorization(&browser, None, 1700000001);
        assert_ne!(a, b);
    }

    #[test]
    fn fresh_authorization_omits_parts_without_their_cookies() {
        // Only the main sapisid → just the SAPISIDHASH part.
        let browser = BrowserAuth {
            sapisid: "S".to_string(),
            sapisid_1p: None,
            sapisid_3p: None,
            origin: "https://music.youtube.com".to_string(),
        };
        let a = fresh_authorization(&browser, None, 1700000000);
        let parts: Vec<&str> = a.split(" ").collect();
        assert_eq!(parts, vec!["SAPISIDHASH", parts[1]], "missing 1P/3P cookies yield a single-part authorization");
    }

    #[test]
    fn fresh_authorization_with_session_id_adds_u_suffix() {
        let browser = BrowserAuth {
            sapisid: "S".to_string(),
            sapisid_1p: Some("ONE".to_string()),
            sapisid_3p: Some("THR".to_string()),
            origin: "https://music.youtube.com".to_string(),
        };
        let a = fresh_authorization(&browser, Some("SESSION-ID"), 1700000000);
        let parts: Vec<&str> = a.split(" ").collect();
        assert!(parts[1].starts_with("1700000000_"));
        assert!(parts[1].ends_with("_u"), "session-id variant adds _u suffix");
        assert!(parts[3].ends_with("_u"));
        assert!(parts[5].ends_with("_u"));
        // no session ID → no suffix
        let b = fresh_authorization(&browser, None, 1700000000);
        assert!(!b.split(" ").nth(1).unwrap().ends_with("_u"));
        // different session IDs → different hashes
        let c = fresh_authorization(&browser, Some("OTHER-SESSION"), 1700000000);
        assert_ne!(a, c);
    }
}

/// 16-character random `cpn` parameter (port of `add_history_item`'s
/// `cpn`): each char from the CPNA alphabet.
pub fn random_cpn() -> String {
    const CPNA: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
    use rand::RngExt;
    let mut rng = rand::rng();
    (0..16).map(|_| CPNA[rng.random_range(0..CPNA.len())] as char).collect()
}

#[cfg(test)]
mod cpn_tests {
    use super::*;

    #[test]
    fn random_cpn_has_expected_shape() {
        let cpn = random_cpn();
        assert_eq!(cpn.len(), 16);
        for ch in cpn.chars() {
            assert!("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_".contains(ch));
        }
    }
}

#[cfg(test)]
mod cookies_tests {
    use super::*;

    fn temp_cookies_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("aurora-test-cookies-{}-{}.txt", std::process::id(), tag))
    }

    #[test]
    fn write_cookies_file_writes_session_cookies() {
        let path = temp_cookies_path("full");
        let auth = r#"{"cookie":"SAPISID=abc123; __Secure-3PAPISID=xyz789; YT=a;"}"#;
        let n = write_cookies_file(auth, &path).unwrap();
        assert_eq!(n, 3);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# Netscape HTTP Cookie File"));
        assert!(text.contains(".youtube.com\tTRUE\t/\tFALSE\t0\tSAPISID\tabc123"));
        assert!(text.contains(".youtube.com\tTRUE\t/\tTRUE\t0\t__Secure-3PAPISID\txyz789"));
        assert!(text.contains(".youtube.com\tTRUE\t/\tFALSE\t0\tYT\ta"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn write_cookies_file_synthesizes_from_bare_explicit_value() {
        let path = temp_cookies_path("bare");
        let auth = r#"{"__Secure-3PAPISID":"xyz789"}"#;
        let n = write_cookies_file(auth, &path).unwrap();
        assert_eq!(n, 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("__Secure-3PAPISID"));
        assert!(text.contains("xyz789"));
        // The synthetic cookie is a __Secure- cookie — secure flag set.
        assert!(text.contains("\tTRUE\t0\t__Secure-3PAPISID"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn write_cookies_file_bearer_shape_writes_nothing() {
        let path = temp_cookies_path("bearer");
        let _ = std::fs::remove_file(&path);
        let auth = r#"{"authorization":"Bearer token123"}"#;
        let n = write_cookies_file(auth, &path).unwrap();
        assert_eq!(n, 0);
        assert!(!path.exists(), "no file should be created for cookie-less auth");
    }

    #[test]
    fn write_cookies_file_rejects_unreadable_spec() {
        let path = temp_cookies_path("bad");
        assert!(write_cookies_file("/nonexistent/auth.json", &path).is_err());
    }

    #[test]
    fn write_cookies_file_decodes_percent_encoded_values() {
        let path = temp_cookies_path("encoded");
        // "sp a c e=v a l" encodes to "sp%20a%20c%20e=v%20a%20l"
        let auth = r#"{"cookie":"sp%20a%20c%20e=v%20a%20l"}"#;
        let n = write_cookies_file(auth, &path).unwrap();
        assert_eq!(n, 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("sp a c e"), "raw bytes must be restored: {text}");
        std::fs::remove_file(&path).ok();
    }
}

#[cfg(test)]
mod sidcc_tests {
    #[test]
    fn browser_auth_accepts_sidcc_cookie_shape() {
        let headers = std::collections::HashMap::from([(
            "cookie".to_string(),
            "SIDCC=a1; __Secure-1PSIDCC=b2; __Secure-3PSIDCC=c3; __Secure-YNID=d4".to_string(),
        )]);
        let b = super::browser_auth_from_headers(&headers).expect("sidcc cookie must yield browser auth");
        assert_eq!(b.sapisid, "c3");
        assert_eq!(b.sapisid_1p.as_deref(), Some("b2"));
        assert_eq!(b.sapisid_3p.as_deref(), Some("c3"));
    }

    #[test]
    fn bare_and_no_sapisid_shapes_rejected() {
        let headers = std::collections::HashMap::from([("cookie".to_string(), "foo=bar; baz=quux".to_string())]);
        assert!(super::browser_auth_from_headers(&headers).is_none());
    }
}
