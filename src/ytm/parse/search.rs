//! Search parsers — port of ytmusicapi/parsers/search.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

use crate::ytm::nav;
use crate::ytm::parse::song::{parse_song_menu_data, parse_song_runs};
use crate::ytm::parse::{get_flex_column_item, get_item_text, parse_album_playlistid_if_exists, parse_artists_runs, parse_id_name};

/// Artist list from alternating runs — see song.rs :: parse_artists_runs.

fn parse_menu_playlists(data: &Value, result: &mut serde_json::Map<String, Value>) {
    let Some(menu_items) = nav::nav(data, &nav::MENU_ITEMS, true).and_then(|v| v.as_array()) else {
        return;
    };
    let items: Vec<Value> = menu_items
        .iter()
        .filter_map(|item| item.get("menuNavigationItemRenderer").cloned())
        .collect();
    for item in items {
        let icon = nav::nav(&item, &nav::ICON_TYPE, true).and_then(|v| v.as_str()).map(|s| s.to_string());
        let watch_key = match icon.as_deref() {
            Some("MUSIC_SHUFFLE") => "shuffleId",
            Some("MIX") => "radioId",
            _ => continue,
        };
        let watch_id = nav::nav(&item, &[nav::P::K("navigationEndpoint"), nav::P::K("watchPlaylistEndpoint"), nav::P::K("playlistId")], true)
            .or_else(|| nav::nav(&item, &[nav::P::K("navigationEndpoint"), nav::P::K("watchEndpoint"), nav::P::K("playlistId")], true))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if let Some(watch_id) = watch_id {
            result.insert(watch_key.to_string(), serde_json::Value::String(watch_id));
        }
    }
}

/// The result types the reference recognizes (the `ALL_RESULT_TYPES` set).
pub const ALL_RESULT_TYPES: [&str; 9] =
    ["album", "artist", "playlist", "song", "video", "station", "profile", "podcast", "episode"];

/// The result types that can arrive as API responses ("single" and "ep" alias
/// to "song" and "episode").
pub const API_RESULT_TYPES: [&str; 11] =
    ["single", "ep", "album", "artist", "playlist", "song", "video", "station", "profile", "podcast", "episode"];

/// Normalize a localized result type to a known type. Falls back to "album".
pub fn get_search_result_type(result_type_local: Option<&str>, result_types_local: &[&str]) -> Option<String> {
    let raw = result_type_local?;
    if raw.is_empty() {
        return None;
    }
    let raw = raw.to_lowercase();
    if !result_types_local.contains(&raw.as_str()) {
        Some("album".to_string())
    } else {
        let idx = result_types_local.iter().position(|t| t == &raw).unwrap();
        Some(ALL_RESULT_TYPES[idx].to_string())
    }
}

/// Parse the "Top result" shelf.
pub fn parse_top_result(data: &Value, search_result_types: &[&str]) -> serde_json::Map<String, Value> {
    let result_type = get_search_result_type(
        nav::nav(data, &nav::SUBTITLE, true).and_then(|v| v.as_str()),
        search_result_types,
    );
    // header element is missing in some edge cases (#799)
    let category = nav::nav(data, &nav::CARD_SHELF_TITLE, true)
        .and_then(|v| v.as_str())
        .unwrap_or("Top result")
        .to_string();
    let mut search_result = serde_json::Map::new();
    search_result.insert("category".to_string(), serde_json::Value::String(category));
    search_result.insert("resultType".to_string(), serde_json::Value::String(result_type.clone().unwrap_or_default()));

    if result_type.as_deref() == Some("artist") {
        let subscribers = nav::nav(data, &nav::SUBTITLE2, true).and_then(|v| v.as_str()).map(|s| s.to_string());
        if let Some(subscribers) = subscribers {
            if let Some((first, _)) = subscribers.split_once(' ') {
                search_result.insert("subscribers".to_string(), serde_json::Value::String(first.to_string()));
            }
        }
        let artist_runs: Vec<Value> = nav::nav(data, &[nav::P::K("title"), nav::P::K("runs")], true)
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]))
            .as_array()
            .cloned()
            .unwrap_or_default();
        let artist_info = parse_song_runs(&artist_runs, false);
        search_result.extend(artist_info);
    }

    if matches!(result_type.as_deref(), Some("song") | Some("video")) {
        if let Some(on_tap) = data.get("onTap") {
            let mut path_video: Vec<nav::P> = vec![nav::P::K("watchEndpoint"), nav::P::K("videoId")];
            let _ = &mut path_video; // WATCH_VIDEO_ID is already just that path
            search_result.insert("videoId".to_string(), nav::nav(on_tap, &nav::WATCH_VIDEO_ID, true).cloned().unwrap_or(serde_json::Value::Null));
            search_result.insert("videoType".to_string(), nav::nav(on_tap, &nav::NAVIGATION_VIDEO_TYPE, true).cloned().unwrap_or(serde_json::Value::Null));
        }
    }

    if matches!(result_type.as_deref(), Some("song") | Some("video") | Some("album")) {
        search_result.insert("videoId".to_string(), nav::nav(data, &[nav::P::K("onTap"), nav::P::K("watchEndpoint"), nav::P::K("videoId")], true).cloned().unwrap_or(serde_json::Value::Null));
        search_result.insert("videoType".to_string(), nav::nav(data, &[nav::P::K("onTap"), nav::P::K("watchEndpoint"),
                nav::P::K("watchEndpointMusicSupportedConfigs"), nav::P::K("watchEndpointMusicConfig"), nav::P::K("musicVideoType")], true).cloned().unwrap_or(serde_json::Value::Null));
        search_result.insert("title".to_string(), nav::nav(data, &nav::TITLE_TEXT, true).cloned().unwrap_or(serde_json::Value::Null));
        let runs = nav::nav(data, &[nav::P::K("subtitle"), nav::P::K("runs")], true)
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]))
            .as_array()
            .cloned()
            .unwrap_or_default();
        let song_info = parse_song_runs(
            &runs.iter().skip(2).cloned().collect::<Vec<_>>(),
            false,
        );
        search_result.extend(song_info);
    }

    if result_type.as_deref() == Some("album") {
        search_result.insert("browseId".to_string(), serde_json::Value::String(
            nav::nav(data, &[nav::P::K("title"), nav::P::K("runs"), nav::P::I(0),
                nav::P::K("navigationEndpoint"), nav::P::K("browseEndpoint"), nav::P::K("browseId")], true)
                .and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        let button_command = nav::nav(data, &[nav::P::K("buttons"), nav::P::I(0), nav::P::K("buttonRenderer"), nav::P::K("command")], true);
        search_result.insert("playlistId".to_string(), serde_json::Value::String(
            parse_album_playlistid_if_exists(button_command).unwrap_or_default(),
        ));
    }

    if result_type.as_deref() == Some("playlist") {
        search_result.insert("playlistId".to_string(), serde_json::Value::String(
            nav::nav(data, &nav::MENU_PLAYLIST_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        search_result.insert("title".to_string(), serde_json::Value::String(
            nav::nav(data, &nav::TITLE_TEXT, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        let author = nav::nav(data, &[nav::P::K("subtitle"), nav::P::K("runs")], true)
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]))
            .as_array()
            .cloned()
            .unwrap_or_default();
        let author = author.into_iter().skip(2).collect::<Vec<_>>();
        search_result.insert("author".to_string(), serde_json::Value::Array(parse_artists_runs(&author)));
    }

    if result_type.as_deref() == Some("episode") {
        search_result.insert("title".to_string(), serde_json::Value::String(
            nav::nav(data, &nav::TITLE_TEXT, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        let mut path = nav::THUMBNAIL_OVERLAY_NAVIGATION.to_vec();
        path.extend(nav::WATCH_VIDEO_ID.iter().copied());
        let mut path2 = nav::THUMBNAIL_OVERLAY_NAVIGATION.to_vec();
        path2.extend(nav::NAVIGATION_VIDEO_TYPE.iter().copied());
        search_result.insert("videoId".to_string(), serde_json::Value::String(
            nav::nav(data, &path, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        search_result.insert("videoType".to_string(), serde_json::Value::String(
            nav::nav(data, &path2, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
        let runs = nav::nav(data, &nav::SUBTITLE_RUNS, true)
            .cloned()
            .unwrap_or_else(|| serde_json::json!([]))
            .as_array()
            .cloned()
            .unwrap_or_default();
        let runs: Vec<Value> = runs.into_iter().skip(2).collect();
        if let Some(first) = runs.first() {
            search_result.insert("date".to_string(), first["text"].clone());
        }
        let (_id, name) = parse_id_name(runs.get(2)).unwrap_or((None, None));
        search_result.insert("podcast".to_string(), serde_json::json!({"id": _id, "name": name}));
    }

    search_result.insert("thumbnails".to_string(), nav::nav(data, &nav::THUMBNAILS, true).cloned().unwrap_or(serde_json::Value::Null));
    search_result
}

// (kept at module scope so tests can reuse)


/// Parse a single search result entry.
pub fn parse_search_result(data: &Value, result_type: Option<&str>, category: Option<&str>) -> serde_json::Map<String, Value> {
    let default_offset = (result_type.is_none() || result_type == Some("album")) as i64 * 2;
    let mut search_result = serde_json::Map::new();
    search_result.insert("category".to_string(), serde_json::Value::String(category.unwrap_or("").to_string()));

    let mut video_type_path = nav::PLAY_BUTTON.to_vec();
    video_type_path.push(nav::P::K("playNavigationEndpoint"));
    video_type_path.extend(nav::NAVIGATION_VIDEO_TYPE.iter().copied());
    let video_type = nav::nav(data, &video_type_path, true).and_then(|v| v.as_str()).map(|s| s.to_string());

    let mut result_type = result_type.map(|s| s.to_string());

    if result_type.is_none() {
        if let Some(browse_id) = nav::nav(data, &nav::NAVIGATION_BROWSE_ID, true).and_then(|v| v.as_str()).map(|s| s.to_string()) {
            let mapping = [
                ("VM", "playlist"),
                ("RD", "playlist"),
                ("VL", "playlist"),
                ("MPLA", "artist"),
                ("MPRE", "album"),
                ("MPSP", "podcast"),
                ("MPED", "episode"),
                ("UC", "artist"),
            ];
            result_type = mapping.into_iter()
                .find(|(prefix, _)| browse_id.starts_with(prefix))
                .map(|(_, ty)| ty.to_string());
        } else {
            result_type = match video_type.as_deref() {
                Some("MUSIC_VIDEO_TYPE_ATV") => Some("song".to_string()),
                Some("MUSIC_VIDEO_TYPE_PODCAST_EPISODE") => Some("episode".to_string()),
                _ => Some("video".to_string()),
            };
        }
    }

    search_result.insert("resultType".to_string(), serde_json::Value::String(result_type.clone().unwrap_or_default()));

    let rt = result_type.as_deref().unwrap_or("");

    if rt != "artist" {
        search_result.insert("title".to_string(), serde_json::Value::String(
            get_item_text(data, 0, 0, false).unwrap_or_default(),
        ));
    } else {
        search_result.insert("artist".to_string(), serde_json::Value::String(
            get_item_text(data, 0, 0, false).unwrap_or_default(),
        ));
        parse_menu_playlists(data, &mut search_result);
    }

    match rt {
        "album" => {
            search_result.insert("type".to_string(), serde_json::Value::String(
                get_item_text(data, 1, 0, false).unwrap_or_default(),
            ));
            let mut path = nav::PLAY_BUTTON.to_vec();
            path.push(nav::P::K("playNavigationEndpoint"));
            let play_navigation = nav::nav(data, &path, true);
            let playlist_id = parse_album_playlistid_if_exists(play_navigation);
            search_result.insert("playlistId".to_string(), serde_json::Value::String(playlist_id.unwrap_or_default()));
        }
        "playlist" => {
            let flex_item = nav::nav(get_flex_column_item(data, 1).unwrap_or(&serde_json::Value::Null), &nav::TEXT_RUNS, true).cloned();
            let flex_len = flex_item.as_ref().and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
            let has_author = flex_len == default_offset as usize + 3;
            let item_info_raw = get_item_text(data, 1, if has_author { 2 } else { 0 }, false).unwrap_or_default();
            let item_info_text = item_info_raw.split(' ').collect::<Vec<_>>();
            let item_count = if item_info_text.len() >= 2 && item_info_text[1] == "songs" {
                item_info_text[0].to_string()
            } else {
                String::new()
            };
            let item_count = if !item_count.is_empty() && item_count.chars().all(|c| c.is_ascii_digit()) {
                item_count.parse::<i64>().expect("non-numeric songs count").to_string()
            } else {
                String::new()
            };
            if !item_count.is_empty() {
                search_result.insert("itemCount".to_string(), serde_json::Value::String(item_count));
            } else {
                search_result.insert("itemCount".to_string(), serde_json::Value::Null);
            }
            search_result.insert("author".to_string(), serde_json::Value::String(if has_author {
                get_item_text(data, 1, default_offset as usize, false).unwrap_or_default()
            } else {
                String::new()
            }));
        }
        "station" => {
            search_result.insert("videoId".to_string(), serde_json::Value::String(
                nav::nav(data, &nav::NAVIGATION_VIDEO_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
            ));
            search_result.insert("playlistId".to_string(), serde_json::Value::String(
                nav::nav(data, &nav::NAVIGATION_PLAYLIST_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
            ));
        }
        "profile" => {
            search_result.insert("name".to_string(), serde_json::Value::String(
                get_item_text(data, 1, 2, true).unwrap_or_default(),
            ));
        }
        "song" => {
            search_result.insert("album".to_string(), serde_json::Value::Null);
            let song_data = parse_song_menu_data(data);
            search_result.extend(song_data);
        }
        "upload" => {
            let browse_id = nav::nav(data, &nav::NAVIGATION_BROWSE_ID, true).and_then(|v| v.as_str()).map(|s| s.to_string());
            if browse_id.is_none() {
                let mut flex_items = Vec::new();
                for i in 0..2 {
                    let item = get_flex_column_item(data, i)
                        .map(|v| nav::nav(v, &[nav::P::K("text"), nav::P::K("runs")], true).cloned());
                    let item = item.flatten().unwrap_or_else(|| serde_json::json!([]));
                    flex_items.push(item);
                }
                if !flex_items.first().map(|v| v.as_array().map(|a| !a.is_empty()).unwrap_or(false)).unwrap_or(false) {
                    // no flex item at 0
                } else {
                    let first = &flex_items[0];
                    let first_run = first.as_array().and_then(|a| a.first());
                    if let Some(first_run) = first_run {
                        search_result.insert("videoId".to_string(), serde_json::Value::String(
                            nav::nav(first_run, &nav::NAVIGATION_VIDEO_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        ));
                        search_result.insert("playlistId".to_string(), serde_json::Value::String(
                            nav::nav(first_run, &nav::NAVIGATION_PLAYLIST_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        ));
                    }
                }
                if !flex_items.get(1).map(|v| v.as_array().map(|a| !a.is_empty()).unwrap_or(false)).unwrap_or(false) {
                    // no flex item at 1
                } else {
                    let song_info = parse_song_runs(flex_items[1].as_array().unwrap(), false);
                    search_result.extend(song_info);
                }
                search_result.insert("resultType".to_string(), serde_json::Value::String("song".to_string()));
            } else {
                search_result.insert("browseId".to_string(), serde_json::Value::String(browse_id.unwrap()));
                if search_result["browseId"].as_str().map(|s| s.contains("artist")).unwrap_or(false) {
                    search_result.insert("resultType".to_string(), serde_json::Value::String("artist".to_string()));
                } else {
                    let flex_item2 = get_flex_column_item(data, 1);
                    let runs = if let Some(flex_item2) = flex_item2 {
                        flex_item2.get("text").and_then(|t| t.get("runs")).and_then(|r| r.as_array()).map(|runs| {
                            runs.iter().enumerate().filter(|(i, _)| i % 2 == 0).filter_map(|(_, run)| run.get("text").and_then(|t| t.as_str()).map(|s| s.to_string())).collect::<Vec<_>>()
                        }).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    if runs.len() > 1 {
                        search_result.insert("artist".to_string(), serde_json::Value::String(runs[1].clone()));
                    }
                    if runs.len() > 2 {
                        search_result.insert("releaseDate".to_string(), serde_json::Value::String(runs[2].clone()));
                    }
                    search_result.insert("resultType".to_string(), serde_json::Value::String("album".to_string()));
                }
            }
        }
        _ => {}
    }

    if rt == "song" || rt == "video" || rt == "episode" {
        let mut path = nav::PLAY_BUTTON.to_vec();
        path.push(nav::P::K("playNavigationEndpoint"));
        path.extend([nav::P::K("watchEndpoint"), nav::P::K("videoId")]);
        search_result.insert("videoId".to_string(), nav::nav(data, &path, true).cloned().unwrap_or(serde_json::Value::Null));
        search_result.insert("videoType".to_string(), video_type.as_ref().map(|v| serde_json::Value::String(v.clone())).unwrap_or(serde_json::Value::Null));

        let is_available = match data.get("musicItemRendererDisplayPolicy").and_then(|v| v.as_str()) {
            Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT") => false,
            _ => true,
        };
        search_result.insert("isAvailable".to_string(), serde_json::Value::Bool(is_available));
    }

    if rt == "song" || rt == "video" || rt == "album" {
        search_result.insert("duration".to_string(), serde_json::Value::Null);
        search_result.insert("year".to_string(), serde_json::Value::Null);
        let mut runs = get_flex_column_item(data, 1)
            .map(|v| {
                nav::nav(v, &nav::TEXT_RUNS, true).cloned().unwrap_or_else(|| serde_json::json!([])).as_array().cloned().unwrap_or_default()
            })
            .unwrap_or_else(|| Vec::new());
        if get_flex_column_item(data, 2).is_some() {
            if let Some(flex2) = get_flex_column_item(data, 2) {
                let extra = nav::nav(flex2, &nav::TEXT_RUNS, true).cloned().unwrap_or_else(|| serde_json::json!([])).as_array().cloned().unwrap_or_default();
                runs.push(serde_json::json!({"text": ""}));
                runs.extend(extra);
            }
        }
        let song_info = parse_song_runs(&runs, true);
        search_result.extend(song_info);
    }

    if rt == "artist" || rt == "album" || rt == "playlist" || rt == "profile" || rt == "podcast" {
        search_result.insert("browseId".to_string(), serde_json::Value::String(
            nav::nav(data, &nav::NAVIGATION_BROWSE_ID, true).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ));
    }

    if rt == "song" || rt == "album" {
        search_result.insert("isExplicit".to_string(), serde_json::Value::Bool(
            nav::nav(data, &nav::BADGE_LABEL, true).is_some(),
        ));
    }

    if rt == "episode" {
        let flex_item = get_flex_column_item(data, 1);
        let runs = nav::nav(flex_item.unwrap_or(&serde_json::Value::Null), &nav::TEXT_RUNS, true)
            .cloned().unwrap_or_else(|| serde_json::json!([])).as_array().cloned().unwrap_or_default();
        let runs: Vec<Value> = runs.into_iter().skip(default_offset as usize).collect();
        let has_date = runs.len() > 1;
        search_result.insert("live".to_string(), serde_json::Value::Bool(
            nav::nav(data, &[nav::P::K("badges"), nav::P::I(0), nav::P::K("liveBadgeRenderer")], true).is_some(),
        ));
        if has_date {
            search_result.insert("date".to_string(), runs[0]["text"].clone());
        }
        let (_id, name) = parse_id_name(runs.get(if has_date { 2 } else { 0 })).unwrap_or((None, None));
        search_result.insert("podcast".to_string(), serde_json::json!({"id": _id, "name": name}));
    }

    search_result.insert("thumbnails".to_string(), nav::nav(data, &nav::THUMBNAILS, true).cloned().unwrap_or(serde_json::Value::Null));
    search_result
}

/// Parse a page of search result entries.
pub fn parse_search_results(results: &[Value], result_type: Option<&str>, category: Option<&str>) -> Vec<serde_json::Map<String, Value>> {
    results.iter()
        .filter_map(|result| result.get("musicResponsiveListItemRenderer"))
        .map(|item| parse_search_result(item, result_type, category))
        .collect()
}

/// _get_param2 (parsers/search.py).
fn get_param2(filter: &str) -> Option<&'static str> {
    match filter {
        "songs" => Some("II"),
        "videos" => Some("IQ"),
        "albums" => Some("IY"),
        "artists" => Some("Ig"),
        "playlists" => Some("Io"),
        "profiles" => Some("JY"),
        "podcasts" => Some("JQ"),
        "episodes" => Some("JI"),
        _ => None,
    }
}

/// The `params` string the search endpoint expects; `None` when no filter/scope.
pub fn get_search_params(filter: Option<&str>, scope: Option<&str>, ignore_spelling: bool) -> Option<String> {
    const FILTERED_PARAM1: &str = "EgWKAQ";
    let mut params: Option<String> = None;
    if filter.is_none() && scope.is_none() && !ignore_spelling {
        return None;
    }
    if scope == Some("uploads") {
        params = Some("agIYAw%3D%3D".to_string());
    }
    let mut param1: Option<&str> = None;
    let mut param2: Option<&str> = None;
    let mut param3: Option<&str> = None;
    if scope == Some("library") {
        if let Some(filter) = filter {
            param1 = Some(FILTERED_PARAM1);
            param2 = get_param2(filter);
            param3 = Some("AWoKEAUQCRADEAoYBA%3D%3D");
        } else {
            params = Some("agIYBA%3D%3D".to_string());
        }
    } else if let Some(filter) = filter {
        if filter == "playlists" {
            let mut p = "Eg-KAQwIABAAGAAgACgB".to_string();
            if !ignore_spelling {
                p.push_str("MABqChAEEAMQCRAFEAo%3D");
            } else {
                p.push_str("MABCAggBagoQBBADEAkQBRAK");
            }
            params = Some(p);
        } else if filter.contains("playlists") {
            param1 = Some("EgeKAQQoA");
            param2 = Some(if filter == "featured_playlists" { "Dg" } else { "EA" });
            param3 = Some(if !ignore_spelling {
                "BagwQDhAKEAMQBBAJEAU%3D"
            } else {
                "BQgIIAWoMEA4QChADEAQQCRAF"
            });
        } else {
            param1 = Some(FILTERED_PARAM1);
            param2 = get_param2(filter);
            param3 = Some(if !ignore_spelling {
                "AWoMEA4QChADEAQQCRAF"
            } else {
                "AUICCAFqDBAOEAoQAxAEEAkQBQ%3D%3D"
            });
        }
    }
    if scope.is_none() && filter.is_none() && ignore_spelling {
        params = Some("EhGKAQ4IARABGAEgASgAOAFAAUICCAE%3D".to_string());
    }
    if let Some(p) = params {
        return Some(p);
    }
    let (Some(p1), Some(p2), Some(p3)) = (param1, param2, param3) else {
        return None;
    };
    Some(format!("{p1}{p2}{p3}"))
}

/// Parse the search suggestions response.
pub fn parse_search_suggestions(
    results: &Value,
    detailed_runs: bool,
) -> Vec<serde_json::Value> {
    let Some(contents) = results
        .get("contents")
        .and_then(|c| c.as_array())
        .and_then(|c| c.first())
        .and_then(|c| c.get("searchSuggestionsSectionRenderer"))
        .and_then(|s| s.get("contents"))
        .and_then(|c| c.as_array())
    else {
        return Vec::new();
    };
    if contents.is_empty() {
        return Vec::new();
    }
    let mut suggestions = Vec::new();
    for raw_suggestion in contents {
        let feedback_token = if let Some(history_suggestion) = raw_suggestion.get("historySuggestionRenderer") {
            nav::nav(history_suggestion, &[nav::P::K("serviceEndpoint"), nav::P::K("feedbackEndpoint"), nav::P::K("feedbackToken")], true)
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        } else {
            None
        };
        let suggestion_content = raw_suggestion
            .get("historySuggestionRenderer")
            .or_else(|| raw_suggestion.get("searchSuggestionRenderer"));
        let Some(suggestion_content) = suggestion_content else { continue };
        let text = nav::nav(suggestion_content, &[nav::P::K("navigationEndpoint"), nav::P::K("searchEndpoint"), nav::P::K("query")], true)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if detailed_runs {
            let runs = suggestion_content.get("suggestion").and_then(|s| s.get("runs")).cloned();
            suggestions.push(serde_json::json!({
                "text": text,
                "runs": runs,
                "fromHistory": feedback_token.is_some(),
                "feedbackToken": feedback_token,
            }));
        } else {
            suggestions.push(serde_json::Value::String(text.unwrap_or_default()));
        }
    }
    suggestions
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
