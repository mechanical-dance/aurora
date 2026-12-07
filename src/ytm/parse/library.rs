//! Library parsers (N2): songs, albums, artists.

use serde_json::{Map, Value};

use crate::ytm::nav::{self, P};
use crate::ytm::parse::album::parse_albums;
use crate::ytm::parse::playlist::parse_playlist_items;
use crate::ytm::parse::{find_object_by_key, get_item_text, parse_menu_playlists};

/// Internal empty contents marker for methods that yielded nothing.
fn empty_object() -> Map<String, Value> {
    Map::new()
}

/// Find the library contents renderer in a library page response.
/// `renderer` is either `"gridRenderer"` or `"musicShelfRenderer"`.
/// Returns the renderer object (owned).
pub fn get_library_contents(response: &Value, renderer: &'static str) -> Option<Value> {
    let single_column_tab_path: Vec<P> = vec![
        P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
        P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"),
    ];
    if let Some(section) = nav::nav(response, &single_column_tab_path, true) {
        let contents = section.as_array()?;
        if let Some(results) = find_object_by_key(contents, "itemSectionRenderer") {
            // itemSectionRenderer is the first section; the grid/shelf is
            // nested one level deeper.
            return nav::nav(
                results,
                &[
                    P::K("itemSectionRenderer"), P::K("contents"), P::I(0), P::K(renderer),
                ],
                true,
            )
            .cloned();
        }
        let path: Vec<P> = vec![
            P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
            P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"),
            P::I(0), P::K(renderer),
        ];
        return nav::nav(response, &path, true).cloned();
    }

    // Empty library or uploads: no tab content; read the right tab by tab count.
    let num_tabs = nav::nav(
        response,
        &[P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs")],
        true,
    )
    .and_then(|t| t.as_array())
    .map(|a| a.len())
    .unwrap_or(0);
    let library_tab_index = if num_tabs < 3 { 1usize } else { 2usize };
    let path: Vec<P> = vec![
        P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs"),
        P::I(library_tab_index), P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"),
        P::K("contents"), P::I(0), P::K(renderer),
    ];
    nav::nav(response, &path, true).cloned()
}

/// Remove the random mix that conditionally appears at the start of a
/// library songs shelf (`results["contents"][0]`). Mutates `contents` in place.
pub fn pop_songs_random_mix(contents: &mut Vec<Value>) {
    if contents.len() >= 2 {
        contents.remove(0);
    }
}

/// Parse the library artists list.
pub fn parse_artists(results: &[Value], uploaded: bool) -> Vec<Value> {
    let mut artists = Vec::new();
    for result in results {
        let Some(data) = result.get("musicResponsiveListItemRenderer") else { continue };
        let mut artist = Map::new();
        artist.insert(
            "browseId".into(),
            nav::nav(data, &[P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")], true)
                .cloned()
                .unwrap_or(Value::Null),
        );
        let artist_text = get_item_text(data, 0, 0, false);
        artist.insert("artist".into(), artist_text.map(Value::String).unwrap_or(Value::Null));
        let page_type = nav::nav(data, &[
            P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseEndpointContextSupportedConfigs"),
            P::K("browseEndpointContextMusicConfig"), P::K("pageType"),
        ], true)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
        if page_type.as_deref() == Some("MUSIC_PAGE_TYPE_USER_CHANNEL") {
            artist.insert("type".into(), Value::String("channel".into()));
        } else if page_type.as_deref() == Some("MUSIC_PAGE_TYPE_ARTIST") {
            artist.insert("type".into(), Value::String("artist".into()));
        }
        parse_menu_playlists(data, &mut artist);
        if uploaded {
            if let Some(text) = get_item_text(data, 1, 0, false) {
                artist.insert(
                    "songs".into(),
                    Value::String(text.split(' ').next().unwrap_or("").to_string()),
                );
            }
        } else if let Some(subtitle) = get_item_text(data, 1, 0, false) {
            artist.insert(
                "subscribers".into(),
                Value::String(subtitle.split(' ').next().unwrap_or("").to_string()),
            );
        }
        artist.insert(
            "thumbnails".into(),
            nav::nav(data, &nav::THUMBNAILS, true).cloned().unwrap_or(Value::Null),
        );
        artists.push(Value::Object(artist));
    }
    artists
}

/// Parse the library albums list (grid).
pub fn parse_library_albums(response: &Value) -> Vec<Value> {
    let Some(mut results) = get_library_contents(response, "gridRenderer") else { return Vec::new() };
    let Some(items) = results.get("items").cloned().map(|i| i.as_array().cloned().unwrap_or_default()) else { return Vec::new() };
    let _ = &mut results;
    parse_albums(&items)
}

/// Parse the library artists list (music shelf).
pub fn parse_library_artists(response: &Value) -> Vec<Value> {
    let Some(results) = get_library_contents(response, "musicShelfRenderer") else { return Vec::new() };
    let Some(contents) = results.get("contents").cloned().map(|c| c.as_array().cloned().unwrap_or_default()) else { return Vec::new() };
    parse_artists(&contents, false)
}

/// Parse the library songs list (music shelf). Returns
/// `{"results": <raw contents object>, "parsed": [...]}`.
/// Track credits (A2): (channel_id, name) pairs in the song's position
/// order. Artists without a channel id are kept with an empty id so the
/// caller can still record the name.
pub fn track_artist_credits(song: &Value) -> Vec<(String, String)> {
    song.get("artists")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
                    if name.is_empty() { return None; }
                    let id = a.get("id").and_then(|i| i.as_str()).unwrap_or("").to_string();
                    Some((id, name))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_library_songs(response: &Value) -> Map<String, Value> {
    let Some(mut results) = get_library_contents(response, "musicShelfRenderer") else {
        let mut out = empty_object();
        out.insert("results".into(), Value::Null);
        out.insert("parsed".into(), Value::Null);
        return out;
    };
    if let Some(contents) = results.get_mut("contents").and_then(|c| c.as_array_mut()) {
        pop_songs_random_mix(contents);
    }
    let contents = results.get("contents").cloned().unwrap_or(Value::Array(Vec::new()));
    let contents = contents.as_array().cloned().unwrap_or_default();
    let mut parsed = parse_playlist_items(&contents, false, false);
    parsed.shrink_to_fit();
    let mut out = Map::new();
    out.insert("results".into(), results);
    out.insert("parsed".into(), Value::Array(parsed));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_artist_credits_keeps_ids_in_order() {
        let song = serde_json::json!({
            "artists": [
                {"name": "Artist One", "id": "UC111"},
                {"name": "Artist Two", "id": "UC222"},
                {"name": "", "id": "UC333"},
                {"name": "Unlinked", "id": null},
            ]
        });
        let credits = track_artist_credits(&song);
        assert_eq!(credits, vec![
            ("UC111".to_string(), "Artist One".to_string()),
            ("UC222".to_string(), "Artist Two".to_string()),
            ("".to_string(), "Unlinked".to_string()),
        ]);
    }

    #[test]
    fn track_artist_credits_empty_without_artists() {
        assert!(track_artist_credits(&serde_json::json!({})).is_empty());
        assert!(track_artist_credits(&serde_json::json!({"artists": null})).is_empty());
    }

    #[test]
    fn parse_artists_splits_songs_and_subscribers() {
        let data = serde_json::json!({
            "musicResponsiveListItemRenderer": {
                "title": {"runs": [
                    {"text": "Artist One", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartist1"}}}
                ]},
                "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartist1", "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ARTIST"}}}},
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                        {"text": "Artist One"}
                    ]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "1,234 subscribers"}]}}}
                ],
                "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [
                    {"url": "https://img/1", "width": 60, "height": 60}
                ]}}}
            }
        });
        let artists = parse_artists(&[data], false);
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0]["browseId"], "UCartist1");
        assert_eq!(artists[0]["artist"], "Artist One");
        assert_eq!(artists[0]["type"], "artist");
        assert_eq!(artists[0]["subscribers"], "1,234");
        assert_eq!(artists[0]["thumbnails"][0]["url"], "https://img/1");
    }

    #[test]
    fn parse_artists_uploaded_uses_songs_count() {
        let data = serde_json::json!({
            "musicResponsiveListItemRenderer": {
                "title": {"runs": [
                    {"text": "Artist Two", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartist2"}}}
                ]},
                "navigationEndpoint": {"browseEndpoint": {"browseId": "UCartist2", "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_USER_CHANNEL"}}}},
                "flexColumns": [
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                        {"text": "Artist Two"}
                    ]}}},
                    {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "42 songs"}]}}}
                ]
            }
        });
        let artists = parse_artists(&[data], true);
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0]["type"], "channel");
        assert_eq!(artists[0]["songs"], "42");
    }

    #[test]
    fn pop_random_mix_removes_first_item_when_at_least_two() {
        let mut contents = vec![serde_json::json!({"a": 1}), serde_json::json!({"b": 2})];
        pop_songs_random_mix(&mut contents);
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["b"], 2);
        let mut single = vec![serde_json::json!({"a": 1})];
        pop_songs_random_mix(&mut single);
        assert_eq!(single.len(), 1);
    }
}

/// Parse one page of playlist-grid items from the Liked Playlists browse
/// (`FEmusic_liked_playlists`) — a grid of `musicTwoRowItemRenderer` cards.
/// Returns one map per playlist: `playlist_id` (the VL+ID browse id),
/// `name` (title run text), `owner_name` and `track_count_hint` (the
/// trailing "N tracks"/"N songs" part of the subtitle, when present). The
/// "New playlist" card (no browse id) is skipped; malformed items are skipped.
pub fn parse_playlist_grid(items: &[Value]) -> Vec<serde_json::Map<String, Value>> {
    let mut out = Vec::new();
    for item in items {
        let Some(renderer) = item.get("musicTwoRowItemRenderer") else { continue };
        let Some(name) = nav::nav(renderer, &[P::K("title"), P::K("runs"), P::I(0), P::K("text")], true)
            .and_then(|t| t.as_str())
            .map(|s| s.trim().to_string())
        else { continue };
        if name.is_empty() { continue }
        let playlist_id = nav::nav(
            renderer,
            &[P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")],
            true,
        )
        .and_then(|id| id.as_str())
        .map(|s| s.to_string());
        let Some(playlist_id) = playlist_id else { continue };
        if playlist_id.is_empty() { continue }
        // The subtitle carries runs like "jenghis • 42 tracks"; split the
        // trailing track count and the owner for the status line.
        let subtitle_runs: Vec<&str> = nav::nav(renderer, &[P::K("subtitle"), P::K("runs")], true)
            .and_then(|r| r.as_array())
            .map(|arr| arr.iter().filter_map(|run| run.get("text").and_then(|t| t.as_str())).collect())
            .unwrap_or_default();
        let subtitle: String = subtitle_runs.join(" ").trim().to_string();
        let (owner, count_hint) = split_subtitle_count(&subtitle);
        let mut row = serde_json::Map::new();
        row.insert("playlist_id".into(), Value::String(playlist_id));
        row.insert("name".into(), Value::String(name));
        row.insert("owner".into(), Value::String(owner));
        if let Some(hint) = count_hint {
            row.insert("track_count_hint".into(), Value::String(hint));
        }
        out.push(row);
    }
    out
}

/// Split "<owner> • N tracks" into (owner, count) — the count is the run of
/// digits followed by "track"/"song". Anything else yields (full, None).
fn split_subtitle_count(subtitle: &str) -> (String, Option<String>) {
    let trimmed = subtitle.trim();
    if trimmed.is_empty() {
        return (String::new(), None);
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut count: Option<u64> = None;
    let mut owner_end: usize = words.len();
    for (i, w) in words.iter().enumerate() {
        let low = w.to_lowercase();
        if !matches!(low.as_str(), "track" | "tracks" | "song" | "songs") {
            continue;
        }
        // Scan backwards from the unit word (skipping bullets) for the count.
        let mut j = i;
        loop {
            if j == 0 {
                break;
            }
            j -= 1;
            let tok = words[j].to_lowercase();
            if tok == "•" || tok == "·" || tok == "|" {
                continue;
            }
            if let Ok(n) = tok.parse::<u64>() {
                count = Some(n);
                owner_end = j;
                break;
            }
            break;
        }
        if count.is_some() {
            break;
        }
    }
    let Some(n) = count else {
        return (trimmed.to_string(), None);
    };
    let owner = words[..owner_end]
        .join(" ")
        .trim_end_matches(['•', '·', '|', ' '])
        .trim()
        .to_string();
    (owner, Some(n.to_string()))
}

#[cfg(test)]
mod grid_tests {
    use super::*;
    use serde_json::json;

    fn playlist_item(name: &str, browse_id: &str, subtitle_runs: &[&str]) -> Value {
        json!({
            "musicTwoRowItemRenderer": {
                "aspectRatio": "MUSIC_TWO_ROW_ITEM_THUMBNAIL_ASPECT_RATIO_SQUARE",
                "navigationEndpoint": {
                    "browseEndpoint": {
                        "browseId": browse_id,
                        "browseEndpointContextSupportedConfigs": {
                            "browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_PLAYLIST"}
                        }
                    }
                },
                "subtitle": {"runs": subtitle_runs.iter().map(|t| json!({"text": t})).collect::<Vec<_>>()},
                "title": {"runs": [{"text": name}]}
            }
        })
    }

    #[test]
    fn parses_real_playlist_cards() {
        let items = vec![
            playlist_item("Liked Music", "VLLM", &["Auto playlist"]),
            playlist_item("Instrumental", "VLPLfVjBAwFU345jaEAB_lvoM5zaIFq9uhs-", &["jenghis", "•", "319 tracks"]),
            playlist_item("i like music", "VLPLW0mVJR-a6jA", &["S Kelly", "•", "14 tracks"]),
        ];
        let rows = parse_playlist_grid(&items);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["name"], "Liked Music");
        assert_eq!(rows[0]["playlist_id"], "VLLM");
        assert!(rows[0].get("track_count_hint").is_none());
        assert_eq!(rows[1]["name"], "Instrumental");
        assert_eq!(rows[1]["track_count_hint"], "319");
        assert_eq!(rows[1]["owner"], "jenghis");
        assert_eq!(rows[2]["track_count_hint"], "14");
        assert_eq!(rows[2]["owner"], "S Kelly");
    }

    #[test]
    fn skips_new_playlist_card_and_malformed_rows() {
        let items = vec![
            // "New playlist" card — no browseId.
            json!({"musicTwoRowItemRenderer": {
                "title": {"runs": [{"text": "New playlist"}]}
            }}),
            // Missing title.
            json!({"musicTwoRowItemRenderer": {
                "navigationEndpoint": {"browseEndpoint": {"browseId": "VLX"}}
            }}),
            playlist_item("Core", "VLPLfVjBAwFU3451HrIGEKoVA1kymZqZX9SL", &["jenghis", "•", "12 tracks"]),
        ];
        let rows = parse_playlist_grid(&items);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["name"], "Core");
    }
}
