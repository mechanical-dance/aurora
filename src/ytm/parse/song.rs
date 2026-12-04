//! Song parsing — port of ytmusicapi/parsers/songs.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

/// A run classified the way the reference `parse_song_run` classifies it.
#[derive(Debug, Clone, PartialEq)]
pub enum SongRun {
    Duration(String),
    Year(String),
    Views(String),
    Artist { name: String, id: Option<String> },
    Album { name: String, id: Option<String> },
}

/// Strip the leading views-word (non-latin) or bidi mark from a view-count
/// string. Returns the bare count ("1.7B", "17억회") or `None` for non-views
/// text and for bare ASCII artist tokens.
pub fn parse_views(text: &str) -> Option<String> {
    todo!()
}

/// Classify a single run into duration/year/views/artist/album.
/// Returns `None` if the run has no usable text.
pub fn parse_song_run(run: &Value) -> Option<SongRun> {
    todo!()
}

/// Walk `runs` and collect `album`, `artists`, `views`, `duration`,
/// `duration_seconds` and `year` into a dict.
///
/// `skip_type_spec`: skip a leading unlinked "Song"/"Album" type specifier
/// (e.g. "Song • Eminem") — the type marker is not parsed as an artist.
pub fn parse_song_runs(runs: &[Value], skip_type_spec: bool) -> serde_json::Map<String, Value> {
    todo!()
}

/// Parse the artist list of a flex column item.
pub fn parse_song_artists(data: &Value, index: usize) -> Vec<serde_json::Value> {
    todo!()
}

/// Play-counter-style views parse for a sub-run; `None` for ordinary text.
pub fn parse_song_art(data: &Value, index: usize) -> Option<serde_json::Value> {
    todo!()
}

/// likeStatus from the toggle/like service endpoint.
/// Returns the like status the reference returns ("LIKE" / "INDIFFERENT").
pub fn parse_like_status(service: &Value) -> Option<String> {
    todo!()
}

/// Context-menu data: `inLibrary`, `feedbackTokens`, `pinnedToListenAgain`,
/// `listenAgainFeedbackTokens`, `feedbackToken`.
pub fn parse_song_menu_data(data: &Value) -> serde_json::Map<String, Value> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn linked(name: &str, browse_id: &str) -> Value {
        json!({
            "text": name,
            "navigationEndpoint": {
                "browseEndpoint": {"browseId": browse_id}
            }
        })
    }

    const DOT: &str = " • ";

    fn dot() -> Value {
        json!({"text": DOT})
    }

    #[test]
    fn views_bare_count() {
        assert_eq!(parse_views("1.7B views").as_deref(), Some("1.7B"));
        assert_eq!(parse_views("1,234,567 views").as_deref(), Some("1,234,567"));
        assert_eq!(parse_views("340 views").as_deref(), Some("340"));
    }

    #[test]
    fn views_nbsp_separated() {
        assert_eq!(parse_views("1,7\u{a0}Mrd. Aufrufe").as_deref(), Some("1,7\u{a0}Mrd."));
        assert_eq!(parse_views("88\u{a0}k\u{a0}vues").as_deref(), Some("88\u{a0}k"));
    }

    #[test]
    fn views_cjk_unseparated() {
        assert_eq!(parse_views("3406万回視聴").as_deref(), Some("3406万回視聴"));
        assert_eq!(parse_views("747万次观看").as_deref(), Some("747万次观看"));
        assert_eq!(parse_views("1.7\u{a0}مليار").as_deref(), Some("1.7\u{a0}مليار"));
    }

    #[test]
    fn views_with_leading_word() {
        assert_eq!(parse_views("조회수 17억회").as_deref(), Some("17억회"));
        assert_eq!(parse_views("조회수 340회").as_deref(), Some("340회"));
        assert_eq!(parse_views("觀看次數：17億次").as_deref(), Some("17億次"));
        assert_eq!(parse_views("播放次數：4505").as_deref(), Some("4505"));
        assert_eq!(parse_views("播放次数：3908万").as_deref(), Some("3908万"));
        assert_eq!(parse_views("再生回数 4.3億 回").as_deref(), Some("4.3億"));
    }

    #[test]
    fn views_not_views() {
        assert_eq!(parse_views("2Pac"), None);
        assert_eq!(parse_views("The Wolfpack"), None);
        assert_eq!(parse_views("aap"), None);
    }

    #[test]
    fn run_classifies_duration_year_views() {
        assert_eq!(parse_song_run(&json!({"text": "3:48"})), Some(SongRun::Duration("3:48".into())));
        assert_eq!(parse_song_run(&json!({"text": "1:23:45"})), Some(SongRun::Duration("1:23:45".into())));
        assert_eq!(parse_song_run(&json!({"text": "2020"})), Some(SongRun::Year("2020".into())));
        assert_eq!(parse_song_run(&json!({"text": "5.4K views"})), Some(SongRun::Views("5.4K".into())));
    }

    #[test]
    fn run_classifies_linked_artist_and_album() {
        assert_eq!(
            parse_song_run(&linked("Eminem", "UCedvOgsKFzcK3hA5taf3KoQ")),
            Some(SongRun::Artist { name: "Eminem".into(), id: Some("UCedvOgsKFzcK3hA5taf3KoQ".into()) })
        );
        assert_eq!(
            parse_song_run(&linked("Album", "MPREb_x")),
            Some(SongRun::Album { name: "Album".into(), id: Some("MPREb_x".into()) })
        );
        assert_eq!(
            parse_song_run(&linked("Remastered", "release_detail_x")),
            Some(SongRun::Album { name: "Remastered".into(), id: Some("release_detail_x".into()) })
        );
    }

    #[test]
    fn run_classifies_unlinked_artist() {
        assert_eq!(
            parse_song_run(&json!({"text": "2Pac"})),
            Some(SongRun::Artist { name: "2Pac".into(), id: None })
        );
    }

    #[test]
    fn runs_collects_artists_duration_year_views_album() {
        let runs = vec![
            linked("Eminem", "UCedvOgsKFzcK3hA5taf3KoQ"),
            dot(),
            linked("Album", "MPREb_x"),
            dot(),
            json!({"text": "3:48"}),
            dot(),
            json!({"text": "2020"}),
            dot(),
            json!({"text": "1.7B views"}),
        ];
        let out = parse_song_runs(&runs, false);
        assert_eq!(out.get("artists").unwrap().as_array().unwrap().len(), 1);
        assert_eq!(out.get("album").unwrap()["name"], "Album");
        assert_eq!(out.get("duration").unwrap(), "3:48");
        assert_eq!(out.get("duration_seconds").unwrap(), 228);
        assert_eq!(out.get("year").unwrap(), "2020");
        assert_eq!(out.get("views").unwrap(), "1.7B");
    }

    #[test]
    fn runs_skip_type_spec_before_artist() {
        let runs = vec![
            json!({"text": "Song"}),
            dot(),
            linked("Eminem", "UCedvOgsKFzcK3hA5taf3KoQ"),
            dot(),
            json!({"text": "2:16"}),
        ];
        let out = parse_song_runs(&runs, true);
        let artists = out.get("artists").unwrap().as_array().unwrap();
        assert_eq!(artists[0]["name"], "Eminem");
        assert_eq!(out.get("duration").unwrap(), "2:16");
    }

    #[test]
    fn runs_skip_type_spec_when_no_artist() {
        let runs = vec![
            json!({"text": "Song"}),
            dot(),
            json!({"text": "2:16"}),
            json!({"text": ""}),
            json!({"text": "5.4K plays"}),
        ];
        let out = parse_song_runs(&runs, true);
        assert!(out.get("artists").is_none());
        assert_eq!(out.get("duration").unwrap(), "2:16");
        assert_eq!(out.get("views").unwrap(), "5.4K");
    }

    #[test]
    fn runs_linked_leading_artist_survives_skip_type_spec() {
        let runs = vec![linked("Eminem", "UCedvOgsKFzcK3hA5taf3KoQ"), dot(), json!({"text": "2:16"})];
        let out = parse_song_runs(&runs, true);
        assert_eq!(out["artists"][0]["name"], "Eminem");
    }

    #[test]
    fn like_status_like_and_indifferent() {
        let like = json!({"likeEndpoint": {"status": "LIKE"}});
        assert_eq!(parse_like_status(&like).as_deref(), Some("INDIFFERENT"));
        let indifferent = json!({"likeEndpoint": {"status": "INDIFFERENT"}});
        assert_eq!(parse_like_status(&indifferent).as_deref(), Some("LIKE"));
    }

    #[test]
    fn menu_data_pinned_not_yet_pinned() {
        let data = json!({
            "menu": {"menuRenderer": {"items": [
                {"toggleMenuServiceItemRenderer": {
                    "defaultIcon": {"iconType": "KEEP"},
                    "isToggled": false,
                    "defaultServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "PIN-TOKEN"}},
                    "toggledServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "UNPIN-TOKEN"}}
                }}
            ]}}
        });
        let out = parse_song_menu_data(&data);
        assert_eq!(out.get("pinnedToListenAgain").unwrap(), false);
        let tokens = out.get("listenAgainFeedbackTokens").unwrap();
        assert_eq!(tokens["pin"], "PIN-TOKEN");
        assert_eq!(tokens["unpin"], "UNPIN-TOKEN");
    }

    #[test]
    fn menu_data_library_add_and_remove() {
        let data = json!({
            "menu": {"menuRenderer": {"items": [
                {"toggleMenuServiceItemRenderer": {
                    "defaultIcon": {"iconType": "BOOKMARK_BORDER"},
                    "isToggled": false,
                    "defaultServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "ADD-TOKEN"}},
                    "toggledServiceEndpoint": {"feedbackEndpoint": {"feedbackToken": "REMOVE-TOKEN"}}
                }}
            ]}}
        });
        let out = parse_song_menu_data(&data);
        assert_eq!(out.get("inLibrary").unwrap(), false);
        let tokens = out.get("feedbackTokens").unwrap();
        assert_eq!(tokens["add"], "ADD-TOKEN");
        assert_eq!(tokens["remove"], "REMOVE-TOKEN");
    }

    #[test]
    fn menu_data_absent() {
        assert!(parse_song_menu_data(&json!({})).is_empty());
    }
}
