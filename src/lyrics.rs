//! Lyrics loading: local .lrc/embedded-tag (Apple: see L3).
//!
//! A single file, pure and small. [`Lyrics::Synced`] is timestamped;
//! [`Lyrics::Plain`] is untimed. Fetching happens off the UI thread (see
//! [`spawn_load`]); the caller caches per item id.

use crate::models::{MediaItem, SourceType};

/// Result of loading lyrics for an item.
#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    /// (timestamp_seconds, line) — sorted by timestamp.
    Synced(Vec<(f64, String)>),
    /// Untimed text.
    Plain(String),
}

/// Spawn a background thread; the receiver yields `(item_id, Option<Lyrics>)`.
pub fn spawn_load(
    item: MediaItem,
) -> std::sync::mpsc::Receiver<(String, Option<Lyrics>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let id = item.id.clone();
        let _ = tx.send((id, load(&item)));
    });
    rx
}

/// Synchronous load. Called off the UI thread by [`spawn_load`].
pub fn load(item: &MediaItem) -> Option<Lyrics> {
    match item.source_type {
        SourceType::Local => load_local(item),
        // Apple lyrics (L3) are a separate web-player flow — see docs/PHASE4.md.
        SourceType::AppleMusic => None,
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

/// Embedded lyrics tag, via lofty (for local files).
fn embedded_lyrics(path: &std::path::Path) -> Option<String> {
    use lofty::prelude::{Accessor, ItemKey, TaggedFileExt};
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
            // Any leading bracket is dropped: either it was a timestamp or
            // a metadata tag ([ar:], [ti:], [offset:], ...).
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
}
