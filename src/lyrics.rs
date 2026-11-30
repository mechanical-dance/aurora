//! Lyrics loading: local .lrc/embedded-tag, and Apple via the signed-in
//! web-player API (L3).
//!
//! [`Lyrics::Synced`] is timestamped; [`Lyrics::Plain`] is untimed. Fetching
//! happens off the UI thread (see [`spawn_load`]); the caller caches per
//! item id. Raw TTML is stored permanently in the `lyrics` table so only
//! line timing is displayed now — word timing lands later.

use crate::models::{MediaItem, SourceType};
use crate::catalog;
use std::path::PathBuf;

/// Result of loading lyrics for an item.
#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    /// (timestamp_seconds, line) — sorted by timestamp.
    Synced(Vec<(f64, String)>),
    /// Untimed text.
    Plain(String),
}

/// Spawn a background thread; the receiver yields
/// `(item_id, Option<Lyrics>, Option<status_line>)`. `status_line` is a
/// one-line message to show once (e.g. "apple token expired"), or None.
pub fn spawn_load(
    item: MediaItem,
    db_path: PathBuf,
) -> std::sync::mpsc::Receiver<(String, Option<Lyrics>, Option<String>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let id = item.id.clone();
        let (lyrics, status) = load(&item, &db_path);
        let _ = tx.send((id, lyrics, status));
    });
    rx
}

/// Synchronous load. Called off the UI thread by [`spawn_load`].
pub fn load(item: &MediaItem, db_path: &std::path::Path) -> (Option<Lyrics>, Option<String>) {
    match item.source_type {
        SourceType::Local => (load_local(item), None),
        SourceType::AppleMusic => load_apple(item, db_path),
    }
}

fn load_local(item: &MediaItem) -> Option<Lyrics> {
    let path = item.file_path.as_ref()?;
    // Same stem as the audio file, .lrc extension.
    let mut lrc_path = path.clone();
    lrc_path.set_extension("lrc");
    if let Ok(text) = std::fs::read_to_string(&lrc_path) {
        let parsed = parse_lrc(&text);
        if !parsed.is_empty() {
            return Some(Lyrics::Synced(parsed));
        }
        // .lrc with no timestamps at all: keep the text as plain lyrics.
        let trimmed = text.trim().to_string();
        if !trimmed.is_empty() {
            return Some(Lyrics::Plain(trimmed));
        }
    }
    embedded_lyrics(path).and_then(|t| {
        let parsed = parse_lrc(&t);
        if !parsed.is_empty() {
            Some(Lyrics::Synced(parsed))
        } else {
            let t = t.trim().to_string();
            if t.is_empty() { None } else { Some(Lyrics::Plain(t)) }
        }
    })
}

/// Apple lyrics via the signed-in web-player API.
///
/// Returns `(lyrics, status_line)`: `status_line` is Some only for the
/// "token missing"/"token expired" cases (shown once per run).
fn load_apple(item: &MediaItem, db_path: &std::path::Path) -> (Option<Lyrics>, Option<String>) {
    let cid = item.catalog_id.as_deref().unwrap_or("").trim();
    if cid.is_empty() {
        return (None, None);
    }

    // Cached raw TTML: parse at load, never re-fetch.
    if let Ok(db) = crate::db::Db::open(db_path) {
        if let Some(cached) = db.get_lyrics_ttml(&item.id) {
            let lyrics = parse_ttml(&cached);
            return (Some(lyrics), None);
        }
    }

    let Some(token) = catalog::apple_token() else {
        return (None, Some(":set-apple-token to enable apple lyrics".to_string()));
    };

    // Bearer is the web-player token (meta `amp_token`); the Keychain token
    // rides in the `media-user-token` and `Cookie` headers.
    let mut amp_token = crate::db::Db::open(db_path)
        .ok()
        .and_then(|db| db.get_meta("amp_token"));
    if amp_token.is_none() {
        match catalog::fetch_amp_token() {
            Ok(fresh) => {
                if let Ok(mut db) = crate::db::Db::open(db_path) {
                    let _ = db.set_meta("amp_token", &fresh);
                }
                amp_token = Some(fresh);
            }
            Err(_) => {
                return (None, Some("apple token expired — :set-apple-token".to_string()));
            }
        }
    }

    let urls = [
        (format!("https://amp-api.music.apple.com/v1/catalog/us/songs/{}/syllable-lyrics?l=en-US", cid), "syllable-lyrics"),
        (format!("https://amp-api.music.apple.com/v1/catalog/us/songs/{}/lyrics?l=en-US", cid), "lyrics"),
    ];

    let mut source: &str = "";
    let mut ttml: String = String::new();
    let mut got = false;
    let mut retried = false;

    'attempt: loop {
        let headers: Vec<(&str, String)> = vec![
            ("Authorization", format!("Bearer {}", amp_token.as_deref().unwrap_or(""))),
            ("Origin", "https://music.apple.com".to_string()),
            ("media-user-token", token.clone()),
            ("Cookie", format!("media-user-token={}", token)),
            ("User-Agent", "Mozilla/5.0".to_string()),
        ];
        let headers_ref: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        for (url, src) in &urls {
            let Ok(result) = catalog::curl_get_full(url, &headers_ref) else { continue };
            match result.status {
                200 => {
                    source = src;
                    ttml = extract_ttml(&result.body);
                    got = true;
                    break;
                }
                404 => continue, // fall back to the other endpoint
                401 | 403 => {
                    if !retried {
                        retried = true;
                        match catalog::fetch_amp_token() {
                            Ok(fresh) => {
                                if let Ok(mut db) = crate::db::Db::open(db_path) {
                                    let _ = db.set_meta("amp_token", &fresh);
                                }
                                amp_token = Some(fresh);
                                continue 'attempt;
                            }
                            Err(_) => {
                                return (None, Some("apple token expired — :set-apple-token".to_string()));
                            }
                        }
                    }
                    return (None, Some("apple token expired — :set-apple-token".to_string()));
                }
                _ => continue,
            }
        }
        break;
    }

    if !got {
        return (None, None);
    }

    let lyrics = parse_ttml(&ttml);
    // Persist the raw TTML permanently (word-timing lands later).
    if let Ok(mut db) = crate::db::Db::open(db_path) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let _ = db.set_lyrics_ttml(&item.id, source, &ttml, now);
    }
    (Some(lyrics), None)
}

/// Pull the raw TTML out of the web-player API response body.
///
/// Response shape: `{ "data": [ { "attributes": { "ttml": "..." } } ] }`.
fn extract_ttml(body: &str) -> String {
    // Cheap string scan: locate the "ttml": "..." value.
    let key = "\"ttml\":";
    let Some(pos) = body.find(key) else {
        return String::new();
    };
    let rest = &body[pos + key.len()..];
    let start = rest.find('"').map(|i| i + 1).unwrap_or(0);
    let after = &rest[start..];
    // Find the closing quote, honoring escapes.
    let mut i = 0usize;
    let mut out = String::new();
    while i < after.len() {
        let c = after.as_bytes()[i];
        match c {
            b'\\' => {
                if i + 1 < after.len() {
                    let esc = after.as_bytes()[i + 1];
                    // Escapes we care about: \" \\ \n \t \r
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        _ => {
                            out.push('\\');
                            out.push(esc as char);
                        }
                    }
                    i += 2;
                    continue;
                }
                out.push('\\');
                i += 1;
            }
            b'"' => break,
            _ => {
                out.push(c as char);
                i += 1;
            }
        }
    }
    out
}

/// Parse TTML `<p begin="..." end="...">line</p>` elements (inner tags are
/// stripped) into [`Lyrics::Synced`]. Returns an untimed [`Lyrics::Plain`]
/// when no timestamped `<p>` elements parse.
pub fn parse_ttml(ttml: &str) -> Lyrics {
    let mut out: Vec<(f64, String)> = Vec::new();
    let mut rest = ttml;
    while let Some(p_start) = rest.find("<p ") {
        let after_p = &rest[p_start + 2..];
        let Some(p_end) = after_p.find('>') else { break };
        let head = &after_p[..p_end];
        let body_start = p_start + 2 + p_end + 1;
        let Some(p_close) = rest[body_start..].find("</p>") else { break };
        let body = &rest[body_start..body_start + p_close];
        // Strip inner tags from the body.
        let mut text = String::new();
        let mut inner = body;
        while let Some(lt) = inner.find('<') {
            let gt = inner[lt..].find('>').map(|i| lt + i);
            match gt {
                Some(g) => {
                    text.push_str(&inner[..lt]);
                    inner = &inner[g + 1..];
                }
                None => {
                    text.push_str(inner);
                    inner = "";
                    break;
                }
            }
        }
        if !inner.is_empty() {
            text.push_str(inner);
        }
        let time = parse_begin(head);
        let line = text.trim().to_string();
        if let Some(t) = time {
            if !line.is_empty() {
                out.push((t, line));
            }
        }
        // Advance past the closing tag.
        rest = &rest[body_start + p_close + 4..];
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if !out.is_empty() {
        Lyrics::Synced(out)
    } else {
        // No timed lines: fall back to plain text (tags stripped).
        let plain = ttml
            .chars()
            .filter(|c| *c != '<' && *c != '>')
            .collect::<String>()
            .trim()
            .to_string();
        let plain = plain.split("  ").collect::<Vec<_>>().join("\n");
        if plain.is_empty() {
            Lyrics::Plain(String::new())
        } else {
            Lyrics::Plain(plain)
        }
    }
}

/// Parse a `begin` attribute: `ss.fff`, `m:ss.fff`, or `h:mm:ss.fff`.
fn parse_begin(head: &str) -> Option<f64> {
    let begin = extract_attr(head, "begin")?;
    parse_time_token(&begin)
}

/// Pull a quoted attribute value from a `<p ...>` head.
fn extract_attr(head: &str, attr: &str) -> Option<String> {
    let key = format!("{}=\"", attr);
    let pos = head.find(&key)?;
    let rest = &head[pos + key.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Parse `ss.fff` / `m:ss.fff` / `h:mm:ss.fff` into seconds.
fn parse_time_token(s: &str) -> Option<f64> {
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        1 => parse_seconds_frac(parts[0]),
        2 => {
            let m: u32 = parts[0].parse().ok()?;
            let (sec, frac) = parts[1].split_once('.')?;
            let s: u32 = sec.parse().ok()?;
            Some(m as f64 * 60.0 + s as f64 + parse_frac(frac)?)
        }
        3 => {
            let h: u32 = parts[0].parse().ok()?;
            let m: u32 = parts[1].parse().ok()?;
            let (sec, frac) = parts[2].split_once('.')?;
            let s: u32 = sec.parse().ok()?;
            Some(h as f64 * 3600.0 + m as f64 * 60.0 + s as f64 + parse_frac(frac)?)
        }
        _ => None,
    }
}

fn parse_seconds_frac(s: &str) -> Option<f64> {
    let (sec, frac) = s.split_once('.')?;
    let s: u32 = sec.parse().ok()?;
    Some(s as f64 + parse_frac(frac)?)
}

fn parse_frac(frac: &str) -> Option<f64> {
    let frac = frac.trim();
    if frac.is_empty() || frac.len() > 3 || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let scale = 10f64.powi(frac.len() as i32);
    let value: f64 = frac.parse().ok()?;
    Some(value / scale)
}

/// Embedded lyrics tag, via lofty (for local files).
fn embedded_lyrics(path: &std::path::Path) -> Option<String> {
    use lofty::prelude::{ItemKey, TaggedFileExt};
    use lofty::probe::Probe;
    let tag = Probe::open(path).ok()?.read().ok()?;
    let tag = tag.primary_tag().or_else(|| tag.first_tag())?;
    tag.get_string(&ItemKey::Lyrics).map(|s| s.to_string())
}

/// Parse an LRC blob into (timestamp, line) pairs. A line may carry several
/// timestamps; `[ar:]`-style metadata tags are skipped; lines with no
/// timestamps are skipped.
pub fn parse_lrc(text: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut s = raw.trim_start();
        let mut ts: Vec<f64> = Vec::new();
        loop {
            let bracket = s.find('[');
            let Some(b) = bracket else { break };
            let Some(end) = s.find(']') else { break };
            if end <= b { break; }
            let tag = &s[b + 1..end];
            if let Some(t) = parse_timestamp(tag) {
                ts.push(t);
            }
            s = s[end + 1..].trim_start();
            if s.starts_with('[') {
                // More brackets coming; keep parsing.
            } else {
                break;
            }
        }
        if ts.is_empty() { continue; }
        let text = s.trim().to_string();
        if text.is_empty() { continue; }
        for &t in &ts {
            out.push((t, text.clone()));
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// Parse a `MM:SS.xx` bracket payload into seconds.
pub fn parse_timestamp(tag: &str) -> Option<f64> {
    let (mm, rest) = tag.split_once(':')?;
    let (ss, frac) = rest.split_once('.')?;
    let minutes: u32 = mm.trim().parse().ok()?;
    let seconds: u32 = ss.trim().parse().ok()?;
    let frac = frac.trim();
    if frac.is_empty() || frac.len() > 3 || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let scale = 10f64.powi(frac.len() as i32);
    let value: f64 = frac.parse().ok()?;
    Some(minutes as f64 * 60.0 + seconds as f64 + value / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_timestamp_basic() {
        assert!((parse_timestamp("00:10.00").unwrap() - 10.00).abs() < 1e-9);
        assert!((parse_timestamp("00:01.50").unwrap() - 1.50).abs() < 1e-9);
        assert!((parse_timestamp("01:00.00").unwrap() - 60.00).abs() < 1e-9);
        assert!((parse_timestamp("00:05.50").unwrap() - 5.50).abs() < 1e-9);
    }

    #[test]
    fn parse_timestamp_rejects_garbage() {
        assert!(parse_timestamp("hello").is_none());
        assert!(parse_timestamp("00:10.00x").is_none());
        assert!(parse_timestamp("00:10.1234").is_none());
        assert!(parse_timestamp("00").is_none());
    }

    #[test]
    fn parse_lrc_single_timestamp_line() {
        let v = parse_lrc("[00:10.50]hello world");
        assert_eq!(v, vec![(10.50, "hello world".to_string())]);
    }

    #[test]
    fn parse_lrc_multiple_timestamps_per_line() {
        let v = parse_lrc("[00:01.00][00:02.50]two");
        assert_eq!(
            v,
            vec![(1.00, "two".to_string()), (2.50, "two".to_string())]
        );
    }

    #[test]
    fn parse_lrc_skips_metadata_tags() {
        let v = parse_lrc("[ar:Artist]\n[ti:Title]\n[00:03.00]line\n[offset:100]");
        assert_eq!(v, vec![(3.00, "line".to_string())]);
    }

    #[test]
    fn parse_lrc_skips_lines_without_timestamps() {
        let v = parse_lrc("plain line\n[ar:Artist]\nno bracket line");
        assert!(v.is_empty());
    }

    // ---- TTML parsing (L3) ----

    #[test]
    fn parse_ttml_simple() {
        let ttml = r#"<tt><body><p begin="0.5" end="2.0">First line</p><p begin="2.1" end="4.0">Second line</p></body></tt>"#;
        let Lyrics::Synced(lines) = parse_ttml(ttml) else { panic!("expected Synced") };
        assert_eq!(lines.len(), 2);
        assert!((lines[0].0 - 0.5).abs() < 1e-9);
        assert_eq!(lines[0].1, "First line");
        assert!((lines[1].0 - 2.1).abs() < 1e-9);
        assert_eq!(lines[1].1, "Second line");
    }

    #[test]
    fn parse_ttml_strips_inner_tags() {
        let ttml = r#"<tt><p begin="10.00" end="12.00"><span>hello</span> <span>world</span></p></tt>"#;
        let Lyrics::Synced(lines) = parse_ttml(ttml) else { panic!("expected Synced") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].1.trim(), "hello world");
    }

    #[test]
    fn parse_ttml_minutes_and_hours() {
        let ttml = r#"<tt><p begin="1:23.45" end="1:24.00">min line</p><p begin="1:02:03.10" end="1:02:05.00">hour line</p></tt>"#;
        let Lyrics::Synced(lines) = parse_ttml(ttml) else { panic!("expected Synced") };
        assert_eq!(lines.len(), 2);
        assert!((lines[0].0 - (60.0 + 23.45)).abs() < 1e-9);
        assert!((lines[1].0 - (3600.0 + 120.0 + 3.10)).abs() < 1e-9);
    }

    #[test]
    fn parse_ttml_empty_falls_back_to_plain() {
        let lyrics = parse_ttml("no elements at all");
        assert!(matches!(lyrics, Lyrics::Plain(_)));
    }
}
