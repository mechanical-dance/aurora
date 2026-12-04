//! Watch parsers — port of ytmusicapi/parsers/watch.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

use crate::ytm::nav;
use crate::ytm::parse::song::{parse_like_status, parse_song_menu_data, parse_song_runs};

/// Parse a single track in a watch playlist.
pub fn parse_watch_track(data: &Value) -> serde_json::Map<String, Value> {
    let mut like_status: Option<String> = None;
    if let Some(menu_items) = nav::nav(data, &nav::MENU_ITEMS, true).and_then(|v| v.as_array()) {
        for item in menu_items {
            if item.get(nav::TOGGLE_MENU).is_some() {
                let service = nav::nav(item, &[nav::P::K(nav::TOGGLE_MENU), nav::P::K("defaultServiceEndpoint")], true);
                if let Some(service) = service {
                    if service.get("likeEndpoint").is_some() {
                        like_status = parse_like_status(service);
                    }
                }
            }
        }
    }

    let mut path: Vec<nav::P> = vec![nav::P::K("navigationEndpoint")];
    path.extend(nav::NAVIGATION_VIDEO_TYPE.iter().copied());

    let mut track = serde_json::Map::new();
    track.insert("videoId".to_string(), data.get("videoId").cloned().unwrap_or(serde_json::Value::Null));
    track.insert("title".to_string(), nav::nav(data, &nav::TITLE_TEXT, true).cloned().unwrap_or(serde_json::Value::Null));
    track.insert("length".to_string(), nav::nav(data, &[nav::P::K("lengthText"), nav::P::K("runs"), nav::P::I(0), nav::P::K("text")], true).cloned().unwrap_or(serde_json::Value::Null));
    track.insert("thumbnail".to_string(), nav::nav(data, &nav::THUMBNAIL, true).cloned().unwrap_or(serde_json::Value::Null));
    track.insert("likeStatus".to_string(), like_status.map(|s| serde_json::Value::String(s)).unwrap_or(serde_json::Value::Null));
    track.insert("videoType".to_string(), nav::nav(data, &path, true).cloned().unwrap_or(serde_json::Value::Null));

    track.insert("inLibrary".to_string(), serde_json::Value::Null);
    track.insert("feedbackTokens".to_string(), serde_json::Value::Null);
    track.insert("pinnedToListenAgain".to_string(), serde_json::Value::Null);
    track.insert("listenAgainFeedbackTokens".to_string(), serde_json::Value::Null);
    let menu = parse_song_menu_data(data);
    track.extend(menu);

    if let Some(long_byline) = nav::nav(data, &[nav::P::K("longBylineText")], true) {
        if let Some(runs) = nav::nav(long_byline, &[nav::P::K("runs")], true).and_then(|v| v.as_array()) {
            let song_info = parse_song_runs(runs, false);
            track.extend(song_info);
        }
    }

    track
}

/// Parse the playlist contents of the `next` endpoint.
pub fn parse_watch_playlist(results: &[Value]) -> Vec<serde_json::Map<String, Value>> {
    let mut tracks = Vec::new();
    for result in results {
        let mut counterpart: Option<Value> = None;
        let mut data = result.clone();
        if data.get("playlistPanelVideoWrapperRenderer").is_some() {
            let wrapper = data.get("playlistPanelVideoWrapperRenderer").unwrap();
            let counterpart_runs = nav::nav(wrapper, &[nav::P::K("counterpart"), nav::P::I(0), nav::P::K("counterpartRenderer"), nav::P::K("playlistPanelVideoRenderer")], true);
            counterpart = counterpart_runs.cloned();
            let primary = nav::nav(wrapper, &[nav::P::K("primaryRenderer")], true).cloned().unwrap_or(serde_json::Value::Null);
            data = primary;
        }
        let Some(data) = data.get("playlistPanelVideoRenderer").cloned() else {
            continue;
        };
        if data.get("unplayableText").is_some() {
            continue;
        }
        let mut track = parse_watch_track(&data);
        if let Some(counterpart) = counterpart {
            let counterpart_track = parse_watch_track(&counterpart);
            track.insert("counterpart".to_string(), serde_json::Value::Object(counterpart_track.into_iter().collect()));
        }
        tracks.push(track);
    }
    tracks
}

/// Page-type → browseId map from the watchNextRenderer tabs (unselectable
/// tabs are skipped).
pub fn get_tab_browse_ids(watch_next_renderer: &Value) -> serde_json::Map<String, Value> {
    let mut browse_ids = serde_json::Map::new();
    let Some(tabs) = watch_next_renderer.get("tabs").and_then(|t| t.as_array()) else {
        return browse_ids;
    };
    for tab in tabs {
        let Some(tab_renderer) = tab.get("tabRenderer") else { continue };
        if tab_renderer.get("unselectable").is_some() {
            continue;
        }
        let Some(browse_endpoint) = nav::nav(tab, &[nav::P::K("tabRenderer"), nav::P::K("endpoint"), nav::P::K("browseEndpoint")], true) else { continue };
        let Some(browse_id) = browse_endpoint.get("browseId").and_then(|v| v.as_str()) else { continue };
        let Some(page_type) = nav::nav(browse_endpoint, &nav::PAGE_TYPE, true).and_then(|v| v.as_str()).map(|s| s.to_string()) else { continue };
        browse_ids.insert(page_type, serde_json::Value::String(browse_id.to_string()));
    }
    browse_ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track_entry(id: &str, title: &str, length: &str) -> Value {
        json!({
            "playlistPanelVideoRenderer": {
                "videoId": id,
                "title": {"runs": [{"text": title}]},
                "lengthText": {"runs": [{"text": length}]},
                "thumbnail": {"thumbnails": [{"url": "u", "width": 60, "height": 60}]},
                "navigationEndpoint": {
                    "watchEndpoint": {
                        "watchEndpointMusicSupportedConfigs": {
                            "watchEndpointMusicConfig": {"musicVideoType": "MUSIC_VIDEO_TYPE_ATV"}
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn track_fields() {
        let data = track_entry("9mWr4c_ig54", "Foolish Of Me", "3:07");
        let out = parse_watch_track(&data["playlistPanelVideoRenderer"]);
        assert_eq!(out.get("videoId").unwrap(), "9mWr4c_ig54");
        assert_eq!(out.get("title").unwrap(), "Foolish Of Me");
        assert_eq!(out.get("length").unwrap(), "3:07");
        assert_eq!(out.get("videoType").unwrap(), "MUSIC_VIDEO_TYPE_ATV");
    }

    #[test]
    fn playlist_skips_unplayable_and_keeps_counterpart() {
        let results = vec![
            json!({
                "playlistPanelVideoWrapperRenderer": {
                    "primaryRenderer": {
                        "playlistPanelVideoRenderer": {
                            "videoId": "PRIMARY",
                            "title": {"runs": [{"text": "Primary"}]},
                            "lengthText": {"runs": [{"text": "3:07"}]},
                        }
                    },
                    "counterpart": [{
                        "counterpartRenderer": {
                            "playlistPanelVideoRenderer": {
                                "videoId": "COUNTER",
                                "title": {"runs": [{"text": "Counterpart"}]},
                                "lengthText": {"runs": [{"text": "3:07"}]},
                            }
                        }
                    }]
                }
            }),
            json!({
                "playlistPanelVideoRenderer": {
                    "videoId": "UNPLAYABLE",
                    "title": {"runs": [{"text": "Unplayable"}]},
                    "unplayableText": {"runs": [{"text": "Not available"}]},
                }
            }),
            track_entry("KEEP", "Keep", "4:00"),
        ];
        let tracks = parse_watch_playlist(&results);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].get("videoId").unwrap(), "PRIMARY");
        assert_eq!(tracks[0].get("counterpart").unwrap().get("videoId").unwrap(), "COUNTER");
        assert_eq!(tracks[1].get("videoId").unwrap(), "KEEP");
    }

    #[test]
    fn tab_browse_ids_skip_unselectable_tabs() {
        let render = json!({
            "tabs": [
                {
                    "tabRenderer": {
                        "unselectable": {},
                        "endpoint": {"browseEndpoint": {"browseId": "SKIP"}}
                    }
                },
                {
                    "tabRenderer": {
                        "endpoint": {"browseEndpoint": {
                            "browseId": "ALBUMS",
                            "browseEndpointContextSupportedConfigs": {
                                "browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_TRACK_ALBUMS"}
                            }
                        }}
                    }
                }
            ]
        });
        let out = get_tab_browse_ids(&render);
        assert_eq!(out.get("MUSIC_PAGE_TYPE_TRACK_ALBUMS").unwrap(), "ALBUMS");
        assert!(out.get("MUSIC_PAGE_TYPE_TRACK_RELATED").is_none());
    }
}
