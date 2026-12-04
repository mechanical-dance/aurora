//! Watch parsers — port of ytmusicapi/parsers/watch.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

/// Parse a single track in a watch playlist.
pub fn parse_watch_track(data: &Value) -> serde_json::Map<String, Value> {
    todo!()
}

/// Parse the playlist contents of the `next` endpoint.
pub fn parse_watch_playlist(results: &[Value]) -> Vec<serde_json::Map<String, Value>> {
    todo!()
}

/// Page-type → browseId map from the watchNextRenderer tabs (unselectable
/// tabs are skipped).
pub fn get_tab_browse_ids(watch_next_renderer: &Value) -> serde_json::Map<String, Value> {
    todo!()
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
