//! Radio (`next`) fetch — port of the reference `get_watch_playlist` radio
//! branch. The watch playlist endpoint is posted with `radio: true`; the
//! returned renderer's queue contents are parsed into [`MediaItem`]s.

use serde_json::Value;

use crate::models::{MediaItem, SourceType};
use crate::ytm::client::YtmClient;
use crate::ytm::endpoints;
use crate::ytm::nav::{self, P};
use crate::ytm::parse::watch;
use crate::ytm::YtmError;

/// Fetch the radio playlist for `video_id` via the `next` endpoint.
///
/// Tracks missing a `videoId` are skipped (the reference drops them via
/// `filter(bool)`); tracks whose `title`/`artists`/`album` are absent fall
/// back to empty strings, mirroring the library index job. The current
/// track is the caller's responsibility to exclude (the radio continues
/// the queue from it).
pub fn fetch_radio_songs(client: &YtmClient, video_id: &str) -> Result<Vec<MediaItem>, YtmError> {
    let body = endpoints::watch_body(Some(video_id), None, false, true)?;
    let response = client.post("next", &body, None)?;
    parse_radio_response(&response)
}

/// Parse the raw `next` response body into radio songs. Split out from the
/// network call so tests can drive it without a transport.
pub fn parse_radio_response(response: &Value) -> Result<Vec<MediaItem>, YtmError> {
    let watch_next = nav::nav(
        response,
        &[
            P::K("contents"),
            P::K("singleColumnMusicWatchNextResultsRenderer"),
            P::K("tabbedRenderer"),
            P::K("watchNextTabbedResultsRenderer"),
        ],
        true,
    )
    .ok_or_else(|| YtmError::Parse("no watchNextTabbedResultsRenderer in response".to_string()))?;

    let mut path = Vec::new();
    path.extend(nav::TAB_CONTENT.iter().copied());
    path.push(P::K("musicQueueRenderer"));
    path.push(P::K("content"));
    path.push(P::K("playlistPanelRenderer"));

    let results = nav::nav(watch_next, &path, true)
        .ok_or_else(|| YtmError::Parse("no musicQueueRenderer/content/playlistPanelRenderer in response".to_string()))?;
    let contents = results
        .get("contents")
        .and_then(|c| c.as_array())
        .ok_or_else(|| YtmError::Parse("no contents array in playlistPanelRenderer".to_string()))?;

    let tracks = watch::parse_watch_playlist(contents);

    let mut items = Vec::new();
    for track in tracks {
        let Some(vid) = track.get("videoId").and_then(|v| v.as_str()).map(|s| s.to_string()) else {
            continue;
        };
        let title = track.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let artist = track
            .get("artists")
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .and_then(|a| a.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let album = track
            .get("album")
            .and_then(|a| a.get("name"))
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_string();
        let duration_secs = track.get("duration_seconds").and_then(|d| d.as_i64()).unwrap_or(0);
        let mut item = MediaItem::new(title, artist, album, duration_secs, SourceType::YouTubeMusic, None);
        item.id = format!("yt:{}", vid);
        item.yt_video_id = Some(vid);
        items.push(item);
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track(video: &str, title: &str) -> Value {
        json!({
            "playlistPanelVideoRenderer": {
                "videoId": video,
                "title": {"runs": [{"text": title}]},
                "lengthText": {"runs": [{"text": "3:07"}]},
                "longBylineText": {"runs": [
                    {"text": "Artist", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCaaa"}}},
                    {"text": "•"},
                    {"text": "Album", "navigationEndpoint": {"browseEndpoint": {"browseId": "MPRE123"}}},
                ]},
            }
        })
    }

    fn radio_response(contents: Vec<Value>) -> Value {
        json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                {"tabRenderer": {"content": {
                                    "musicQueueRenderer": {
                                        "content": {
                                            "playlistPanelRenderer": {
                                                "contents": contents
                                            }
                                        }
                                    }
                                }}},
                                {"tabRenderer": {"content": {}}}
                            ]
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn parse_radio_response_maps_tracks_to_media_items() {
        let response = radio_response(vec![track("vid1", "Song One"), track("vid2", "Song Two")]);
        let items = parse_radio_response(&response).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Song One");
        assert_eq!(items[0].artist, "Artist");
        assert_eq!(items[0].album, "Album");
        assert_eq!(items[0].yt_video_id.as_deref(), Some("vid1"));
        assert_eq!(items[0].id, "yt:vid1");
        assert_eq!(items[1].yt_video_id.as_deref(), Some("vid2"));
    }

    #[test]
    fn parse_radio_response_skips_tracks_without_video_id() {
        let no_video_id = json!({
            "playlistPanelVideoRenderer": {
                "title": {"runs": [{"text": "No video id"}]},
            }
        });
        let response = radio_response(vec![no_video_id, track("vid1", "Kept")]);
        let items = parse_radio_response(&response).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Kept");
    }

    #[test]
    fn parse_radio_response_errors_without_playlist_content() {
        let response = json!({"contents": {}});
        assert!(parse_radio_response(&response).is_err());
    }
}
