//! Song parsing — port of ytmusicapi/parsers/songs.py (release 1.12.4).
//!
//! Worker implements the port. Failing tests are written by Inkling first.

use serde_json::Value;

use crate::ytm::nav;
use crate::ytm::parse::{dot_separator_run, get_flex_column_item, get_item_text, parse_artists_runs, parse_duration};

/// A run classified the way the reference `parse_song_run` classifies it.
#[derive(Debug, Clone, PartialEq)]
pub enum SongRun {
    Duration(String),
    Year(String),
    Views(String),
    Artist { name: String, id: Option<String> },
    Album { name: String, id: Option<String> },
}

/// Classify a single run into duration/year/views/artist/album.
/// Returns `None` if the run has no usable text.
fn is_duration(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn is_year(text: &str) -> bool {
    text.len() == 4 && text.chars().all(|c| c.is_ascii_digit())
}

/// Strip the leading views-word (non-latin) or bidi mark from a view-count
/// string. Returns the bare count ("1.7B", "17억회") or `None` for non-views
/// text and for bare ASCII artist tokens.
pub fn parse_views(text: &str) -> Option<String> {
    // Only for non-latin scripts: "Maroon 5" is indistinguishable from a prefixed count.
    let mut prefixed = false;
    let mut text_buf = text.to_string();
    if !text.chars().any(|c| c.is_ascii_alphabetic()) {
        let chars: Vec<char> = text.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            let in_class = c.is_whitespace()
                || c == ':'
                || c == '\u{ff1a}'
                || ('\u{200e}'..='\u{200f}').contains(&c)
                || ('\u{202a}'..='\u{202e}').contains(&c);
            if in_class {
                let prefix_ok = chars[..i].iter().all(|&c| !c.is_ascii_digit());
                if prefix_ok {
                    text_buf = chars[i + 1..].iter().collect();
                    prefixed = true;
                }
                break;
            }
        }
    }
    if !text_buf.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    // A bare ASCII token like "2Pac" is an artist, not a view count with a stripped word.
    if !prefixed && text_buf.is_ascii() && !text_buf.contains(' ') {
        return None;
    }
    // \xa0 glues number and magnitude ("1,7\xa0Mrd. Aufrufe"), some locales use it before
    // the views word too ("88\xa0k\xa0vues"); CJK has no separator.
    let head: Vec<&str> = text_buf.split(' ').next().unwrap_or("").split('\u{a0}').collect();
    let head2: Vec<&str> = head.into_iter().take(2).collect();
    if head2.is_empty() {
        return None;
    }
    Some(head2.join("\u{a0}"))
}

/// Classify a single run into duration/year/views/artist/album.
/// Returns `None` if the run has no usable text.
pub fn parse_song_run(run: &Value) -> Option<SongRun> {
    let text = run.get("text").and_then(|v| v.as_str())?;
    if run.get("navigationEndpoint").is_some() {
        let id = nav::nav(run, &nav::NAVIGATION_BROWSE_ID, true)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let name = text.to_string();
        if let Some(id) = id.as_deref() {
            if id.starts_with("MPRE") || id.contains("release_detail") {
                return Some(SongRun::Album { name, id: Some(id.to_string()) });
            }
        }
        return Some(SongRun::Artist { name, id });
    }
    if is_duration(text) {
        return Some(SongRun::Duration(text.to_string()));
    }
    if is_year(text) {
        return Some(SongRun::Year(text.to_string()));
    }
    if let Some(views) = parse_views(text) {
        return Some(SongRun::Views(views));
    }
    Some(SongRun::Artist { name: text.to_string(), id: None })
}

/// Walk `runs` and collect `album`, `artists`, `views`, `duration`,
/// `duration_seconds` and `year` into a dict.
///
/// `skip_type_spec`: skip a leading unlinked "Song"/"Album" type specifier
/// (e.g. "Song • Eminem") — the type marker is not parsed as an artist.
pub fn parse_song_runs(runs: &[Value], skip_type_spec: bool) -> serde_json::Map<String, Value> {
    let mut runs_vec = runs.to_vec();
    if skip_type_spec
        && runs_vec.len() > 2
        && runs_vec[0].get("navigationEndpoint").is_none()
        && matches!(parse_song_run(&runs_vec[0]), Some(SongRun::Artist { .. }))
        && runs_vec[1] == dot_separator_run()
        && matches!(parse_song_run(&runs_vec[2]), Some(SongRun::Artist { .. } | SongRun::Duration(_) | SongRun::Views(_) | SongRun::Year(_)))
    {
        runs_vec = runs_vec[2..].to_vec();
    }
    let mut out = serde_json::Map::new();
    for (i, run) in runs_vec.iter().enumerate() {
        if i % 2 == 1 {
            continue; // uneven items are always separators
        }
        let Some(parsed) = parse_song_run(run) else { continue };
        match parsed {
            SongRun::Album { name, id } => {
                out.insert("album".to_string(), serde_json::json!({"name": name, "id": id}));
            }
            SongRun::Artist { name, id } => {
                let entry = out
                    .entry("artists".to_string())
                    .or_insert_with(|| serde_json::json!([]));
                if let Some(arr) = entry.as_array_mut() {
                    arr.push(serde_json::json!({"name": name, "id": id}));
                }
            }
            SongRun::Views(views) => {
                out.insert("views".to_string(), serde_json::Value::String(views));
            }
            SongRun::Duration(duration) => {
                out.insert("duration".to_string(), serde_json::Value::String(duration.clone()));
                out.insert(
                    "duration_seconds".to_string(),
                    serde_json::Value::from(
                        parse_duration(Some(&duration)).unwrap_or(0),
                    ),
                );
            }
            SongRun::Year(year) => {
                out.insert("year".to_string(), serde_json::Value::String(year));
            }
        }
    }
    out
}

/// Parse the artist list of a flex column item.
pub fn parse_song_artists(data: &Value, index: usize) -> Vec<serde_json::Value> {
    let Some(flex_item) = get_flex_column_item(data, index) else {
        return Vec::new();
    };
    let Some(runs) = flex_item
        .get("text")
        .and_then(|t| t.get("runs"))
        .and_then(|r| r.as_array())
    else {
        return Vec::new();
    };
    parse_artists_runs(runs)
}

/// Parse the album at flex-column `index`: `{"name": ..., "id": ...}`.
pub fn parse_song_album(data: &Value, index: usize) -> Option<serde_json::Value> {
    let flex_item = get_flex_column_item(data, index)?;
    let browse_id = nav::nav(flex_item, &[
        crate::ytm::nav::P::K("text"),
        crate::ytm::nav::P::K("runs"),
        crate::ytm::nav::P::I(0),
        crate::ytm::nav::P::K("navigationEndpoint"),
        crate::ytm::nav::P::K("browseEndpoint"),
        crate::ytm::nav::P::K("browseId"),
    ], true)
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());
    Some(serde_json::json!({
        "name": get_item_text(data, index, 0, false),
        "id": browse_id,
    }))
}

/// Play-counter-style views parse for a sub-run; `None` for ordinary text.
pub fn parse_song_art(data: &Value, index: usize) -> Option<serde_json::Value> {
    let flex_item = get_flex_column_item(data, index)?;
    let browse_id = nav::nav(flex_item, &[
        crate::ytm::nav::P::K("text"),
        crate::ytm::nav::P::K("runs"),
        crate::ytm::nav::P::I(0),
        crate::ytm::nav::P::K("navigationEndpoint"),
        crate::ytm::nav::P::K("browseEndpoint"),
        crate::ytm::nav::P::K("browseId"),
    ], true)
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());
    Some(serde_json::json!({
        "name": get_item_text(data, index, 0, false),
        "id": browse_id,
    }))
}

/// likeStatus from the toggle/like service endpoint.
/// Returns the like status the reference returns ("LIKE" / "INDIFFERENT").
pub fn parse_like_status(service: &Value) -> Option<String> {
    let status = service
        .get("likeEndpoint")
        .and_then(|l| l.get("status"))
        .and_then(|s| s.as_str())?;
    match status {
        "LIKE" => Some("INDIFFERENT".to_string()),
        "INDIFFERENT" => Some("LIKE".to_string()),
        _ => None,
    }
}

/// Context-menu data: `inLibrary`, `feedbackTokens`, `pinnedToListenAgain`,
/// `listenAgainFeedbackTokens`, `feedbackToken`.
pub fn parse_song_menu_data(data: &Value) -> serde_json::Map<String, Value> {
    let mut song_data = serde_json::Map::new();
    if data.get("menu").is_none() {
        return song_data;
    }
    let Some(menu_items) = nav::nav(data, &nav::MENU_ITEMS, true).and_then(|v| v.as_array()) else {
        return song_data;
    };
    for item in menu_items {
        let menu_item = nav::nav(item, &[crate::ytm::nav::P::K("toggleMenuServiceItemRenderer")], true)
            .or_else(|| nav::nav(item, &[crate::ytm::nav::P::K("menuServiceItemRenderer")], true));
        let Some(menu_item) = menu_item else { continue };
        song_data.entry("inLibrary".to_string()).or_insert_with(|| serde_json::json!(false));
        song_data
            .entry("pinnedToListenAgain".to_string())
            .or_insert_with(|| serde_json::json!(false));

        let current_icon_type = nav::nav(menu_item, &[crate::ytm::nav::P::K("defaultIcon"), crate::ytm::nav::P::K("iconType")], true)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                nav::nav(menu_item, &[crate::ytm::nav::P::K("icon"), crate::ytm::nav::P::K("iconType")], true)
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
            });

        let feedback_token = |endpoint_type: &'static str| -> Option<String> {
            nav::nav(menu_item, &[
                crate::ytm::nav::P::K(endpoint_type),
                crate::ytm::nav::P::K("feedbackEndpoint"),
                crate::ytm::nav::P::K("feedbackToken"),
            ], true)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
        };

        let is_toggled = menu_item.get("isToggled").and_then(|v| v.as_bool()).unwrap_or(false);

        match current_icon_type.as_deref() {
            Some("KEEP") => {
                song_data.insert("pinnedToListenAgain".to_string(), serde_json::json!(is_toggled));
                song_data.insert("listenAgainFeedbackTokens".to_string(), serde_json::json!({
                    "pin": feedback_token("defaultServiceEndpoint"),
                    "unpin": feedback_token("toggledServiceEndpoint"),
                }));
            }
            Some("KEEP_OFF") => {
                song_data.insert("pinnedToListenAgain".to_string(), serde_json::json!(true));
                song_data.insert("listenAgainFeedbackTokens".to_string(), serde_json::json!({
                    "pin": feedback_token("toggledServiceEndpoint"),
                    "unpin": feedback_token("defaultServiceEndpoint"),
                }));
            }
            Some("BOOKMARK_BORDER") => {
                song_data.insert("inLibrary".to_string(), serde_json::json!(is_toggled));
                song_data.insert("feedbackTokens".to_string(), serde_json::json!({
                    "add": feedback_token("defaultServiceEndpoint"),
                    "remove": feedback_token("toggledServiceEndpoint"),
                }));
            }
            Some("BOOKMARK") => {
                song_data.insert("inLibrary".to_string(), serde_json::json!(true));
                song_data.insert("feedbackTokens".to_string(), serde_json::json!({
                    "add": feedback_token("toggledServiceEndpoint"),
                    "remove": feedback_token("defaultServiceEndpoint"),
                }));
            }
            Some("REMOVE_FROM_HISTORY") => {
                song_data.insert("feedbackToken".to_string(), serde_json::json!(feedback_token("serviceEndpoint")));
            }
            _ => {}
        }
    }
    song_data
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
