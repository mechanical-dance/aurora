//! Album and single parsers — port of ytmusicapi/parsers/albums.py and the
//! `parse_album` / `parse_single` / `parse_albums` paths of parsers/browsing.py.
//!
//! `parse_album_header_2024` is the 2024-era (responsive-header) album header;
//! `parse_album_header` is the legacy `musicDetailHeaderRenderer` layout. The
//! top-level `album` assembly mirrors `get_album` in mixins/browsing.py, minus
//! network: `parse_album_tracks`, `parse_other_versions` and the
//! `parse_album(response)` composition.

use serde_json::{json, Map, Value};

use crate::ytm::nav::{self, P};
use crate::ytm::parse::song::{parse_like_status, parse_song_runs};
use crate::ytm::parse::{
    find_object_by_key, parse_artists_runs, parse_description_runs, parse_id_name,
    sum_total_duration, to_int,
};

/// `["description", "musicDescriptionShelfRenderer"]` — matches the reference
/// path `["description", *DESCRIPTION_SHELF]`.
const DESCRIPTION_SHELF: [P; 2] = [P::K("description"), P::K("musicDescriptionShelfRenderer")];
const SECTION_LIST_ITEM: [P; 2] = [P::K("sectionListRenderer"), P::K("contents")];
const HEADER_MUSIC_VISUAL: [P; 2] = [P::K("header"), P::K("musicVisualHeaderRenderer")];
const RESPONSIVE_HEADER: [P; 1] = [P::K("musicResponsiveHeaderRenderer")];
const MUSIC_SHELF: [P; 1] = [P::K("musicShelfRenderer")];

/// Parse every `parse_album`-able carousel item in `contents`, skipping
/// entries that don't match the expected renderer (`MTRIR`).
fn parse_content_list(contents: &[Value], key_renderer: &str, parse_fn: fn(&Value) -> Value) -> Vec<Value> {
    let mut out = Vec::new();
    for item in contents {
        let Some(data) = item.get(key_renderer) else { continue };
        out.push(parse_fn(data));
    }
    out
}

/// `parse_album_header` — legacy `musicDetailHeaderRenderer` layout.
pub fn parse_album_header(response: &Value) -> Map<String, Value> {
    let header = match nav::nav(response, &[P::K("header"), P::K("musicDetailHeaderRenderer")], true) {
        Some(h) => h,
        None => return Map::new(),
    };
    let mut album = Map::new();
    album.insert("title".into(), nav::nav(header, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null));
    album.insert("type".into(), nav::nav(header, &nav::SUBTITLE, true).cloned().unwrap_or(Value::Null));
    album.insert("thumbnails".into(), nav::nav(header, &nav::THUMBNAIL_CROPPED, true).cloned().unwrap_or(Value::Null));
    album.insert(
        "isExplicit".into(),
        Value::Bool(nav::nav(header, &nav::SUBTITLE_BADGE_LABEL, true).is_some()),
    );

    if let Some(description) = nav::nav(header, &[P::K("description"), P::K("runs")], true) {
        if let Some(text) = description
            .get(0)
            .and_then(|run| run.get("text").and_then(|t| t.as_str()))
        {
            album.insert("description".into(), Value::String(text.to_string()));
        }
    }

    if let Some(subtitle) = nav::nav(header, &nav::SUBTITLE_RUNS, true).and_then(|s| s.as_array()) {
        let info = parse_song_runs(subtitle.get(2..).unwrap_or(&[]), false);
        for (k, v) in info {
            album.insert(k, v);
        }
    }

    if let Some(second_subtitle) = nav::nav(header, &[P::K("secondSubtitle"), P::K("runs")], true).and_then(|r| r.as_array()) {
        if second_subtitle.len() > 1 {
            if let Some(text) = second_subtitle.first().and_then(|r| r.get("text").and_then(|t| t.as_str())) {
                if let Some(count) = to_int(text) {
                    album.insert("trackCount".into(), json!(count));
                }
            }
            if let Some(text) = second_subtitle.get(2).and_then(|r| r.get("text").and_then(|t| t.as_str())) {
                album.insert("duration".into(), Value::String(text.to_string()));
            }
        } else if let Some(text) = second_subtitle.first().and_then(|r| r.get("text").and_then(|t| t.as_str())) {
            album.insert("duration".into(), Value::String(text.to_string()));
        }
    }

    // add to library / uploaded
    if let Some(menu_items) = nav::nav(header, &nav::MENU, true) {
        if let Some(top_level) = menu_items.get("topLevelButtons").and_then(|t| t.as_array()) {
            if let Some(id) = nav::nav(
                &json!(top_level.first().cloned().unwrap_or(Value::Null)),
                &[P::K("buttonRenderer"), P::K("navigationEndpoint"), P::K("watchPlaylistEndpoint"), P::K("playlistId")],
                true,
            )
            .and_then(|v| v.as_str())
            {
                album.insert("audioPlaylistId".into(), Value::String(id.to_string()));
            } else if let Some(id) = nav::nav(
                &json!(top_level.first().cloned().unwrap_or(Value::Null)),
                &[P::K("buttonRenderer"), P::K("navigationEndpoint"), P::K("watchEndpoint"), P::K("playlistId")],
                true,
            )
            .and_then(|v| v.as_str())
            {
                album.insert("audioPlaylistId".into(), Value::String(id.to_string()));
            }
            if let Some(service) = nav::nav(
                &json!(top_level.get(1).cloned().unwrap_or(Value::Null)),
                &[P::K("buttonRenderer"), P::K("defaultServiceEndpoint")],
                true,
            ) {
                if let Some(like) = parse_like_status(service) {
                    album.insert("likeStatus".into(), Value::String(like));
                }
            }
        }
    }

    album
}

/// `parse_album_header_2024` — 2024-era responsive-header layout.
pub fn parse_album_header_2024(response: &Value) -> Map<String, Value> {
    let header = match nav::nav(
        response,
        &[
            P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
            P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"),
            P::I(0), P::K("musicResponsiveHeaderRenderer"),
        ],
        true,
    ) {
        Some(h) => h,
        None => return Map::new(),
    };
    let mut album = Map::new();
    album.insert("title".into(), nav::nav(header, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null));
    album.insert("type".into(), nav::nav(header, &nav::SUBTITLE, true).cloned().unwrap_or(Value::Null));
    album.insert("thumbnails".into(), nav::nav(header, &nav::THUMBNAILS, true).cloned().unwrap_or(Value::Null));
    album.insert(
        "isExplicit".into(),
        Value::Bool(nav::nav(header, &nav::SUBTITLE_BADGE_LABEL, true).is_some()),
    );

    let (description, description_runs) = parse_description_runs(nav::nav(
        header,
        &[P::K("description"), P::K("musicDescriptionShelfRenderer"), P::K("description"), P::K("runs")],
        true,
    ));
    album.insert("description".into(), Value::String(description));
    album.insert("descriptionRuns".into(), Value::Array(description_runs));

    if let Some(subtitle) = nav::nav(header, &nav::SUBTITLE_RUNS, true).and_then(|s| s.as_array()) {
        let mut info = parse_song_runs(subtitle.get(2..).unwrap_or(&[]), false);
        let strapline_runs = nav::nav(header, &[P::K("straplineTextOne"), P::K("runs")], true).and_then(|s| s.as_array());
        if let Some(runs) = strapline_runs {
            info.insert("artists".into(), Value::Array(parse_artists_runs(runs)));
        } else {
            info.insert("artists".into(), Value::Null);
        }
        for (k, v) in info {
            album.insert(k, v);
        }
    }

    if let Some(second_subtitle) = nav::nav(header, &[P::K("secondSubtitle"), P::K("runs")], true).and_then(|r| r.as_array()) {
        if second_subtitle.len() > 1 {
            if let Some(text) = second_subtitle.first().and_then(|r| r.get("text").and_then(|t| t.as_str())) {
                if let Some(count) = to_int(text) {
                    album.insert("trackCount".into(), json!(count));
                }
            }
            if let Some(text) = second_subtitle.get(2).and_then(|r| r.get("text").and_then(|t| t.as_str())) {
                album.insert("duration".into(), Value::String(text.to_string()));
            }
        } else if let Some(text) = second_subtitle.first().and_then(|r| r.get("text").and_then(|t| t.as_str())) {
            album.insert("duration".into(), Value::String(text.to_string()));
        }
    }

    // add to library / uploaded
    if let Some(buttons) = header.get("buttons").and_then(|b| b.as_array()) {
        if let Some(play_button) = find_object_by_key(buttons, "musicPlayButtonRenderer") {
            let play_navigation = nav::nav(play_button, &[P::K("musicPlayButtonRenderer"), P::K("playNavigationEndpoint")], true);
            if let Some(playlist_id) = play_navigation.and_then(|p| nav::nav(p, &[P::K("watchPlaylistEndpoint"), P::K("playlistId")], true)).and_then(|v| v.as_str()) {
                album.insert("audioPlaylistId".into(), Value::String(playlist_id.to_string()));
            } else if let Some(playlist_id) = play_navigation.and_then(|p| nav::nav(p, &[P::K("watchEndpoint"), P::K("playlistId")], true)).and_then(|v| v.as_str()) {
                album.insert("audioPlaylistId".into(), Value::String(playlist_id.to_string()));
            }
        }
        if let Some(toggle) = find_object_by_key(buttons, "toggleButtonRenderer") {
            if let Some(service) = nav::nav(
                toggle,
                &[P::K("toggleButtonRenderer"), P::K("defaultServiceEndpoint")],
                true,
            ) {
                if let Some(like) = parse_like_status(service) {
                    album.insert("likeStatus".into(), Value::String(like));
                } else {
                    album.insert("likeStatus".into(), Value::String("INDIFFERENT".to_string()));
                }
            } else {
                album.insert("likeStatus".into(), Value::String("INDIFFERENT".to_string()));
            }
        } else {
            album.insert("likeStatus".into(), Value::String("INDIFFERENT".to_string()));
        }
    } else {
        album.insert("likeStatus".into(), Value::String("INDIFFERENT".to_string()));
    }

    album
}

/// Shared `_parse_album_single_subtitle` — type/year from subtitle.
fn parse_album_single_subtitle(result: &Value, mut album_or_single: Map<String, Value>) -> Map<String, Value> {
    if let Some(type_or_year) = nav::nav(result, &nav::SUBTITLE, true).and_then(|t| t.as_str()) {
        if type_or_year.chars().all(|c| c.is_numeric()) && !type_or_year.is_empty() {
            album_or_single.insert("year".into(), Value::String(type_or_year.to_string()));
        } else {
            album_or_single.insert("type".into(), Value::String(type_or_year.to_string()));
            if let Some(year) = nav::nav(result, &nav::SUBTITLE2, true).and_then(|t| t.as_str()) {
                if year.chars().all(|c| c.is_numeric()) && !year.is_empty() {
                    album_or_single.insert("year".into(), Value::String(year.to_string()));
                }
            }
        }
    }
    album_or_single
}

/// `parse_album` — carousel item for an album.
pub fn parse_album(result: &Value) -> Value {
    let mut album = Map::new();
    album.insert("title".into(), nav::nav(result, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null));
    let mut artists = Vec::new();
    if let Some(subtitle_runs) = nav::nav(result, &[P::K("subtitle"), P::K("runs")], true).and_then(|s| s.as_array()) {
        for run in subtitle_runs {
            if run.get("navigationEndpoint").is_some() {
                if let Some((id, name)) = parse_id_name(Some(run)) {
                    artists.push(json!({"name": name, "id": id}));
                }
            }
        }
    }
    album.insert("artists".into(), Value::Array(artists));
    album.insert(
        "browseId".into(),
        nav::nav(
            result,
            &[P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")],
            true,
        )
        .cloned()
        .unwrap_or(Value::Null),
    );
    album.insert(
        "audioPlaylistId".into(),
        crate::ytm::parse::parse_album_playlistid_if_exists(nav::nav(
            result,
            &nav::THUMBNAIL_OVERLAY_NAVIGATION,
            true,
        ))
        .map(Value::String)
        .unwrap_or(Value::Null),
    );
    album.insert("thumbnails".into(), nav::nav(result, &nav::THUMBNAIL_RENDERER, true).cloned().unwrap_or(Value::Null));
    album.insert(
        "isExplicit".into(),
        Value::Bool(nav::nav(result, &nav::SUBTITLE_BADGE_LABEL, true).is_some()),
    );

    Value::Object(parse_album_single_subtitle(result, album))
}

/// `parse_single` — carousel item for a single / EP.
pub fn parse_single(result: &Value) -> Value {
    let mut single = Map::new();
    single.insert("title".into(), nav::nav(result, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null));
    single.insert(
        "browseId".into(),
        nav::nav(
            result,
            &[P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")],
            true,
        )
        .cloned()
        .unwrap_or(Value::Null),
    );
    single.insert("thumbnails".into(), nav::nav(result, &nav::THUMBNAIL_RENDERER, true).cloned().unwrap_or(Value::Null));

    Value::Object(parse_album_single_subtitle(result, single))
}

/// Parse tracks from the album's secondary-contents shelf (`musicShelfRenderer`).
pub fn parse_album_tracks(response: &Value) -> Vec<Value> {
    let results = nav::nav(
        response,
        &[
            P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("secondaryContents"),
            P::K("sectionListRenderer"), P::K("contents"), P::I(0), P::K("musicShelfRenderer"),
        ],
        true,
    );
    let Some(results) = results else { return Vec::new(); };
    let Some(contents) = results.get("contents").and_then(|c| c.as_array()) else { return Vec::new(); };
    crate::ytm::parse::playlist::parse_playlist_items(contents, true, false)
}

/// Parse the album's `other_versions` carousel from secondaryContents
/// (itemSize MEDIUM) and `related_recommendations` (itemSize SMALL).
pub fn parse_other_versions(response: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(carousels) = nav::nav(
        response,
        &[
            P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("secondaryContents"),
            P::K("sectionListRenderer"), P::K("contents"),
        ],
        true,
    )
    .and_then(|c| c.as_array())
    else { return out; };

    for section in carousels.iter().skip(1) {
        let Some(carousel) = nav::nav(section, &nav::CAROUSEL, true) else { continue };
        let item_size = carousel.get("itemSize").and_then(|s| s.as_str());
        let key = match item_size {
            Some("COLLECTION_STYLE_ITEM_SIZE_SMALL") => "related_recommendations",
            Some("COLLECTION_STYLE_ITEM_SIZE_MEDIUM") => "other_versions",
            _ => continue,
        };
        let Some(contents) = carousel.get("contents").and_then(|c| c.as_array()) else { continue };
        let items = parse_content_list(contents, "musicTwoRowItemRenderer", parse_album);
        out.insert(key.into(), Value::Array(items));
    }
    out
}

/// `get_album` (network-free): header + tracks + carousels + total duration.
pub fn parse_album_response(response: &Value) -> Value {
    let mut album = parse_album_header_2024(response);

    let mut tracks = parse_album_tracks(response);
    for i in 0..tracks.len() {
        if let Some(track) = tracks.get_mut(i).and_then(|t| t.as_object_mut()) {
            track.insert("album".into(), album.get("title").cloned().unwrap_or(Value::Null));
            if track.get("artists").map(|a| a.as_array().map(|arr| arr.is_empty()).unwrap_or(true)).unwrap_or(true) {
                if let Some(artists) = album.get("artists").cloned() {
                    track.insert("artists".into(), artists);
                }
            }
        }
    }
    album.insert("tracks".into(), Value::Array(tracks));

    for (key, value) in parse_other_versions(response) {
        album.insert(key, value);
    }

    let total = sum_total_duration(&Value::Object(album.clone()));
    album.insert("duration_seconds".into(), json!(total));

    Value::Object(album)
}

/// `parse_albums` — library grid albums (`MTRIR`).
pub fn parse_albums(results: &[Value]) -> Vec<Value> {
    let mut albums = Vec::new();
    for result in results {
        let Some(data) = result.get("musicTwoRowItemRenderer") else { continue };
        let mut album = Map::new();
        album.insert(
            "browseId".into(),
            nav::nav(
                data,
                &[P::K("title"), P::K("runs"), P::I(0), P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")],
                true,
            )
            .cloned()
            .unwrap_or(Value::Null),
        );
        album.insert(
            "playlistId".into(),
            nav::nav(data, &nav::MENU_PLAYLIST_ID, true).cloned().unwrap_or(Value::Null),
        );
        album.insert("title".into(), nav::nav(data, &nav::TITLE_TEXT, true).cloned().unwrap_or(Value::Null));
        album.insert("thumbnails".into(), nav::nav(data, &nav::THUMBNAIL_RENDERER, true).cloned().unwrap_or(Value::Null));

        if let Some(runs) = nav::nav(data, &[P::K("subtitle"), P::K("runs")], true).and_then(|r| r.as_array()) {
            album.insert("type".into(), nav::nav(data, &nav::SUBTITLE, true).cloned().unwrap_or(Value::Null));
            let mut info = parse_song_runs(runs.get(2..).unwrap_or(&[]), false);
            info.retain(|_, _| true);
            for (k, v) in info {
                album.entry(k.clone()).or_insert(v);
            }
        }
        albums.push(Value::Object(album));
    }
    albums
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_fixture(name: &str) -> Value {
        let path = format!("tests/ytm/{}", name);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("fixture {path}: {e}"));
        serde_json::from_str(&text).unwrap()
    }

    fn read_expected(name: &str) -> Value {
        let path = format!("tests/ytm/expected_output/{name}");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("fixture {path}: {e}"));
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn album_header_2024_parses_revival() {
        let doc = read_fixture("2024_03_get_album.json");
        let album = parse_album_header_2024(&doc);
        assert_eq!(album.get("title").and_then(|t| t.as_str()), Some("Revival"));
        assert_eq!(album.get("type").and_then(|t| t.as_str()), Some("Album"));
        assert_eq!(album.get("trackCount").and_then(|t| t.as_i64()), Some(19));
        assert_eq!(album.get("duration").and_then(|t| t.as_str()), Some("1 hour, 17 minutes"));
        assert_eq!(album.get("audioPlaylistId").and_then(|t| t.as_str()), Some("OLAK5uy_nMr9h2VlS-2PULNz3M3XVXQj_P3C2bqaY"));
        assert_eq!(album.get("year").and_then(|t| t.as_str()), Some("2017"));
        let artists = album.get("artists").and_then(|a| a.as_array()).cloned().unwrap_or_default();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].get("name").and_then(|n| n.as_str()), Some("Eminem"));
        assert_eq!(artists[0].get("id").and_then(|i| i.as_str()), Some("UCedvOgsKFzcK3hA5taf3KoQ"));
        let description = album.get("description").and_then(|d| d.as_str()).unwrap_or("");
        assert!(description.contains("Revival"), "description: {description}");
    }

    #[test]
    fn album_2024_tracks_and_carousels() {
        let doc = read_fixture("2024_03_get_album.json");
        let album = parse_album_response(&doc);
        let album = album.as_object().unwrap();
        let tracks = album.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        assert_eq!(tracks.len(), 19);
        let versions = album.get("other_versions").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].get("title").and_then(|t| t.as_str()), Some("Revival"));
        assert!(album.get("duration_seconds").and_then(|n| n.as_i64()).unwrap_or(0) > 0);
    }

    #[test]
    fn album_2026_description_matches_golden() {
        // Mirrors the Python test — only description + descriptionRuns are asserted.
        let doc = read_fixture("2026_05_get_album.json");
        let expected = read_expected("2026_05_get_album.json");
        let album = parse_album_response(&doc);
        let actual_description = album.get("description").cloned().unwrap_or(Value::Null);
        let actual_runs = album.get("descriptionRuns").cloned().unwrap_or(Value::Null);
        assert_eq!(&actual_description, expected.get("description").unwrap(), "description");
        assert_eq!(&actual_runs, expected.get("descriptionRuns").unwrap(), "descriptionRuns");
        assert_eq!(
            album.get("tracks").and_then(|t| t.as_array()).map(|a| a.len()),
            expected.get("tracks").and_then(|t| t.as_array()).map(|a| a.len()),
            "tracks count",
        );
        assert_eq!(
            album.get("duration_seconds"),
            expected.get("duration_seconds"),
            "duration_seconds",
        );
    }
}
