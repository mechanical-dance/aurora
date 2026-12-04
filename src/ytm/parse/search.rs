//! Search parsers — port of ytmusicapi/parsers/search.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

/// The result types the reference recognizes (the `ALL_RESULT_TYPES` set).
pub const ALL_RESULT_TYPES: [&str; 9] =
    ["album", "artist", "playlist", "song", "video", "station", "profile", "podcast", "episode"];

/// The result types that can arrive as API responses ("single" and "ep" alias
/// to "song" and "episode").
pub const API_RESULT_TYPES: [&str; 11] =
    ["single", "ep", "album", "artist", "playlist", "song", "video", "station", "profile", "podcast", "episode"];

/// Normalize a localized result type to a known type. Falls back to "album".
pub fn get_search_result_type(result_type_local: Option<&str>, result_types_local: &[&str]) -> Option<String> {
    todo!()
}

/// Parse the "Top result" shelf.
pub fn parse_top_result(data: &Value, search_result_types: &[&str]) -> serde_json::Map<String, Value> {
    todo!()
}

/// Parse a single search result entry.
pub fn parse_search_result(data: &Value, result_type: Option<&str>, category: Option<&str>) -> serde_json::Map<String, Value> {
    todo!()
}

/// Parse a page of search result entries.
pub fn parse_search_results(results: &[Value], result_type: Option<&str>, category: Option<&str>) -> Vec<serde_json::Map<String, Value>> {
    todo!()
}

/// The `params` string the search endpoint expects; `None` when no filter/scope.
pub fn get_search_params(filter: Option<&str>, scope: Option<&str>, ignore_spelling: bool) -> Option<String> {
    todo!()
}

/// Parse the search suggestions response.
pub fn parse_search_suggestions(
    results: &Value,
    detailed_runs: bool,
) -> Vec<serde_json::Value> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn flex_result(text: &str) -> Value {
        json!({
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": text}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Artist"}]}}},
            ],
        })
    }

    #[test]
    fn result_type_falls_back_to_album() {
        assert_eq!(get_search_result_type(None, &ALL_RESULT_TYPES), None);
        assert_eq!(get_search_result_type(Some("song"), &ALL_RESULT_TYPES), Some("song".to_string()));
        assert_eq!(get_search_result_type(Some("video"), &ALL_RESULT_TYPES), Some("video".to_string()));
        // unknown types fall back to album
        assert_eq!(get_search_result_type(Some("bogus"), &ALL_RESULT_TYPES), Some("album".to_string()));
        // "single" is not an ALL_RESULT_TYPES entry, so it falls back to album
        assert_eq!(get_search_result_type(Some("single"), &API_RESULT_TYPES), Some("album".to_string()));
    }

    #[test]
    fn top_result_video_path() {
        let data = json!({
            "header": {"musicCardShelfHeaderBasicRenderer": {"title": {"runs": [{"text": "Top result"}]}}},
            "subtitle": {"runs": [{"text": "Video"}]},
            "onTap": {"watchEndpoint": {"videoId": "vU05Eksc_iM", "watchEndpointMusicSupportedConfigs": {"watchEndpointMusicConfig": {"musicVideoType": "VOD"}}}},
            "title": {"runs": [{"text": "Wonderwall"}]},
        });
        let out = parse_top_result(&data, &ALL_RESULT_TYPES);
        assert_eq!(out.get("category").unwrap(), "Top result");
        assert_eq!(out.get("resultType").unwrap(), "video");
        assert_eq!(out.get("videoId").unwrap(), "vU05Eksc_iM");
        assert_eq!(out.get("title").unwrap(), "Wonderwall");
    }

    #[test]
    fn search_params_match_reference_strings() {
        assert_eq!(get_search_params(None, None, false), None);
        assert_eq!(get_search_params(None, None, true), Some("EhGKAQ4IARABGAEgASgAOAFAAUICCAE%3D".to_string()));
        assert_eq!(get_search_params(Some("songs"), None, false), Some("EgWKAQIIAWoMEA4QChADEAQQCRAF".to_string()));
        assert_eq!(get_search_params(Some("songs"), None, true), Some("EgWKAQIIAUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D".to_string()));
        assert_eq!(get_search_params(None, Some("uploads"), false), Some("agIYAw%3D%3D".to_string()));
        assert_eq!(get_search_params(Some("playlists"), None, false), Some("Eg-KAQwIABAAGAAgACgBMABqChAEEAMQCRAFEAo%3D".to_string()));
        assert_eq!(get_search_params(Some("playlists"), None, true), Some("Eg-KAQwIABAAGAAgACgBMABCAggBagoQBBADEAkQBRAK".to_string()));
        assert_eq!(get_search_params(Some("featured_playlists"), None, false), Some("EgeKAQQoADgBagwQDhAKEAMQBBAJEAU%3D".to_string()));
        assert_eq!(get_search_params(Some("community_playlists"), None, false), Some("EgeKAQQoAEABagwQDhAKEAMQBBAJEAU%3D".to_string()));
        assert_eq!(get_search_params(Some("songs"), Some("library"), false), Some("EgWKAQIIAWoKEAUQCRADEAoYBA%3D%3D".to_string()));
        assert_eq!(get_search_params(None, Some("library"), false), Some("agIYBA%3D%3D".to_string()));
    }

    #[test]
    fn parse_search_result_defaults_available() {
        let data = flex_result("Song Title");
        let parsed = parse_search_result(&data, Some("song"), Some("Songs"));
        assert_eq!(parsed.get("isAvailable").unwrap(), true);
    }

    #[test]
    fn parse_search_result_grey_out_marks_unavailable() {
        let mut data = flex_result("Song Title");
        data.as_object_mut().unwrap().insert(
            "musicItemRendererDisplayPolicy".to_string(),
            json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"),
        );
        let parsed = parse_search_result(&data, Some("video"), Some("Videos"));
        assert_eq!(parsed.get("isAvailable").unwrap(), false);
        assert_eq!(parsed.get("category").unwrap(), "Videos");
    }

    #[test]
    fn parse_search_result_not_song_or_video_has_no_is_available() {
        let data = flex_result("Song Title");
        let parsed = parse_search_result(&data, Some("album"), Some("Albums"));
        assert!(parsed.get("isAvailable").is_none());
    }

    #[test]
    fn parse_search_results_parse_via_mrlir() {
        let entry = json!({
            "musicResponsiveListItemRenderer": flex_result("Wonderwall"),
        });
        let out = parse_search_results(&[entry], Some("song"), Some("Songs"));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].get("category").unwrap(), "Songs");
    }

    #[test]
    fn suggestions_plain_text() {
        let data = json!({
            "contents": [{
                "searchSuggestionsSectionRenderer": {
                    "contents": [
                        {
                            "searchSuggestionRenderer": {
                                "navigationEndpoint": {"searchEndpoint": {"query": "faded"}},
                                "suggestion": {"runs": [{"text": "fade", "bold": true}, {"text": "d"}]}
                            }
                        }
                    ]
                }
            }]
        });
        let out = parse_search_suggestions(&data, false);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0], "faded");
    }
}
