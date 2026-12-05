//! Artist parser (N2). Description, related artists, watch playlists.

use serde_json::{Map, Value};

use crate::ytm::nav::{self, P};
use crate::ytm::parse::parse_description_runs;

/// The artist page's tab content: the raw contents array (singleColumn or
/// twoColumn layout). Empty when not found.
pub fn artist_results(response: &Value) -> Option<&Value> {
    let single = nav::nav(response, &[
        P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
        P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"),
    ], true);
    if single.is_some() {
        return single;
    }
    nav::nav(response, &[
        P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
        P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"),
    ], true)
}

/// Description/descriptionRuns/views for an artist page (browsing.py
/// get_artist). Only the fields the parsers can fill are present.
pub fn parse_artist_description(response: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("description".into(), Value::Null);
    out.insert("descriptionRuns".into(), Value::Array(Vec::new()));
    out.insert("views".into(), Value::Null);

    let Some(results) = artist_results(response) else { return out };
    let Some(contents) = results.as_array() else { return out };

    let description_shelf = contents
        .iter()
        .find_map(|item| item.get("musicDescriptionShelfRenderer"));

    let Some(shelf) = description_shelf else { return out };
    let runs = nav::nav(shelf, &nav::DESCRIPTION_RUN_LIST, true).cloned();
    let (description, description_runs) = parse_description_runs(runs.as_ref());
    out.insert("description".into(), Value::String(description));
    out.insert("descriptionRuns".into(), Value::Array(description_runs));
    if let Some(text) = shelf
        .get("subheader")
        .and_then(|s| s.get("runs"))
        .and_then(|r| r.as_array())
        .and_then(|r| r.first())
        .and_then(|r| r.get("text"))
        .and_then(|t| t.as_str())
    {
        out.insert("views".into(), Value::String(text.to_string()));
    }
    out
}

/// Related artist grid item (browsing.py parse_related_artist): title,
/// browseId, subscribers (first word of the subtitle), thumbnails.
pub fn parse_related_artist(data: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let title = nav::nav(data, &nav::TITLE_TEXT, true)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    out.insert("title".into(), title.map(Value::String).unwrap_or(Value::Null));
    let browse_id = nav::nav(
        data,
        &[
            P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"),
            P::K("browseEndpoint"), P::K("browseId"),
        ],
        true,
    )
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());
    out.insert("browseId".into(), browse_id.map(Value::String).unwrap_or(Value::Null));
    let subscribers = nav::nav(data, &nav::SUBTITLE, true)
        .and_then(|v| v.as_str())
        .and_then(|s| s.split(' ').next())
        .map(|s| s.to_string());
    out.insert("subscribers".into(), subscribers.map(Value::String).unwrap_or(Value::Null));
    out.insert(
        "thumbnails".into(),
        nav::nav(data, &nav::THUMBNAIL_RENDERER, true).cloned().unwrap_or(Value::Null),
    );
    out
}

/// Watch-playlist grid item (browsing.py parse_watch_playlist): title,
/// playlistId, thumbnails.
pub fn parse_watch_playlist(data: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        "title".into(),
        nav::nav(data, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "playlistId".into(),
        nav::nav(
            data,
            &[
                P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"),
                P::K("watchPlaylistEndpoint"), P::K("playlistId"),
            ],
            true,
        )
        .cloned()
        .unwrap_or(Value::Null),
    );
    out.insert(
        "thumbnails".into(),
        nav::nav(data, &nav::THUMBNAIL_RENDERER, true).cloned().unwrap_or(Value::Null),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_fixture(name: &str) -> Value {
        let path = format!("tests/ytm/{}", name);
        let text = std::fs::read_to_string(&path).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn artist_description_matches_golden_artist1() {
        let doc = read_fixture("2026_05_get_artist1.json");
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string("tests/ytm/expected_output/2026_05_get_artist1.json")
                .unwrap(),
        )
        .unwrap();
        let result = parse_artist_description(&doc);
        assert_eq!(result["description"], expected["description"], "description");
        assert_eq!(result["descriptionRuns"], expected["descriptionRuns"], "descriptionRuns");
    }

    #[test]
    fn artist_description_matches_golden_artist2() {
        let doc = read_fixture("2026_05_get_artist2.json");
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string("tests/ytm/expected_output/2026_05_get_artist2.json")
                .unwrap(),
        )
        .unwrap();
        let result = parse_artist_description(&doc);
        assert_eq!(result["description"], expected["description"], "description");
        assert_eq!(result["descriptionRuns"], expected["descriptionRuns"], "descriptionRuns");
    }

    #[test]
    fn artist_description_matches_golden_hashtag() {
        let doc = read_fixture("2026_07_get_artist_hashtag.json");
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string("tests/ytm/expected_output/2026_07_get_artist_hashtag.json")
                .unwrap(),
        )
        .unwrap();
        let result = parse_artist_description(&doc);
        assert_eq!(result["description"], expected["description"], "description");
        assert_eq!(result["descriptionRuns"], expected["descriptionRuns"], "descriptionRuns");
    }

    #[test]
    fn watch_playlist_grid_item_parses() {
        let data = serde_json::json!({
            "title": {"runs": [
                {"text": "Top Songs", "navigationEndpoint": {"watchPlaylistEndpoint": {"playlistId": "VLPL123"}}}
            ]},
            "thumbnailRenderer": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                {"url": "https://img/1", "width": 226, "height": 226}
            ]}}}
        });
        let parsed = parse_watch_playlist(&data);
        assert_eq!(parsed["title"], "Top Songs");
        assert_eq!(parsed["playlistId"], "VLPL123");
        assert_eq!(parsed["thumbnails"][0]["url"], "https://img/1");
    }

    #[test]
    fn related_artist_grid_item_parses() {
        let data = serde_json::json!({
            "title": {"runs": [
                {"text": "The Verve", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCt2KxZpY5D__kapeQ8cauQw"}}}
            ]},
            "subtitle": {"runs": [{"text": "450K subscribers"}]},
            "thumbnailRenderer": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                {"url": "https://img/2", "width": 60, "height": 60}
            ]}}}
        });
        let parsed = parse_related_artist(&data);
        assert_eq!(parsed["title"], "The Verve");
        assert_eq!(parsed["browseId"], "UCt2KxZpY5D__kapeQ8cauQw");
        assert_eq!(parsed["subscribers"], "450K");
        assert_eq!(parsed["thumbnails"][0]["url"], "https://img/2");
    }
}
