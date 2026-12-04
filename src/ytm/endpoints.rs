//! Endpoints — search and watch only (Phase 9 scope). Ports of the reference
//! mixins `search.py` / `watch.py` request bodies.
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

use crate::ytm::client::YtmClient;
use crate::ytm::YtmError;

/// Build the search request body (filter/scope/ignore_spelling semantics).
pub fn search_body(query: &str, filter: Option<&str>, scope: Option<&str>, ignore_spelling: bool) -> Result<Value, YtmError> {
    todo!()
}

/// Run a search against `<client>` and return the raw JSON response.
pub fn search(
    client: &YtmClient,
    query: &str,
    filter: Option<&str>,
    scope: Option<&str>,
    ignore_spelling: bool,
) -> Result<Value, YtmError> {
    todo!()
}

/// Build the watch request body (`next` endpoint; videoId/playlistId).
pub fn watch_body(video_id: Option<&str>, playlist_id: Option<&str>, shuffle: bool, radio: bool) -> Result<Value, YtmError> {
    todo!()
}

/// Run a watch request against `<client>` and return the raw JSON response.
pub fn watch(
    client: &YtmClient,
    video_id: Option<&str>,
    playlist_id: Option<&str>,
    radio: bool,
    shuffle: bool,
) -> Result<Value, YtmError> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fake() -> (YtmClient, std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>) {
        let log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>> = Default::default();
        let log2 = log.clone();
        struct Recorder {
            log: std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
        }
        impl crate::ytm::client::Transport for Recorder {
            fn post(&self, endpoint: &str, body: &Value) -> Result<Value, YtmError> {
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
