//! Endpoints — search and watch only (Phase 9 scope). Ports of the reference
//! mixins `search.py` / `watch.py` request bodies.
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

use crate::ytm::client::YtmClient;
use crate::ytm::YtmError;

/// Reference filter and scope names (mixins/search.py).
const FILTERS: [&str; 10] = [
    "albums", "artists", "playlists", "community_playlists", "featured_playlists",
    "songs", "videos", "profiles", "podcasts", "episodes",
];
const SCOPES: [&str; 2] = ["library", "uploads"];

/// The search params string (parsers/search.py :: get_search_params) —
/// delegated to the canonical parser implementation.
fn search_params(filter: Option<&str>, scope: Option<&str>, ignore_spelling: bool) -> Option<String> {
    crate::ytm::parse::search::get_search_params(filter, scope, ignore_spelling)
}

/// Build the search request body (filter/scope/ignore_spelling semantics).
pub fn search_body(query: &str, filter: Option<&str>, scope: Option<&str>, ignore_spelling: bool) -> Result<Value, YtmError> {
    if let Some(f) = filter {
        if !FILTERS.contains(&f) {
            return Err(YtmError::Parse(format!("Invalid search filter: {f}")));
        }
    }
    if let Some(s) = scope {
        if !SCOPES.contains(&s) {
            return Err(YtmError::Parse(format!("Invalid search scope: {s}")));
        }
    }
    if scope == Some("uploads") && filter.is_some() {
        return Err(YtmError::Parse(
            "Searching uploads does not support a filter".to_string(),
        ));
    }
    if scope == Some("library")
        && matches!(filter, Some("community_playlists") | Some("featured_playlists"))
    {
        return Err(YtmError::Parse(
            "Filters cannot be set when searching library".to_string(),
        ));
    }
    let mut body = serde_json::json!({"query": query});
    if let Some(params) = search_params(filter, scope, ignore_spelling) {
        body["params"] = Value::String(params);
    }
    Ok(body)
}

/// Run a search against `<client>` and return the raw JSON response.
pub fn search(
    client: &YtmClient,
    query: &str,
    filter: Option<&str>,
    scope: Option<&str>,
    ignore_spelling: bool,
) -> Result<Value, YtmError> {
    let body = search_body(query, filter, scope, ignore_spelling)?;
    client.post("search", &body, None)
}

/// Fetch one album's browse response (`browseId`) — header + tracks.
/// Same request shape the indexer uses for browse (`browse`, `{"browseId": ...}`).
pub fn get_album(client: &YtmClient, browse_id: &str) -> Result<Value, YtmError> {
    let body = serde_json::json!({ "browseId": browse_id });
    client.post("browse", &body, None)
}

/// Build the watch request body (`next` endpoint; videoId/playlistId).
pub fn watch_body(video_id: Option<&str>, playlist_id: Option<&str>, shuffle: bool, radio: bool) -> Result<Value, YtmError> {
    if video_id.is_none() && playlist_id.is_none() {
        return Err(YtmError::Parse(
            "A videoId or playlistId must be provided".to_string(),
        ));
    }
    let mut body = serde_json::json!({
        "enablePersistentPlaylistPanel": true,
        "isAudioOnly": true,
        "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
    });
    let mut playlist_id = playlist_id.map(|p| p.to_string());
    if let Some(video_id) = video_id {
        body["videoId"] = Value::String(video_id.to_string());
        if playlist_id.is_none() {
            playlist_id = Some(format!("RDAMVM{video_id}"));
        }
        if !radio && !shuffle {
            body["watchEndpointMusicSupportedConfigs"] = serde_json::json!({
                "watchEndpointMusicConfig": {
                    "hasPersistentPlaylistPanel": true,
                    "musicVideoType": "MUSIC_VIDEO_TYPE_ATV",
                }
            });
        }
    }
    if let Some(playlist_id) = playlist_id {
        // validate_playlist_id: VL prefixes are stripped.
        let validated = playlist_id.strip_prefix("VL").unwrap_or(&playlist_id).to_string();
        body["playlistId"] = Value::String(validated);
        if shuffle {
            body["params"] = Value::String("wAEB8gECKAE%3D".to_string());
        }
    }
    if radio {
        body["params"] = Value::String("wAEB".to_string());
    }
    Ok(body)
}

/// Run a watch request against `<client>` and return the raw JSON response.
pub fn watch(
    client: &YtmClient,
    video_id: Option<&str>,
    playlist_id: Option<&str>,
    radio: bool,
    shuffle: bool,
) -> Result<Value, YtmError> {
    let body = watch_body(video_id, playlist_id, shuffle, radio)?;
    client.post("next", &body, None)
}

/// `get_song` — the documented `player` endpoint call for a video id,
/// keeping only the documented response keys (`videoDetails`,
/// `playabilityStatus`, `streamingData`, `microformat`, `playbackTracking`).
pub fn get_song(
    client: &YtmClient,
    video_id: &str,
) -> Result<Value, YtmError> {
    // Days since the epoch, minus one (matches the reference's
    // `get_datestamp() - 1`). Live URLs are not replayed here.
    let days = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default())
    .as_secs()
        / 86_400;
    let params = serde_json::json!({
        "playbackContext": {
            "contentPlaybackContext": {"signatureTimestamp": days.saturating_sub(1)}
        },
        "video_id": video_id,
    });
    let response = client.post("player", &params, None)?;
    const KEEP: [&str; 5] = ["videoDetails", "playabilityStatus", "streamingData", "microformat", "playbackTracking"];
    let mut kept = serde_json::Map::new();
    if let Some(obj) = response.as_object() {
        for (k, v) in obj {
            if KEEP.contains(&k.as_str()) {
                kept.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(Value::Object(kept))
}

/// History ping — GET the track's documented `videostatsPlaybackUrl` with
/// the documented parameters (`ver=2`, `c=WEB_REMIX`, `cpn=<16-char>`). A 204/200
/// through the transport is a success. The `cpn` parameter is caller-supplied
/// so tests can fix it; production passes `auth::random_cpn()`.
pub fn history_ping(client: &YtmClient, song: &Value, cpn: &str) -> Result<(), YtmError> {
    let base_url = crate::ytm::nav::nav(
        song,
        &[
            crate::ytm::nav::P::K("playbackTracking"),
            crate::ytm::nav::P::K("videostatsPlaybackUrl"),
            crate::ytm::nav::P::K("baseUrl"),
        ],
        true,
    )
    .and_then(|u| u.as_str())
    .map(|s| s.to_string())
    .ok_or_else(|| {
        YtmError::Parse("song is missing playbackTracking.videostatsPlaybackUrl.baseUrl".to_string())
    })?;
    let params = serde_json::json!({"ver": 2, "c": "WEB_REMIX", "cpn": cpn});
    client.get(&base_url, &params)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    type Recorded = (YtmClient, std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>);

    #[test]
    fn history_ping_builds_documented_url_and_params() {
        let log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log2 = log.clone();
        struct Recorder {
            log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        }
        impl crate::ytm::client::Transport for Recorder {
            fn post(&self, _endpoint: &str, _body: &Value, _params: Option<&str>) -> Result<Value, YtmError> {
                panic!("post not supported");
            }
            fn get(&self, url: &str, params: &Value) -> Result<Value, YtmError> {
                self.log.lock().unwrap().push((url.to_string(), params.clone()));
                Ok(Value::Null)
            }
        }
        let client = YtmClient::with_transport(Box::new(Recorder { log: log2 }));
        let song = json!({
            "playbackTracking": {
                "videostatsPlaybackUrl": {
                    "baseUrl": "https://www.youtube.com/youtubei/v1/player?key=X&context=y"
                }
            }
        });
        history_ping(&client, &song, "CPN-FIXED").unwrap();
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "https://www.youtube.com/youtubei/v1/player?key=X&context=y");
        assert_eq!(calls[0].1["ver"], 2);
        assert_eq!(calls[0].1["c"], "WEB_REMIX");
        assert_eq!(calls[0].1["cpn"], "CPN-FIXED");
    }

    #[test]
    fn history_ping_requires_playback_url() {
        let log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log2 = log.clone();
        struct Recorder {
            log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        }
        impl crate::ytm::client::Transport for Recorder {
            fn post(&self, _endpoint: &str, _body: &Value, _params: Option<&str>) -> Result<Value, YtmError> {
                panic!("post not supported");
            }
            fn get(&self, _url: &str, _params: &Value) -> Result<Value, YtmError> {
                Ok(Value::Null)
            }
        }
        let client = YtmClient::with_transport(Box::new(Recorder { log: log2 }));
        let err = history_ping(&client, &json!({}), "CPN");
        assert!(err.is_err());
    }

    fn fake() -> Recorded {
        let log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log2 = log.clone();
        struct Recorder {
            log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        }
        impl crate::ytm::client::Transport for Recorder {
            fn post(&self, endpoint: &str, body: &Value, _params: Option<&str>) -> Result<Value, YtmError> {
                self.log.lock().unwrap().push((endpoint.to_string(), body.clone()));
                Ok(json!({"contents": [{"musicShelfRenderer": {"contents": []}}]}))
            }
        }
        let client = YtmClient::with_transport(Box::new(Recorder { log: log2 }));
        (client, log)
    }

    #[test]
    fn search_body_requires_a_query_and_builds_body() {
        let body = search_body("Wonderwall", Some("songs"), None, false).unwrap();
        assert_eq!(body["query"], "Wonderwall");
        assert!(body.get("params").is_some(), "search params must be present for a filter");
    }

    #[test]
    fn search_rejects_invalid_filter_and_scope() {
        let err = search_body("q", Some("bogus"), None, false);
        assert!(err.is_err());
        let err = search_body("q", None, Some("bogus"), false);
        assert!(err.is_err());
        let err = search_body("q", Some("songs"), Some("uploads"), false);
        assert!(err.is_err(), "uploads scope cannot take a filter");
        let err = search_body("q", Some("community_playlists"), Some("library"), false);
        assert!(err.is_err(), "community_playlists cannot be set when searching library");
    }

    #[test]
    fn watch_body_requires_video_or_playlist_id() {
        let err = watch_body(None, None, false, false);
        assert!(err.is_err());
        // videoId-only: implies a radio playlistId
        let body = watch_body(Some("vid123"), None, false, false).unwrap();
        assert_eq!(body["videoId"], "vid123");
        assert_eq!(body["playlistId"], "RDAMVMvid123");
        assert!(body.get("watchEndpointMusicSupportedConfigs").is_some());
    }

    #[test]
    fn search_sends_to_search_endpoint() {
        let (client, log) = fake();
        let out = search(&client, "Wonderwall", Some("songs"), None, false).unwrap();
        assert_eq!(out["contents"][0]["musicShelfRenderer"]["contents"].as_array().unwrap().len(), 0);
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "search");
        assert_eq!(calls[0].1["query"], "Wonderwall");
    }

    #[test]
    fn get_song_sends_player_endpoint_with_signature_timestamp() {
        let (client, log) = fake();
        get_song(&client, "vid123").unwrap();
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "player");
        let body = &calls[0].1;
        assert_eq!(body["video_id"], "vid123");
        let ts = body["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"]
            .as_i64().unwrap();
        let days = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap()).as_secs() / 86_400;
        assert_eq!(ts, (days - 1) as i64);
    }

    #[test]
    fn get_song_forwards_documented_keys_only() {
        let log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log2 = log.clone();
        struct Recorder {
            log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        }
        impl crate::ytm::client::Transport for Recorder {
            fn post(&self, _endpoint: &str, _body: &Value, _params: Option<&str>) -> Result<Value, YtmError> {
                self.log.lock().unwrap().push(("player".to_string(), Value::Null));
                Ok(json!({
                    "videoDetails": {"title": "T"},
                    "playabilityStatus": {},
                    "streamingData": {},
                    "microformat": {},
                    "playbackTracking": {"videostatsPlaybackUrl": {"baseUrl": "https://x"}},
                    "unexpectedKey": {"drop": true}
                }))
            }
        }
        let client = YtmClient::with_transport(Box::new(Recorder { log: log2 }));
        let song = get_song(&client, "vid123").unwrap();
        assert_eq!(song["videoDetails"]["title"], "T");
        assert_eq!(song["playbackTracking"]["videostatsPlaybackUrl"]["baseUrl"], "https://x");
        assert!(song.get("unexpectedKey").is_none());
    }

    #[test]
    fn watch_sends_to_next_endpoint() {
        let (client, log) = fake();
        let out = watch(&client, Some("vid123"), None, false, false).unwrap();
        assert_eq!(out["contents"][0]["musicShelfRenderer"]["contents"].as_array().unwrap().len(), 0);
        let calls = log.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "next");
        assert_eq!(calls[0].1["videoId"], "vid123");
        assert_eq!(calls[0].1["playlistId"], "RDAMVMvid123");
    }
}
