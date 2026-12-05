//! Shared parser helpers — port of ytmusicapi/parsers/_utils.py (release 1.12.4).
//!
//! Every parser returns `Option`/lists and skips malformed items; typed
//! structs are only built at the output boundary (see `parse/mod.rs`).

pub mod search;
pub mod song;
pub mod watch;
pub mod album;
pub mod artist;
pub mod playlist;
pub mod library;
pub mod related;

use serde_json::Value;

use crate::ytm::nav;

/// `" • "` — the separator run that marks the split between primary text and
/// secondary text in flexible/fixed column items.
pub fn dot_separator_run() -> serde_json::Value {
    serde_json::json!({ "text": " • " })
}

/// Parse an id+name pair from a sub-run (used for artist credits and album
/// artists). `id` is the browsing browseId; `name` the text.
pub fn parse_id_name(sub_run: Option<&Value>) -> Option<(Option<String>, Option<String>)> {
    let sub_run = sub_run?;
    let id = nav::nav(sub_run, &nav::NAVIGATION_BROWSE_ID, true)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let name = nav::nav(sub_run, &[nav::P::K("text")], true)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    Some((id, name))
}

/// Parse a duration string like "3:45" or "1:02:03" into seconds.
/// Returns `None` for falsy, whitespace-only or non-numeric values.
pub fn parse_duration(duration: Option<&str>) -> Option<i64> {
    let duration = duration?.trim();
    if duration.is_empty() {
        return None;
    }
    let parts: Vec<&str> = duration.split(':').collect();
    if parts.iter().any(|d| !d.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let multipliers: [i64; 3] = [1, 60, 3600];
    let mut secs: i64 = 0;
    for (multiplier, part) in multipliers.iter().zip(parts.iter().rev()) {
        secs += multiplier * part.parse::<i64>().ok()?;
    }
    Some(secs)
}

/// Get the flex-column item at `index` of a responsive-list item.
pub fn get_flex_column_item(item: &Value, index: usize) -> Option<&Value> {
    let columns = nav::nav(item, &[crate::ytm::nav::P::K("flexColumns")], true)?;
    let column = columns.get(index)?;
    let renderer = nav::nav(column, &[crate::ytm::nav::P::K("musicResponsiveListItemFlexColumnRenderer")], true)?;
    let text = nav::nav(renderer, &[crate::ytm::nav::P::K("text")], true)?;
    nav::nav(text, &[crate::ytm::nav::P::K("runs")], true)?;
    Some(renderer)
}

/// Get the fixed-column item at `index` of a responsive-list item.
pub fn get_fixed_column_item(item: &Value, index: usize) -> Option<&Value> {
    let columns = nav::nav(item, &[crate::ytm::nav::P::K("fixedColumns")], true)?;
    let column = columns.get(index)?;
    let renderer = nav::nav(column, &[crate::ytm::nav::P::K("musicResponsiveListItemFixedColumnRenderer")], true)?;
    let text = nav::nav(renderer, &[crate::ytm::nav::P::K("text")], true)?;
    nav::nav(text, &[crate::ytm::nav::P::K("runs")], true)?;
    Some(renderer)
}

/// Get the text at `run_index` of the flex column at `index`.
pub fn get_item_text(item: &Value, index: usize, run_index: usize, none_if_absent: bool) -> Option<String> {
    let column = get_flex_column_item(item, index)?;
    let runs = nav::nav(column, &[crate::ytm::nav::P::K("text"), crate::ytm::nav::P::K("runs")], true)?;
    let runs = runs.as_array()?;
    if none_if_absent && runs.len() < run_index + 1 {
        return None;
    }
    runs.get(run_index)?
        .get("text")
        .and_then(|t| t.as_str())
        .map(|s| s.to_string())
}

/// The index of the DOT_SEPARATOR_RUN in `runs`, or the full length when absent.
pub fn get_dot_separator_index(runs: &[Value]) -> usize {
    let sep = dot_separator_run();
    runs.iter().position(|r| r == &sep).unwrap_or(runs.len())
}

/// In-place replacement helper: pulls shuffle/radio IDs out of the menu.
/// `result` may gain `shuffleId` / `radioId` keys.
pub fn parse_menu_playlists(data: &Value, result: &mut serde_json::Map<String, Value>) {
    let menu_items = match nav::nav(data, &nav::MENU_ITEMS, true) {
        Some(items) => items,
        None => return,
    };
    let items = match menu_items.as_array() {
        Some(i) => i,
        None => return,
    };
    for item in items {
        let mnir = match item.get(nav::MNIR) {
            Some(mnir) => mnir,
            None => continue,
        };
        let icon = nav::nav(mnir, &nav::ICON_TYPE, true).and_then(|v| v.as_str());
        let watch_key = match icon {
            Some("MUSIC_SHUFFLE") => "shuffleId",
            Some("MIX") => "radioId",
            _ => continue,
        };
        let watch_id = nav::nav(mnir, &[crate::ytm::nav::P::K("navigationEndpoint"), crate::ytm::nav::P::K("watchPlaylistEndpoint"), crate::ytm::nav::P::K("playlistId")], true)
            .or_else(|| nav::nav(mnir, &[crate::ytm::nav::P::K("navigationEndpoint"), crate::ytm::nav::P::K("watchEndpoint"), crate::ytm::nav::P::K("playlistId")], true))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if let Some(id) = watch_id {
            result.insert(watch_key.to_string(), Value::String(id));
        }
    }
}


/// Artist list from alternating runs (every other one is an artist;
/// every other one is a separator). `id` is the browseId when present.
pub fn parse_artists_runs(runs: &[Value]) -> Vec<serde_json::Value> {
    let mut artists = Vec::new();
    // Defensive: the reference indexes j * 2 blindly; guard the index.
    for j in 0..=(runs.len() / 2) {
        let Some(run) = runs.get(j * 2) else { break };
        let Some(name) = run.get("text").and_then(|t| t.as_str()) else { continue };
        let id = nav::nav(run, &nav::NAVIGATION_BROWSE_ID, true)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        artists.push(serde_json::json!({"name": name, "id": id}));
    }
    artists
}

/// Playlist id for an album from a play button command. Returns `None` when
/// the data has no playlist id or `data` is empty.
pub fn parse_album_playlistid_if_exists(data: Option<&Value>) -> Option<String> {
    let data = data?;
    nav::nav(data, &nav::WATCH_PID, true)
        .or_else(|| nav::nav(data, &nav::WATCH_PLAYLIST_ID, true))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Find the first object in `items` that contains `key` (e.g. a button
/// whose key is the renderer name, like `musicPlayButtonRenderer`).
pub fn find_object_by_key<'a>(items: &'a [Value], key: &str) -> Option<&'a Value> {
    items
        .iter()
        .find(|item| item.get(key).is_some())
}

/// `to_int` — strip non-digits and parse; None when no digits remain.
pub fn to_int(string: &str) -> Option<i64> {
    let digits: String = string.chars().filter(|c| c.to_digit(10).is_some()).collect();
    if digits.is_empty() { return None; }
    digits.parse::<i64>().ok()
}

/// `parse_description_runs` — join run texts and collect per-run url when the
/// run carries a `navigationEndpoint.urlEndpoint.url` link.
pub fn parse_description_runs(runs: Option<&Value>) -> (String, Vec<serde_json::Value>) {
    let Some(runs) = runs else { return (String::new(), Vec::new()); };
    let Some(runs) = runs.as_array() else { return (String::new(), Vec::new()); };
    let mut description = String::new();
    let mut description_runs = Vec::new();
    for run in runs {
        let Some(text) = run.get("text").and_then(|t| t.as_str()) else { continue };
        description.push_str(text);
        let mut description_run = serde_json::json!({"text": text});
        if let Some(url) = nav::nav(run, &[nav::P::K("navigationEndpoint"), nav::P::K("urlEndpoint"), nav::P::K("url")], true)
            .and_then(|v| v.as_str())
        {
            description_run["url"] = Value::String(url.to_string());
        }
        description_runs.push(description_run);
    }
    (description, description_runs)
}

/// Sum `duration_seconds` over the item's `tracks` array.
pub fn sum_total_duration(item: &Value) -> i64 {
    let Some(tracks) = item.get("tracks").and_then(|t| t.as_array()) else { return 0; };
    tracks
        .iter()
        .filter_map(|track| track.get("duration_seconds").and_then(|v| v.as_i64()))
        .sum()
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn artists_runs_extracts_every_other_run() {
        let runs = vec![
            json!({"text": "Eminem", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCens"}}}),
            json!({"text": " • "}),
            json!({"text": "JID", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCjd"}}}),
        ];
        let artists = parse_artists_runs(&runs);
        assert_eq!(artists.len(), 2);
        assert_eq!(artists[0]["name"], "Eminem");
        assert_eq!(artists[0]["id"], "UCens");
        assert_eq!(artists[1]["name"], "JID");
    }

    #[test]
    fn album_playlistid_reads_watch_play_and_watch_playlist_paths() {
        let data = Some(json!({"watchPlaylistEndpoint": {"playlistId": "OLAK5uy_p"}}));
        assert_eq!(parse_album_playlistid_if_exists(data.as_ref()), Some("OLAK5uy_p".to_string()));
        let alt = Some(json!({"watchEndpoint": {"playlistId": "VL123"}}));
        assert_eq!(parse_album_playlistid_if_exists(alt.as_ref()), Some("VL123".to_string()));
        assert_eq!(parse_album_playlistid_if_exists(None), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duration_parses() {
        assert_eq!(parse_duration(Some("3:45")), Some(225));
        assert_eq!(parse_duration(Some("1:02:03")), Some(3723));
        assert_eq!(parse_duration(Some("")), None);
        assert_eq!(parse_duration(Some("  ")), None);
        assert_eq!(parse_duration(Some("a:02")), None);
        assert_eq!(parse_duration(None), None);
    }

    #[test]
    fn separator_index() {
        let sep = dot_separator_run();
        let runs = vec![json!({"text": "a"}), sep.clone(), json!({"text": "b"})];
        assert_eq!(get_dot_separator_index(&runs), 1);
        assert_eq!(get_dot_separator_index(&runs[..1]), 1);
    }
}
