//! Live auth probe for the startup gate.
//!
//! The gate reports a side as missing only when a token is entirely absent
//! (no Keychain entry, unusable YTM spec) — that verdict is certain and
//! needs no network. This module verifies tokens that are *present*:
//!
//! - Apple: the Keychain `media-user-token` via the one read route that
//!   exercises it (the lyrics endpoint). A 2xx/404 proves the token works;
//!   a 401/403 after one bearer refresh proves it is dead; a network
//!   failure proves nothing and is reported as unknown.
//! - YTM: one bounded `browse` first-page request. A 200 proves the session
//!   reads; a 401/403 proves it is dead; anything else is unknown.
//!
//! Design: pure verdict-mapping cores are unit-tested with fakes; the
//! `spawn` worker wires the real transport and is the only non-test path.

#[cfg(not(test))]
use std::sync::mpsc::{channel, Receiver};
#[cfg(not(test))]
use std::thread;

/// Outcome for one probed side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The token answered a real request successfully.
    Alive,
    /// The token was rejected (401/403) — re-auth needed.
    Dead,
    /// The probe could not verify the token (offline, timeout, no catalog
    /// id to probe). Never claim a token is broken because the network is
    /// down — the caller must treat this as "unknown", not "dead".
    Unknown,
}

/// One-shot result for both sides (`None` = not probed).
#[derive(Debug, Clone)]
pub struct AuthProbeMsg {
    pub apple: Option<Verdict>,
    pub ytm: Option<Verdict>,
}

const APPLE_LYRICS_URL: &str =
    "https://amp-api.music.apple.com/v1/catalog/us/songs/{catalog_id}/lyrics?l=en-US";

/// Map one Apple lyrics response status to a verdict.
pub(crate) fn apple_status_to_verdict(status: u16) -> Verdict {
    match status {
        // Endpoint reached the service (no lyrics for this song is still a
        // worked token).
        200 | 404 => Verdict::Alive,
        401 | 403 => Verdict::Dead,
        _ => Verdict::Unknown,
    }
}

/// Probe the Apple user token. `read_cached` returns the cached web-player
/// bearer (if any); `refresh` re-fetches it on a 401/403 (the same flow as
/// the lyrics path) and returns the fresh one, or `None` on failure.
pub(crate) fn probe_apple(
    transport: &dyn crate::catalog::CatalogTransport,
    read_cached: &dyn Fn() -> Option<String>,
    refresh: &dyn Fn() -> Option<String>,
    catalog_id: &str,
    user_token: &str,
) -> Verdict {
    let url = APPLE_LYRICS_URL.replace("{catalog_id}", catalog_id);
    let mut amp_token = read_cached();
    if amp_token.is_none() {
        match crate::catalog::fetch_amp_token(transport) {
            Ok(fresh) => amp_token = Some(fresh),
            Err(_) => return Verdict::Unknown,
        }
    }
    for attempt in 0..2 {
        let headers: Vec<(&str, String)> = vec![
            ("Authorization", format!("Bearer {}", amp_token.as_deref().unwrap_or(""))),
            ("Origin", "https://music.apple.com".to_string()),
            ("media-user-token", user_token.to_string()),
            ("Cookie", format!("media-user-token={}", user_token)),
            ("User-Agent", "Mozilla/5.0".to_string()),
        ];
        let headers_ref: Vec<(&str, &str)> =
            headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        match transport.get_json(&url, &headers_ref) {
            Ok(r) => match apple_status_to_verdict(r.status) {
                // Refresh the web-player bearer once and retry — mirrors the
                // lyrics path's single retry.
                Verdict::Dead if attempt == 0 => {
                    let Some(fresh) = refresh() else {
                        return Verdict::Unknown;
                    };
                    amp_token = Some(fresh);
                    continue;
                }
                v => return v,
            },
            Err(_) => return Verdict::Unknown,
        }
    }
    Verdict::Unknown
}

/// Map a YTM browse result to a verdict. Only a confirmed auth rejection
/// counts as dead; everything else is inconclusive.
pub(crate) fn classify_ytm(result: &Result<serde_json::Value, crate::ytm::YtmError>) -> Verdict {
    match result {
        // A 200 only proves the endpoint answered — not that the session is
        // alive. Parse the body: a signed-in session returns a library list;
        // an expired one returns a login/error page that parses to zero songs.
        Ok(body) => {
            let songs = crate::ytm::parse::library::parse_library_songs(body)
                .get("parsed")
                .and_then(|p| p.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            if songs > 0 {
                Verdict::Alive
            } else {
                Verdict::Dead
            }
        }
        Err(crate::ytm::YtmError::Http {
            status: 401 | 403,
            ..
        }) => Verdict::Dead,
        Err(crate::ytm::YtmError::Auth(_)) => Verdict::Dead,
        Err(_) => Verdict::Unknown,
    }
}

/// Spawn the background probe. `apple_catalog_id` is `Some(id)` only when
/// the Apple side is actually present and a song with a catalog id exists;
/// otherwise the Apple side is reported as not probed. `ytm_spec` is `Some`
/// only when the YTM source is enabled and its spec parses.
#[cfg(not(test))]
pub fn spawn(
    db_path: std::path::PathBuf,
    apple_catalog_id: Option<String>,
    ytm_spec: Option<String>,
) -> Receiver<AuthProbeMsg> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let apple = apple_catalog_id.as_deref().and_then(|cid| {
            let user_token = crate::catalog::apple_token()?;
            let read_cached = || -> Option<String> {
                crate::db::Db::open(&db_path)
                    .ok()
                    .and_then(|db| db.get_meta("amp_token"))
            };
            let refresh = || -> Option<String> {
                crate::catalog::fetch_amp_token(&crate::catalog::CurlCatalogTransport).ok().inspect(|fresh| {
                    if let Ok(mut db) = crate::db::Db::open(&db_path) {
                        let _ = db.set_meta("amp_token", fresh);
                    }
                })
            };
            Some(probe_apple(
                &crate::catalog::CurlCatalogTransport,
                &read_cached,
                &refresh,
                cid,
                &user_token,
            ))
        });
        let ytm = ytm_spec.as_deref().map(|spec| {
            let client = crate::ytm::client::YtmClient::client_for_auth(Some(spec));
            let body = serde_json::json!({ "browseId": "FEmusic_liked_videos" });
            classify_ytm(&client.post("browse", &body, None))
        });
        let _ = tx.send(AuthProbeMsg { apple, ytm });
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogTransport, HttpResult};

    /// A transport that answers one fixed status for every call.
    struct OneShot(u16);

    impl CatalogTransport for OneShot {
        fn get_json(&self, _url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<HttpResult> {
            Ok(HttpResult { status: self.0, body: String::new() })
        }
        fn post(&self, url: &str, headers: &[(&str, &str)]) -> anyhow::Result<HttpResult> {
            self.get_json(url, headers)
        }
    }

    struct FailingTransport;

    impl CatalogTransport for FailingTransport {
        fn get_json(&self, _url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<HttpResult> {
            anyhow::bail!("network unreachable")
        }
        fn post(&self, _url: &str, _headers: &[(&str, &str)]) -> anyhow::Result<HttpResult> {
            anyhow::bail!("network unreachable")
        }
    }

    #[test]
    fn apple_200_is_alive() {
        let t = OneShot(200);
        let v = probe_apple(&t, &|| Some("bearer".to_string()), &|| None, "cid", "user-tok");
        assert_eq!(v, Verdict::Alive);
    }

    #[test]
    fn apple_404_is_alive_token_worked_endpoint_reached() {
        let t = OneShot(404);
        let v = probe_apple(&t, &|| Some("bearer".to_string()), &|| None, "cid", "user-tok");
        assert_eq!(v, Verdict::Alive);
    }

    #[test]
    fn apple_500_is_unknown_not_dead() {
        let t = OneShot(500);
        let v = probe_apple(&t, &|| Some("bearer".to_string()), &|| None, "cid", "user-tok");
        assert_eq!(v, Verdict::Unknown);
    }

    #[test]
    fn apple_transport_error_is_unknown() {
        let t = FailingTransport;
        let v = probe_apple(&t, &|| Some("bearer".to_string()), &|| None, "cid", "user-tok");
        assert_eq!(v, Verdict::Unknown);
    }

    #[test]
    fn apple_401_after_refresh_is_dead() {
        let t = OneShot(401);
        let v = probe_apple(
            &t,
            &|| Some("bearer".to_string()),
            &|| Some("fresh-bearer".to_string()),
            "cid",
            "user-tok",
        );
        assert_eq!(v, Verdict::Dead);
    }

    #[test]
    fn apple_401_with_failed_refresh_is_unknown() {
        let t = OneShot(401);
        let v = probe_apple(
            &t,
            &|| Some("bearer".to_string()),
            &|| None, // refresh failed
            "cid",
            "user-tok",
        );
        assert_eq!(v, Verdict::Unknown);
    }

    #[test]
    fn apple_status_mapping() {
        assert_eq!(apple_status_to_verdict(200), Verdict::Alive);
        assert_eq!(apple_status_to_verdict(404), Verdict::Alive);
        assert_eq!(apple_status_to_verdict(401), Verdict::Dead);
        assert_eq!(apple_status_to_verdict(403), Verdict::Dead);
        assert_eq!(apple_status_to_verdict(429), Verdict::Unknown);
        assert_eq!(apple_status_to_verdict(500), Verdict::Unknown);
    }

    #[test]
    fn ytm_ok_with_songs_is_alive() {
        // Signed-in shape: a musicShelfRenderer page parses to songs.
        let song = serde_json::json!({
            "musicResponsiveListItemRenderer": {
                "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": "Song", "navigationEndpoint": {"watchEndpoint": {"videoId": "v1"}}}
                ]}}}],
                "overlay": {"musicItemThumbnailOverlayRenderer": {"content": {
                    "musicPlayButtonRenderer": {"playNavigationEndpoint": {"watchEndpoint": {"videoId": "v1"}}}
                }}}
            }
        });
        let body = serde_json::json!({
            "contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{
                "tabRenderer": {"content": {"sectionListRenderer": {"contents": [
                    {"itemSectionRenderer": {"contents": [{"musicShelfRenderer": {"contents": [song]}}]}}
                ]}}}
            }]}}
        });
        let result = Ok::<serde_json::Value, crate::ytm::YtmError>(body);
        assert_eq!(classify_ytm(&result), Verdict::Alive);
    }

    #[test]
    fn ytm_ok_with_zero_songs_is_dead() {
        // Expired session: 200 but the login/error page parses to nothing.
        let result = Ok::<serde_json::Value, crate::ytm::YtmError>(serde_json::json!({"a": 1}));
        assert_eq!(classify_ytm(&result), Verdict::Dead);
    }

    #[test]
    fn ytm_401_403_auth_is_dead() {
        let e401 = Err::<serde_json::Value, crate::ytm::YtmError>(crate::ytm::YtmError::Http {
            status: 401,
            body: "x".to_string(),
        });
        let e403 = Err::<serde_json::Value, crate::ytm::YtmError>(crate::ytm::YtmError::Http {
            status: 403,
            body: "x".to_string(),
        });
        let eauth = Err::<serde_json::Value, crate::ytm::YtmError>(crate::ytm::YtmError::Auth("x".to_string()));
        assert_eq!(classify_ytm(&e401), Verdict::Dead);
        assert_eq!(classify_ytm(&e403), Verdict::Dead);
        assert_eq!(classify_ytm(&eauth), Verdict::Dead);
    }

    #[test]
    fn ytm_other_errors_are_unknown() {
        let etransport = Err::<serde_json::Value, crate::ytm::YtmError>(crate::ytm::YtmError::Transport("x".to_string()));
        let eparse = Err::<serde_json::Value, crate::ytm::YtmError>(crate::ytm::YtmError::Parse("x".to_string()));
        assert_eq!(classify_ytm(&etransport), Verdict::Unknown);
        assert_eq!(classify_ytm(&eparse), Verdict::Unknown);
    }
}
