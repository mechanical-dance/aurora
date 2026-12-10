//! Related-artists shelf parser (N4b) — "Fans might also like" style shelf on an
//! artist page: musicCarouselShelfRenderer with musicTwoRowItemRenderer items.
//!
//! `related_shelf(response) -> Option<Value>` returns `{ "title": <header
//! text>, "items": [ { "title": <title text>, "browseId": <browseId>,
//! "subtitle": <concatenated subtitle run text> }, ... ] }`.

use serde_json::Value;

use crate::ytm::nav;

/// Find the related ("Fans might also like") shelf in an artist page response
/// and parse it. Returns None when the page has no such shelf.
pub fn related_shelf(response: &Value) -> Option<Value> {
    let contents = nav::nav(response, &[
        nav::P::K("contents"),
        nav::P::K("singleColumnBrowseResultsRenderer"),
        nav::P::K("tabs"),
        nav::P::I(0),
        nav::P::K("tabRenderer"),
        nav::P::K("content"),
        nav::P::K("sectionListRenderer"),
        nav::P::K("contents"),
    ], true).or_else(|| {
        nav::nav(response, &[
            nav::P::K("contents"),
            nav::P::K("twoColumnBrowseResultsRenderer"),
            nav::P::K("tabs"),
            nav::P::I(0),
            nav::P::K("tabRenderer"),
            nav::P::K("content"),
            nav::P::K("sectionListRenderer"),
            nav::P::K("contents"),
        ], true)
    });
    let array = contents.and_then(|c| c.as_array())?;
    let shelf = array.iter().find_map(|item| {
        let shelf = item.get("musicCarouselShelfRenderer")?;
        let header_title = nav::nav(shelf, &nav::CAROUSEL_TITLE, true)
            .and_then(|run| run.get("text"))
            .and_then(|t| t.as_str());
        if header_title == Some("Fans might also like") {
            Some(shelf)
        } else {
            None
        }
    })?;

    let title_text = nav::nav(shelf, &nav::CAROUSEL_TITLE, true)
        .and_then(|run| run.get("text"))
        .and_then(|t| t.as_str())
        .unwrap_or("Fans might also like");

    Some(serde_json::json!({
        "title": title_text.to_string(),
        "items": parse_shelf_items(shelf),
    }))
}

/// Parse the item list of a related shelf. Returns the parsed items (an empty
/// array when the shelf has none); the callers return `None` when the
/// matching shelf is absent.
fn parse_shelf_items(shelf: &Value) -> Vec<Value> {
    let Some(items) = nav::nav(shelf, &[nav::P::K("contents")], true)
        .and_then(|c| c.as_array())
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(parse_shelf_item)
        .collect()
}

/// Parse a single two-row carousel item. Skips items without a
/// `musicTwoRowItemRenderer` or without a title run text.
fn parse_shelf_item(item: &Value) -> Option<Value> {
    let renderer = nav::nav(item, &[nav::P::K("musicTwoRowItemRenderer")], true)?;
    let title_text = nav::nav(renderer, &[
        nav::P::K("title"),
        nav::P::K("runs"),
        nav::P::I(0),
        nav::P::K("text"),
    ], true)
    .and_then(|t| t.as_str())?;
    let browse_id = nav::nav(renderer, &[
        nav::P::K("title"),
        nav::P::K("runs"),
        nav::P::I(0),
        nav::P::K("navigationEndpoint"),
        nav::P::K("browseEndpoint"),
        nav::P::K("browseId"),
    ], true)
    .and_then(|v| v.as_str())
    .map(|s| s.to_string());
    let subtitle = nav::nav(renderer, &nav::SUBTITLE_RUNS, true)
        .and_then(|runs| runs.as_array())
        .map(|runs| {
            let mut subtitle = String::new();
            for run in runs {
                if let Some(text) = run.get("text").and_then(|t| t.as_str()) {
                    subtitle.push_str(text);
                }
            }
            subtitle
        })
        .unwrap_or_default();
    Some(serde_json::json!({
        "title": title_text.to_string(),
        "browseId": browse_id,
        "subtitle": subtitle,
    }))
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn read_fixture(name: &str) -> Option<Value> {
        let path = format!("tests/ytm/{}", name);
        let text = std::fs::read_to_string(&path).ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    #[test]
    fn related_shelf_matches_golden_artist1() {
        let Some(doc) = read_fixture("2026_05_get_artist1.json") else { return };
        let out = related_shelf(&doc).expect("artist1 should have a related shelf");
        assert_eq!(out["title"], "Fans might also like");
        let items = out["items"].as_array().expect("items must be an array");
        assert_eq!(items.len(), 7);
        let want = [
            ("Kasane Teto", "UCmwz6ogzQqq4FIYv7uLQAXQ", "29.6K subscribers"),
            ("Kagamine Rin", "UCNw5VZaVT0VcL89nGCISYag", "26.2K subscribers"),
            ("Kairiki Bear", "UCVabUP125D3UyIicCGEOFQw", "2.61M monthly audience"),
            ("柊マグネタイト", "UCCra885w7TxULX0a-s3PKhQ", "12.3M monthly audience"),
            ("DECO*27", "UCEAh-jw5U5L-Lx2zz0So-Eg", "27M monthly audience"),
            ("Satsuki", "UCFQwlbXuZQLsnUcL01Ip6_w", "7.14M monthly audience"),
            ("PinocchioP", "UC5wuMuauYXlJWp0_LZyWG1w", "9.22M monthly audience"),
        ];
        for (i, (title, browse_id, subtitle)) in want.iter().enumerate() {
            assert_eq!(items[i]["title"], *title, "item {i} title");
            assert_eq!(items[i]["browseId"], *browse_id, "item {i} browseId");
            assert_eq!(items[i]["subtitle"], *subtitle, "item {i} subtitle");
        }
    }

    #[test]
    fn related_shelf_matches_golden_artist2() {
        let Some(doc) = read_fixture("2026_05_get_artist2.json") else { return };
        let out = related_shelf(&doc).expect("artist2 should have a related shelf");
        assert_eq!(out["title"], "Fans might also like");
        let items = out["items"].as_array().expect("items must be an array");
        assert_eq!(items.len(), 10);
        let want = [
            ("Tsunomaki Watame", "UCX2NCyh8ipCoydn1iKWyM_Q", "1.67M monthly audience"),
            ("Midnight Grand Orchestra", "UCEkx8aE2yjitVQ-5lG-xhGQ", "149K monthly audience"),
            ("Takane Lui", "UCQMgXC391DOrMXY430fAHYQ", "1.37M monthly audience"),
            ("La+ Darknesss", "UCd5jlP-h6jXEU0TKFRNdIng", "12.5K subscribers"),
            ("TOKINOSORA", "UCX1VP45sH-XFxNDzXbMeEBg", "1.03M monthly audience"),
            ("Momosuzu Nene", "UC1ayhcwJh-N7BJC9MHH-vMQ", "908K monthly audience"),
            ("Todoroki Hajime", "UCc_goqg5cuZSlEK3lJNDFjg", "6.29K subscribers"),
            ("Nakiri Ayame", "UC2PZFCHAqVuXMGPPNR09K5Q", "19.1K subscribers"),
            ("hololive IDOL PROJECT", "UCuCfKSM0_23RRXxQGYTVJlw", "93.9K subscribers"),
            ("Inugami Korone", "UCsfHkc4iFBGmfFGRS8M5YHQ", "8.34K subscribers"),
        ];
        for (i, (title, browse_id, subtitle)) in want.iter().enumerate() {
            assert_eq!(items[i]["title"], *title, "item {i} title");
            assert_eq!(items[i]["browseId"], *browse_id, "item {i} browseId");
            assert_eq!(items[i]["subtitle"], *subtitle, "item {i} subtitle");
        }
    }
}
