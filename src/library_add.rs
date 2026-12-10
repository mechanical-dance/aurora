//! Writes to external music libraries (Apple Music's iCloud/web library
//! today).
//!
//! Kept deliberately small and per-library extensible: YouTube Music (via
//! its watch-history ping) or any other backend can be added later by
//! teaching this module how to "add", without touching the overlays or the
//! local library flow. One request = one POST; the verified route is
//! `POST /v1/me/library?ids[songs]=<id>` and `?ids[albums]=<id>` (both
//! verified 2026-12-10: 202 Accepted for items already in the library).
//!
//! This is a deliberate parallel to [`crate::lyrics`]: the user-owned
//! token (Keychain `media-user-token`) is read inside the worker thread, and
//! the web-player bearer token is refreshed on a 401/403 the same way the
//! lyrics path does it.

#[cfg(not(test))]
use std::path::PathBuf;
#[cfg(not(test))]
use std::sync::mpsc::{channel, Receiver};
#[cfg(not(test))]
use std::thread;

use crate::catalog::CatalogTransport;
#[cfg(not(test))]
use crate::catalog;

/// Which external library an add targets. Only Apple Music today; call
/// sites write against this enum so a second backend can be added without
/// touching them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalLibrary {
    /// The user's Apple Music iCloud/web library (amp-api.music.apple.com).
    AppleMusic,
}

impl ExternalLibrary {
    /// Human label used in status lines, titles and overlay notes.
    pub fn label(&self) -> &'static str {
        match self {
            ExternalLibrary::AppleMusic => "Apple Music",
        }
    }
}

/// What kind of item the add targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddKind {
    Song,
    Album,
}

impl AddKind {
    /// The query-string type word for the library API.
    fn type_word(&self) -> &'static str {
        match self {
            AddKind::Song => "songs",
            AddKind::Album => "albums",
        }
    }
}

/// One library-add request.
#[derive(Debug, Clone)]
pub struct Request {
    pub library: ExternalLibrary,
    pub kind: AddKind,
    /// Catalog id (song or album) — the identity used by the library API.
    pub id: String,
    /// Display title for status/notes.
    pub label: String,
}

/// How the library reported the add.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// The library accepted the item (2xx; 202 "Accepted" for the verified
    /// route).
    Added,
    /// The add did not land; the message is honest about why.
    Failed(String),
}

/// The worker's single verdict for one request.
#[derive(Debug, Clone)]
pub enum Msg {
    Done {
        library: ExternalLibrary,
        kind: AddKind,
        label: String,
        outcome: Outcome,
    },
}

/// The URL for one library-add POST.
fn add_url(library: ExternalLibrary, kind: AddKind, id: &str) -> String {
    match library {
        ExternalLibrary::AppleMusic => format!(
            "https://amp-api.music.apple.com/v1/me/library?ids%5B{}%5D={}",
            kind.type_word(),
            crate::catalog::urlencode(id)
        ),
    }
}

/// Headers mirroring the lyrics path: the web-player bearer token rides in
/// `Authorization`, and the Keychain token rides in `media-user-token` and
/// `Cookie`.
fn headers_for(amp_token: &str, user_token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {}", amp_token)),
        ("Origin", "https://music.apple.com".to_string()),
        ("media-user-token", user_token.to_string()),
        ("Cookie", format!("media-user-token={}", user_token)),
        ("User-Agent", "Mozilla/5.0".to_string()),
    ]
}

/// One POST against the library route (no retries, no token refresh — the
/// worker owns those). `headers` are already resolved.
fn add_once(transport: &dyn CatalogTransport, url: &str, headers: &[(&'static str, String)]) -> Outcome {
    let headers_ref: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    match transport.post(url, &headers_ref) {
        Ok(result) => match result.status {
            200..=299 => Outcome::Added,
            401 | 403 => Outcome::Failed("apple token expired — : set-apple-token".to_string()),
            429 => Outcome::Failed(
                "Apple Music rate-limited this request — try again later".to_string(),
            ),
            other => Outcome::Failed(format!("HTTP {other}")),
        },
        Err(e) => Outcome::Failed(format!("request failed: {e}")),
    }
}

/// The pure, testable core: resolve headers and do one POST.
pub(crate) fn outcome_for(
    transport: &dyn CatalogTransport,
    request: &Request,
    amp_token: &str,
    user_token: &str,
) -> Outcome {
    let url = add_url(request.library, request.kind, &request.id);
    let headers = headers_for(amp_token, user_token);
    add_once(transport, &url, &headers)
}

/// Run the add in a background thread. `db_path` is needed to refresh the
/// cached web-player token on a 401/403 (same flow as the lyrics path).
/// Not compiled in tests — app tests inject the receiver directly.
#[cfg(not(test))]
pub fn spawn(request: Request, db_path: PathBuf) -> Receiver<Msg> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let outcome = run(&catalog::CurlCatalogTransport, &db_path, &request);
        let _ = tx.send(Msg::Done {
            library: request.library,
            kind: request.kind,
            label: request.label,
            outcome,
        });
    });
    rx
}

/// Worker: resolve tokens (Keychain user token required; web bearer with a
/// single refresh retry) and report one verdict.
#[cfg(not(test))]
fn run(transport: &dyn CatalogTransport, db_path: &std::path::Path, request: &Request) -> Outcome {
    let Some(user_token) = catalog::apple_token() else {
        return Outcome::Failed(": set-apple-token".to_string());
    };

    // The web-player token rides in `Authorization`; read the cached one and
    // fall back to a fresh fetch (stored in meta) on a miss.
    let read_cached = || -> Option<String> {
        crate::db::Db::open(db_path)
            .ok()
            .and_then(|db| db.get_meta("amp_token"))
    };
    let mut amp_token = read_cached();
    if amp_token.is_none() {
        match catalog::fetch_amp_token(transport) {
            Ok(fresh) => {
                if let Ok(mut db) = crate::db::Db::open(db_path) {
                    let _ = db.set_meta("amp_token", &fresh);
                }
                amp_token = Some(fresh);
            }
            Err(_) => return Outcome::Failed("apple token expired — : set-apple-token".to_string()),
        }
    }

    for attempt in 0..2 {
        let Some(token) = amp_token.as_deref() else {
            return Outcome::Failed("apple token expired — : set-apple-token".to_string());
        };
        let outcome = outcome_for(transport, request, token, &user_token);
        let token_expired = matches!(&outcome, Outcome::Failed(m) if m.contains("token expired"));
        if token_expired && attempt == 0 {
            // 401/403 once — refresh the web token and retry exactly once.
            match catalog::fetch_amp_token(transport) {
                Ok(fresh) => {
                    if let Ok(mut db) = crate::db::Db::open(db_path) {
                        let _ = db.set_meta("amp_token", &fresh);
                    }
                    amp_token = Some(fresh);
                    continue;
                }
                Err(_) => {
                    return Outcome::Failed("apple token expired — : set-apple-token".to_string())
                }
            }
        }
        return outcome;
    }
    Outcome::Failed("apple token expired — : set-apple-token".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeTransport {
        status: u16,
        body: String,
        log: std::sync::Mutex<Vec<String>>,
    }

    impl CatalogTransport for FakeTransport {
        fn get_json(&self, _url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<crate::catalog::HttpResult> {
            unimplemented!("library_add never GETs")
        }
        fn post(&self, url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<crate::catalog::HttpResult> {
            self.log.lock().unwrap().push(url.to_string());
            Ok(crate::catalog::HttpResult {
                status: self.status,
                body: self.body.clone(),
            })
        }
    }

    fn request(kind: AddKind, id: &str) -> Request {
        Request {
            library: ExternalLibrary::AppleMusic,
            kind,
            id: id.to_string(),
            label: "Some Title".to_string(),
        }
    }

    #[test]
    fn request_label_is_display_only() {
        let req = Request {
            library: ExternalLibrary::AppleMusic,
            kind: AddKind::Song,
            id: "song-1".to_string(),
            label: "Some Title".to_string(),
        };
        assert_eq!(req.label, "Some Title");
    }

    #[test]
    fn url_carries_the_type_word_and_the_id() {
        let song = add_url(ExternalLibrary::AppleMusic, AddKind::Song, "1373339248");
        assert!(song.contains("ids%5Bsongs%5D="), "url: {song}");
        assert!(song.contains("1373339248"), "url: {song}");
        let album = add_url(ExternalLibrary::AppleMusic, AddKind::Album, "42");
        assert!(album.contains("ids%5Balbums%5D="), "url: {album}");
        assert!(album.contains("42"), "url: {album}");
    }

    #[test]
    fn url_escapes_the_id() {
        let url = add_url(ExternalLibrary::AppleMusic, AddKind::Song, "a b[c]");
        assert!(!url.contains("["), "id must be escaped: {url}");
        assert!(url.contains("a%20b%5Bc%5D"), "url: {url}");
    }

    #[test]
    fn headers_carry_the_bearer_and_the_cookie() {
        let h = headers_for("web-tok", "user-tok");
        let map: std::collections::HashMap<&str, &str> =
            h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(map.get("Authorization").copied(), Some("Bearer web-tok"));
        assert_eq!(map.get("media-user-token").copied(), Some("user-tok"));
        assert_eq!(map.get("Cookie").copied(), Some("media-user-token=user-tok"));
        assert_eq!(map.get("Origin").copied(), Some("https://music.apple.com"));
    }

    #[test]
    fn added_on_2xx() {
        let transport = FakeTransport { status: 202, body: String::new(), log: std::sync::Mutex::new(Vec::new()) };
        let outcome = outcome_for(&transport, &request(AddKind::Song, "1373339248"), "web", "user");
        assert!(matches!(outcome, Outcome::Added));
        let url = transport.log.lock().unwrap()[0].clone();
        assert!(url.contains("ids%5Bsongs%5D=1373339248"), "url: {url}");
    }

    #[test]
    fn album_add_targets_albums_type() {
        let transport = FakeTransport { status: 202, body: String::new(), log: std::sync::Mutex::new(Vec::new()) };
        let outcome = outcome_for(&transport, &request(AddKind::Album, "9"), "web", "user");
        assert!(matches!(outcome, Outcome::Added));
        let url = transport.log.lock().unwrap()[0].clone();
        assert!(url.contains("ids%5Balbums%5D=9"), "url: {url}");
    }

    #[test]
    fn token_expired_on_401_and_403() {
        for status in [401u16, 403] {
            let transport = FakeTransport { status, body: String::new(), log: std::sync::Mutex::new(Vec::new()) };
            let outcome = outcome_for(&transport, &request(AddKind::Song, "1"), "web", "user");
            assert!(matches!(&outcome, Outcome::Failed(m) if m.contains("token expired")));
        }
    }

    #[test]
    fn rate_limited_on_429() {
        let transport = FakeTransport { status: 429, body: String::new(), log: std::sync::Mutex::new(Vec::new()) };
        let outcome = outcome_for(&transport, &request(AddKind::Song, "1"), "web", "user");
        assert!(matches!(&outcome, Outcome::Failed(m) if m.contains("rate-limited")));
    }

    #[test]
    fn http_status_on_other_errors() {
        let transport = FakeTransport { status: 500, body: String::new(), log: std::sync::Mutex::new(Vec::new()) };
        let outcome = outcome_for(&transport, &request(AddKind::Song, "1"), "web", "user");
        assert!(matches!(&outcome, Outcome::Failed(m) if m.contains("500")));
    }
}
