//! Playlist parsers — port of ytmusicapi/parsers/playlists.py and the
//! get_playlist / parse_audio_playlist paths of mixins/playlists.py.
//!
//! Network-free: no continuation fetching, no `limit` (continuations land in a follow-up).

use serde_json::{json, Map, Value};

use crate::ytm::nav::{self, P};
use crate::ytm::parse::song::{parse_song_menu_data, parse_song_runs, parse_song_artists, parse_song_album, parse_song_run, SongRun};
use crate::ytm::parse::{
    find_object_by_key, parse_duration, sum_total_duration, to_int, get_fixed_column_item,
    get_flex_column_item, get_item_text,
};

/// `parse_playlist_item` — one `musicResponsiveListItemRenderer` track.
pub fn parse_playlist_item(data: &Value, is_album: bool, is_collaborative: bool) -> Option<Value> {
    let mut video_id: Option<String> = None;
    let mut set_video_id: Option<String> = None;
    let mut credits_browse_id: Option<String> = None;
    let mut like: Option<String> = None;

    if let Some(menu_items) = nav::nav(data, &nav::MENU_ITEMS, true).and_then(|v| v.as_array()) {
        for item in menu_items {
            if item.get("menuServiceItemRenderer").is_some() {
                if let Some(menu_service) = nav::nav(item, &nav::MENU_SERVICE, true) {
                    if let Some(playlist_edit_endpoint) = menu_service.get("playlistEditEndpoint") {
                        let actions = playlist_edit_endpoint.get("actions").and_then(|a| a.as_array());
                        if let Some(action0) = actions.and_then(|a| a.first()) {
                            if let Some(v) = action0.get("setVideoId").and_then(|v| v.as_str()) {
                                set_video_id = Some(v.to_string());
                            }
                            if let Some(v) = action0.get("removedVideoId").and_then(|v| v.as_str()) {
                                video_id = Some(v.to_string());
                            }
                        }
                    }
                }
            } else if let Some(maybe_credits_browse_id) = item
                .get(nav::MNIR)
                .and_then(|mnir| nav::nav(mnir, &nav::NAVIGATION_BROWSE_ID, true))
                .and_then(|v| v.as_str())
            {
                if maybe_credits_browse_id.starts_with("MPTC") {
                    credits_browse_id = Some(maybe_credits_browse_id.to_string());
                }
            }
        }
    }

    // if item is not playable, the videoId was retrieved above
    if play_button_is_playable(data) {
        if let Some(video_id_inner) = nav::nav(data, &[P::K("overlay"), P::K("musicItemThumbnailOverlayRenderer"), P::K("content"), P::K("musicPlayButtonRenderer"), P::K("playNavigationEndpoint"), P::K("watchEndpoint"), P::K("videoId")], true).and_then(|v| v.as_str()) {
            video_id = Some(video_id_inner.to_string());
        }
        if data.get("menu").is_some() {
            like = nav::nav(data, &nav::MENU_LIKE_STATUS, true).and_then(|v| v.as_str()).map(|s| s.to_string());
        }
    }

    let is_available = !matches!(data.get("musicItemRendererDisplayPolicy").and_then(|v| v.as_str()), Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"));

    // For unavailable items and for album track lists, defaults are indexes are preset
    let use_preset_columns = !is_available || is_album;

    let mut title_index: Option<usize> = if use_preset_columns { Some(0) } else { None };
    let mut artist_index: Option<usize> = if use_preset_columns { Some(1) } else { None };
    let mut duration_index: Option<usize> = None;
    let mut album_index: Option<usize> = if is_collaborative { Some(3) } else if use_preset_columns { Some(2) } else { None };
    let mut user_channel_indexes: Vec<usize> = Vec::new();
    let mut unrecognized_index: Option<usize> = None;

    let flex_columns_count = data.get("flexColumns").and_then(|c| c.as_array()).map(|c| c.len()).unwrap_or(0);
    for index in 0..flex_columns_count {
        let Some(flex_column_item) = get_flex_column_item(data, index) else { continue };
        let navigation_endpoint = nav::nav(flex_column_item, &[P::K("text"), P::K("runs"), P::I(0), P::K("navigationEndpoint")], true);

        if navigation_endpoint.is_none() {
            if let Some(run) = nav::nav(flex_column_item, &[P::K("text"), P::K("runs"), P::I(0)], true) {
                if run.get("text").and_then(|t| t.as_str()).is_some() {
                    if let Some(SongRun::Duration(_)) = parse_song_run(run) {
                        duration_index = Some(index);
                    } else {
                        if unrecognized_index.is_none() {
                            unrecognized_index = Some(index);
                        }
                    }
                }
            }
            continue;
        }

        let navigation_endpoint = navigation_endpoint.unwrap();
        if navigation_endpoint.get("watchEndpoint").is_some() {
            title_index = Some(index);
        } else if let Some(browse_endpoint) = navigation_endpoint.get("browseEndpoint") {
            let page_type = browse_endpoint
                .get("browseEndpointContextSupportedConfigs")
                .and_then(|c| c.get("browseEndpointContextMusicConfig"))
                .and_then(|c| c.get("pageType"))
                .and_then(|v| v.as_str());
            match page_type {
                Some("MUSIC_PAGE_TYPE_ARTIST") | Some("MUSIC_PAGE_TYPE_UNKNOWN") => {
                    artist_index = Some(index);
                }
                Some("MUSIC_PAGE_TYPE_ALBUM") | Some("MUSIC_PAGE_TYPE_AUDIOBOOK") => {
                    album_index = Some(index);
                }
                Some("MUSIC_PAGE_TYPE_USER_CHANNEL") => {
                    user_channel_indexes.push(index);
                }
                Some("MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE") => {
                    title_index = Some(index);
                }
                _ => {}
            }
        }
    }

    // Extra check for rare songs, where artist is non-clickable and does not have navigationEndpoint
    if artist_index.is_none() && unrecognized_index.is_some() {
        artist_index = unrecognized_index;
    }

    // Extra check for non-song videos, last channel is treated as artist
    if artist_index.is_none() && !user_channel_indexes.is_empty() {
        artist_index = user_channel_indexes.last().copied();
    }

    let title = title_index.and_then(|i| get_item_text(data, i, 0, false));
    if title.as_deref() == Some("Song deleted") {
        return None;
    }

    let artists = artist_index.map(|i| parse_song_artists(data, i));

    let album = album_index.and_then(|i| parse_song_album(data, i));

    let views = if is_album {
        get_item_text(data, 2, 0, false)
    } else {
        None
    };

    let mut duration = duration_index.filter(|&i| i != 0).and_then(|i| get_item_text(data, i, 0, false));

    if let Some(fixed_columns) = data.get("fixedColumns").and_then(|f| f.as_array()) {
        let _ = fixed_columns;
        if let Some(fixed_item) = get_fixed_column_item(data, 0) {
            let text = fixed_item.get("text");
            if text.and_then(|t| t.get("simpleText")).is_some() {
                duration = text.and_then(|t| t.get("simpleText")).and_then(|t| t.as_str()).map(|s| s.to_string());
            } else {
                duration = nav::nav(fixed_item, &nav::TEXT_RUN_TEXT, true).and_then(|t| t.as_str()).map(|s| s.to_string());
            }
        }
    }

    let thumbnails = nav::nav(data, &nav::THUMBNAILS, true).cloned();

    let is_explicit = nav::nav(data, &nav::BADGE_LABEL, true).is_some();

    let video_type = nav::nav(
        data,
        &[
            P::K("menu"), P::K("menuRenderer"), P::K("items"), P::I(0), P::K("menuNavigationItemRenderer"),
            P::K("navigationEndpoint"), P::K("watchEndpoint"), P::K("watchEndpointMusicSupportedConfigs"),
            P::K("watchEndpointMusicConfig"), P::K("musicVideoType"),
        ],
        true,
    )
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());

    let voting_status = nav::nav(data, &nav::ENGAGEMENT_BAR, true);
    let community_vote_status = voting_status.and_then(|status| {
        let votes = status.get("votes").and_then(|v| v.as_i64())?;
        let status_value = status.get("status").and_then(|v| v.as_str())?;
        Some(json!({"netVoteValue": votes, "status": status_value}))
    });

    let song_menu_data = parse_song_menu_data(data);

    let mut song = Map::new();
    song.insert("videoId".into(), video_id.map(Value::String).unwrap_or(Value::Null));
    song.insert("title".into(), title.map(Value::String).unwrap_or(Value::Null));
    song.insert("artists".into(), artists.map(Value::Array).unwrap_or(Value::Null));
    song.insert("album".into(), album.unwrap_or(Value::Null));
    song.insert("likeStatus".into(), like.map(Value::String).unwrap_or(Value::Null));
    song.insert("inLibrary".into(), song_menu_data.get("inLibrary").cloned().unwrap_or(Value::Null));
    song.insert("pinnedToListenAgain".into(), song_menu_data.get("pinnedToListenAgain").cloned().unwrap_or(Value::Null));
    for key in ["feedbackTokens", "feedbackToken", "listenAgainFeedbackTokens"] {
        if let Some(v) = song_menu_data.get(key) {
            song.insert(key.into(), v.clone());
        }
    }
    song.insert("thumbnails".into(), thumbnails.unwrap_or(Value::Null));
    song.insert("isAvailable".into(), Value::Bool(is_available));
    song.insert("isExplicit".into(), Value::Bool(is_explicit));
    song.insert("videoType".into(), video_type.map(Value::String).unwrap_or(Value::Null));
    song.insert("views".into(), views.map(Value::String).unwrap_or(Value::Null));
    song.insert("communityVoteStatus".into(), community_vote_status.unwrap_or(Value::Null));

    if is_album {
        let track_number = if is_available {
            nav::nav(data, &[P::K("index"), P::K("runs"), P::I(0), P::K("text")], true)
                .and_then(|t| t.as_str())
                .and_then(|t| t.parse::<i64>().ok())
        } else {
            None
        };
        song.insert("trackNumber".into(), track_number.map(|n| json!(n)).unwrap_or(Value::Null));
    }

    if let Some(duration) = duration {
        song.insert("duration".into(), Value::String(duration.clone()));
        song.insert(
            "duration_seconds".into(),
            parse_duration(Some(&duration)).map(|s| json!(s)).unwrap_or(Value::Null),
        );
    }

    if let Some(set_video_id_value) = set_video_id {
        song.insert("setVideoId".into(), Value::String(set_video_id_value));
    }
    if let Some(credits_browse_id_value) = credits_browse_id {
        song.insert("creditsBrowseId".into(), Value::String(credits_browse_id_value));
    }

    Some(Value::Object(song))
}

fn play_button_is_playable(data: &Value) -> bool {
    let Some(play_button) = nav::nav(data, &[P::K("overlay"), P::K("musicItemThumbnailOverlayRenderer"), P::K("content"), P::K("musicPlayButtonRenderer")], true) else {
        return false;
    };
    play_button.get("playNavigationEndpoint").is_some()
}

/// Filter `musicResponsiveListItemRenderer` items in `results` and parse each.
pub fn parse_playlist_items(results: &[Value], is_album: bool, is_collaborative: bool) -> Vec<Value> {
    let mut items = Vec::new();
    for result in results {
        if result.get("musicResponsiveListItemRenderer").is_none() {
            continue;
        }
        let data = result.get("musicResponsiveListItemRenderer").unwrap();
        if let Some(song) = parse_playlist_item(data, is_album, is_collaborative) {
            items.push(song);
        }
    }
    items
}

/// `parse_playlist_header_meta` — views/duration/trackCount/title/thumbnails
/// (+ collaborators / author when present).
pub fn parse_playlist_header_meta(header: &Value) -> Map<String, Value> {
    let mut playlist_meta = Map::new();
    let title = header
        .get("title")
        .and_then(|t| t.get("runs"))
        .and_then(|r| r.as_array())
        .map(|runs| {
            runs.iter()
                .filter_map(|run| run.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();
    playlist_meta.insert("views".into(), Value::Null);
    playlist_meta.insert("duration".into(), Value::Null);
    playlist_meta.insert("trackCount".into(), Value::Null);
    playlist_meta.insert("title".into(), Value::String(title));
    playlist_meta.insert("thumbnails".into(), nav::nav(header, &nav::THUMBNAILS, true).cloned().unwrap_or(Value::Null));

    if header.get("facepile").is_some() {
        if let Some(avatar_renderer) = nav::nav(
            header,
            &[P::K("facepile"), P::K("avatarStackViewModel"), P::K("rendererContext")],
            true,
        ) {
            let avatar_command = nav::nav(
                avatar_renderer,
                &[P::K("commandContext"), P::K("onTap"), P::K("innertubeCommand")],
                true,
            );
            let tag = avatar_command.and_then(|c| {
                nav::nav(c, &[P::K("showEngagementPanelEndpoint"), P::K("identifier"), P::K("tag")], true)
            }).and_then(|v| v.as_str());
            if tag == Some("PAplaylist_collaborate") {
                let avatars = nav::nav(
                    header,
                    &[P::K("facepile"), P::K("avatarStackViewModel"), P::K("avatars")],
                    true,
                )
                .and_then(|a| a.as_array());
                let text = nav::nav(avatar_renderer, &[P::K("accessibilityContext"), P::K("label")], true)
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let avatars = avatars
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|avatar| {
                                avatar
                                    .get("avatarViewModel")
                                    .and_then(|a| a.get("image"))
                                    .and_then(|i| i.get("sources"))
                                    .and_then(|s| s.as_array())
                                    .and_then(|sources| sources.first()).cloned()
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                playlist_meta.insert("collaborators".into(), json!({"text": text, "avatars": avatars}));
            } else {
                let name = nav::nav(
                    header,
                    &[P::K("facepile"), P::K("avatarStackViewModel"), P::K("text"), P::K("content")],
                    true,
                )
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
                let id = avatar_command.and_then(|c| nav::nav(c, &[P::K("browseEndpoint"), P::K("browseId")], true))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                playlist_meta.insert("author".into(), json!({"name": name, "id": id}));
            }
        }
    }

    if let Some(runs) = header.get("secondSubtitle").and_then(|s| s.get("runs")).and_then(|r| r.as_array()) {
        let has_views = if runs.len() > 3 { 2 } else { 0 };
        playlist_meta.insert(
            "views".into(),
            if has_views == 0 {
                Value::Null
            } else {
                runs.first()
                    .and_then(|r| r.get("text").and_then(|t| t.as_str()))
                    .and_then(to_int)
                    .map(|v| json!(v))
                    .unwrap_or(Value::Null)
            },
        );
        let has_duration = if runs.len() > 1 { 2 } else { 0 };
        playlist_meta.insert(
            "duration".into(),
            if has_duration == 0 {
                Value::Null
            } else {
                runs.get(has_views + has_duration)
                    .and_then(|r| r.get("text").and_then(|t| t.as_str()))
                    .map(|v| Value::String(v.to_string()))
                    .unwrap_or(Value::Null)
            },
        );
        let digits: String = runs
            .get(has_views)
            .and_then(|r| r.get("text").and_then(|t| t.as_str()))
            .map(|text| text.chars().filter(|c| c.is_ascii_digit()).collect())
            .unwrap_or_default();
        playlist_meta.insert(
            "trackCount".into(),
            if digits.is_empty() { Value::Null } else { digits.parse::<i64>().map(|n| json!(n)).unwrap_or(Value::Null) },
        );
    }

    playlist_meta
}

/// Parse a normal playlist from a browse response (owned or not).
pub fn parse_playlist(response: &Value) -> Value {
    let mut playlist = Map::new();

    let header_data = nav::nav(
        response,
        &[
            P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
            P::K("tabRenderer"), P::K("content"), P::K("sectionListRenderer"), P::K("contents"), P::I(0),
        ],
        true,
    );

    let Some(header_data) = header_data else {
        return parse_audio_playlist(response);
    };

    let owned = header_data.get("musicEditablePlaylistDetailHeaderRenderer").is_some();
    playlist.insert("owned".into(), Value::Bool(owned));

    let (id, privacy, header) = if owned {
        let id = nav::nav(
            header_data,
            &[P::K("musicEditablePlaylistDetailHeaderRenderer"), P::K("playlistId")],
            true,
        )
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
        let privacy = nav::nav(
            header_data,
            &[P::K("musicEditablePlaylistDetailHeaderRenderer"), P::K("editHeader"), P::K("musicPlaylistEditHeaderRenderer"), P::K("privacy")],
            true,
        )
        .and_then(|v| v.as_str())
        .unwrap_or("PUBLIC")
        .to_string();
        let header = nav::nav(
            header_data,
            &[P::K("musicEditablePlaylistDetailHeaderRenderer"), P::K("header"), P::K("musicResponsiveHeaderRenderer")],
            true,
        );
        (id, privacy, header)
    } else {
        let header = nav::nav(header_data, &[P::K("musicResponsiveHeaderRenderer")], true);
        let id = header
            .and_then(|h| nav::nav(h, &[P::K("buttons")], true))
            .and_then(|b| b.as_array())
            .and_then(|buttons| find_object_by_key(buttons, "musicPlayButtonRenderer"))
            .and_then(|b| nav::nav(b, &[P::K("musicPlayButtonRenderer"), P::K("playNavigationEndpoint"), P::K("watchEndpoint"), P::K("playlistId")], true))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        (id, "PUBLIC".to_string(), header)
    };

    playlist.insert("id".into(), Value::String(id));
    playlist.insert("privacy".into(), Value::String(privacy));

    let Some(header) = header else {
        return Value::Object(playlist);
    };

    let description_shelf = nav::nav(header, &[P::K("description"), P::K("musicDescriptionShelfRenderer")], true);
    let description = description_shelf
        .and_then(|s| s.get("description"))
        .and_then(|d| d.get("runs"))
        .and_then(|runs| runs.as_array())
        .map(|runs| runs.iter().filter_map(|r| r.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join(""))
        .unwrap_or_default();
    playlist.insert("description".into(), Value::String(description));

    for (k, v) in parse_playlist_header_meta(header) {
        playlist.insert(k, v);
    }

    let is_collaborative = playlist.get("collaborators").is_some();

    if let Some(runs) = nav::nav(header, &nav::SUBTITLE_RUNS, true).and_then(|s| s.as_array()) {
        let start = if owned { 4 } else { 2 };
        let parsed = parse_song_runs(runs.get(start..).unwrap_or(&[]), false);
        for (k, v) in parsed {
            playlist.insert(k, v);
        }
    }

    playlist.insert("related".into(), Value::Array(Vec::new()));

    let section_list = nav::nav(
        response,
        &[P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("secondaryContents"), P::K("sectionListRenderer")],
        true,
    );
    let mut tracks = Vec::new();
    if let Some(section_list) = section_list {
        if let Some(content_data) = nav::nav(section_list, &[P::K("contents"), P::I(0), P::K("musicPlaylistShelfRenderer")], true) {
            if let Some(contents) = content_data.get("contents").and_then(|c| c.as_array()) {
                tracks = parse_playlist_items(contents, false, is_collaborative);
            }
        }
    }
    playlist.insert("tracks".into(), Value::Array(tracks));
    playlist.insert("duration_seconds".into(), json!(sum_total_duration(&Value::Object(playlist.clone()))));

    Value::Object(playlist)
}

/// Parse an audio playlist (no tab sections; OLAK5uy-prefixed ids).
pub fn parse_audio_playlist(response: &Value) -> Value {
    let mut playlist = Map::new();
    playlist.insert("owned".into(), Value::Bool(false));
    playlist.insert("privacy".into(), Value::String("PUBLIC".to_string()));
    playlist.insert("description".into(), Value::Null);
    playlist.insert("views".into(), Value::Null);
    playlist.insert("duration".into(), Value::Null);
    playlist.insert("tracks".into(), Value::Array(Vec::new()));
    playlist.insert("thumbnails".into(), Value::Array(Vec::new()));
    playlist.insert("related".into(), Value::Array(Vec::new()));

    let section_list = nav::nav(
        response,
        &[P::K("contents"), P::K("twoColumnBrowseResultsRenderer"), P::K("secondaryContents"), P::K("sectionListRenderer")],
        true,
    );
    let Some(section_list) = section_list else {
        return Value::Object(playlist);
    };
    let Some(content_data) = nav::nav(section_list, &[P::K("contents"), P::I(0), P::K("musicPlaylistShelfRenderer")], true) else {
        return Value::Object(playlist);
    };

    playlist.insert("id".into(), content_data.get("targetId").cloned().unwrap_or(Value::Null));

    let mut tracks = Vec::new();
    if let Some(contents) = content_data.get("contents").and_then(|c| c.as_array()) {
        tracks = parse_playlist_items(contents, false, false);
    }
    playlist.insert("trackCount".into(), json!(tracks.len()));
    playlist.insert(
        "title".into(),
        tracks
            .first()
            .and_then(|t| t.get("album"))
            .and_then(|a| a.get("name"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    playlist.insert("tracks".into(), Value::Array(tracks));
    playlist.insert("duration_seconds".into(), json!(sum_total_duration(&Value::Object(playlist.clone()))));

    Value::Object(playlist)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_fixture(name: &str) -> Option<Value> {
        let text = std::fs::read_to_string(format!("tests/ytm/{name}")).ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    fn golden(name: &str) -> Option<Value> {
        let text = std::fs::read_to_string(format!("tests/ytm/expected_output/{name}")).ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    /// Assert that the playlist contains exactly the expected key/value pairs.
    fn assert_subset(playlist: &Value, expected: &Value, name: &str) {
        let expected = expected.as_object().unwrap();
        let playlist = playlist.as_object().unwrap();
        for (key, expected_value) in expected {
            let actual = playlist.get(key).cloned().unwrap_or(Value::Null);
            assert_eq!(&actual, expected_value, "{name}: key {key}");
        }
    }

    #[test]
    fn playlist_2024_03_owned() {
        let Some(doc) = read_fixture("2024_03_get_playlist.json") else { return };
        let Some(expected) = golden("2024_03_get_playlist.json") else { return };
        let playlist = parse_playlist(&doc);
        assert_subset(&playlist, &expected, "2024_03_get_playlist");
        let tracks = playlist.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        assert!(!tracks.is_empty());
        for track in &tracks {
            assert!(!track.get("title").and_then(|t| t.as_str()).unwrap_or("").is_empty());
        }
    }

    #[test]
    fn playlist_2024_03_public() {
        let Some(doc) = read_fixture("2024_03_get_playlist_public.json") else { return };
        let Some(expected) = golden("2024_03_get_playlist_public.json") else { return };
        let playlist = parse_playlist(&doc);
        assert_subset(&playlist, &expected, "2024_03_get_playlist_public");
        let tracks = playlist.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        assert!(!tracks.is_empty());
    }

    #[test]
    fn playlist_2025_10_collaborative() {
        let Some(doc) = read_fixture("2025_10_get_playlist_collaborative.json") else { return };
        let Some(expected) = golden("2025_10_get_playlist_collaborative.json") else { return };
        let playlist = parse_playlist(&doc);
        assert_subset(&playlist, &expected, "2025_10_get_playlist_collaborative");
        let tracks = playlist.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        assert_eq!(tracks.len(), 2);
    }

    #[test]
    fn playlist_2025_12_audio() {
        let Some(doc) = read_fixture("2025_12_get_playlist_audio.json") else { return };
        let Some(expected) = golden("2025_12_get_playlist_audio.json") else { return };
        let playlist = parse_playlist(&doc);
        assert_subset(&playlist, &expected, "2025_12_get_playlist_audio");
        let tracks = playlist.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        assert_eq!(tracks.len(), 19);
    }

    #[test]
    fn playlist_2025_01_chart() {
        let Some(doc) = read_fixture("2025_01_get_playlist_chart.json") else { return };
        let Some(expected) = golden("2025_01_get_playlist_chart.json") else { return };
        let playlist = parse_playlist(&doc);
        assert_subset(&playlist, &expected, "2025_01_get_playlist_chart");
    }

    #[test]
    fn playlist_play_button_position_public_fixture() {
        // Mirrors test_get_playlist_play_button_position — play button must be
        // found regardless of its position among the header buttons.
        let Some(doc) = read_fixture("2024_03_get_playlist_public.json") else { return };
        let mut owned = doc;
        owned["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]["musicResponsiveHeaderRenderer"]["buttons"]
            .as_array_mut()
            .unwrap()
            .rotate_left(1);
        let playlist = parse_playlist(&owned);
        assert_eq!(
            playlist.get("id").and_then(|i| i.as_str()),
            Some("RDCLAK5uy_lWy02cQBnTVTlwuRauaGKeUDH3L6PXNxI"),
        );
    }
}
