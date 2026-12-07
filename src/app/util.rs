//! Small formatting helpers.
use super::*;

pub(super) fn source_label(s: SourceType) -> &'static str {
    match s {
        SourceType::AppleMusic => "\u{F8FF}",
        SourceType::Local => "\u{F01BC}",
        SourceType::YouTubeMusic => "\u{F06FE}",
    }
}

/// Column widths for the song table. Computed from the list area so columns
/// always fit the screen. Title gets the most room; artist and album share the
/// remainder; the duration column is fixed.
#[derive(Debug)]
pub struct TableCols {
    pub title: u16,
    pub artist: u16,
    pub album: u16,
}

impl TableCols {
    /// `total` is the full inner width available to the table (minus borders).
    /// Layout: 1 col marker + 4 gaps of 2 + 5 col duration. Title gets 40% of
    /// the remainder, artist gets 25%, album gets the rest. If the remainder
    /// is smaller than 20 columns, the table falls back to a title-only
    /// layout (artist and album are hidden). In between — the narrow queue
    /// pane (~34 columns) — the title gets ~60% of the usable width and the
    /// artist the rest: the user prefers the artist over the length
    /// (duration) and the album column is dropped.
    pub fn from_width(total: u16) -> Self {
        let fixed = 9u16; // 1 marker + 4 gaps of 2
        let dur = 5u16;
        let rest = total.saturating_sub(fixed + dur);
        if rest < 20 {
            return TableCols { title: rest, artist: 0, album: 0 };
        }
        if rest < 30 {
            // Narrow layout: no album column, no duration — the title and
            // artist share the cells the whole table would otherwise use.
            let narrow_rest = total.saturating_sub(4); // marker + space + 2 gaps
            let title = narrow_rest * 60 / 100;
            let artist = narrow_rest - title;
            return TableCols { title, artist, album: 0 };
        }
        let artist = rest * 25 / 100;
        let title = rest * 40 / 100;
        let album = rest.saturating_sub(artist + title);
        TableCols { title, artist, album }
    }
}

/// Track count reported by a running Music.app; None if it isn't running
/// (never launches it) or the query fails.
pub(super) fn music_track_count() -> Option<usize> {
    let running = std::process::Command::new("pgrep").args(["-x", "Music"]).status().ok()?.success();
    if !running { return None; }
    let out = std::process::Command::new("osascript")
        .args(["-l", "JavaScript", "-e", "Application('Music').libraryPlaylists[0].tracks.length"])
        .output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

pub(super) fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0) as u64;
    let m = s / 60;
    let sec = s % 60;
    format!("{}:{:02}", m, sec)
}

/// 23271 → "23k", 2149 → "2.1k" (rounded down, never "10.0k"),
/// 1200000 → "1.2M"; under 1000 exact.
pub(super) fn compact(n: usize) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{}.{}k", n / 1_000, (n / 100) % 10),
        10_000..=999_999 => format!("{}k", n / 1_000),
        1_000_000..=9_999_999 => format!("{}.{}M", n / 1_000_000, (n / 100_000) % 10),
        _ => format!("{}M", n / 1_000_000),
    }
}

/// Which segments to keep: drop the lowest-priority segment until the
/// kept widths plus `sep` columns between them fit `width`. The
/// highest-priority segment is always kept.
pub(super) fn fit_segments(segs: &[(usize, u8)], sep: usize, width: usize) -> Vec<bool> {
    let mut keep = vec![true; segs.len()];
    loop {
        let n = keep.iter().filter(|k| **k).count();
        let used: usize = segs.iter().zip(&keep).filter(|(_, k)| **k).map(|(s, _)| s.0).sum::<usize>()
            + sep * n.saturating_sub(1);
        if used <= width || n <= 1 { return keep; }
        let drop = (0..segs.len()).filter(|i| keep[*i]).min_by_key(|i| segs[*i].1).unwrap();
        keep[drop] = false;
    }
}

/// Drop hints from the end (never `keep`) until `parts` joined with
/// `sep` fit `width` columns.
pub(super) fn fit_hints(mut parts: Vec<String>, keep: Option<usize>, sep: &str, width: usize) -> Vec<String> {
    let w = |p: &[String]| unicode_width::UnicodeWidthStr::width(p.join(sep).as_str());
    let mut keep = keep;
    while w(&parts) > width && parts.len() > 1 {
        let Some(i) = (0..parts.len()).rev().find(|i| Some(*i) != keep) else { break };
        parts.remove(i);
        if let Some(k) = keep { if i < k { keep = Some(k - 1); } }
    }
    parts
}

/// Wrapped line count of `text` at `width` columns: per source line,
/// max(1, ceil(unicode width / width)), summed.
pub(super) fn wrapped_line_count(text: &str, width: u16) -> usize {
    let w = width as usize;
    if w == 0 { return text.lines().count(); }
    text.lines()
        .map(|l| {
            let line_w = unicode_width::UnicodeWidthStr::width(l);
            line_w.max(1).div_ceil(w).max(1)
        })
        .sum()
}

pub(super) fn truncate_to_width(s: &str, width: u16) -> String {
    let w = width as usize;
    if w == 0 { return String::new(); }
    if unicode_width::UnicodeWidthStr::width(s) <= w {
        return s.to_string();
    }
    let limit = w.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + cw > limit { break; }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

pub(super) fn truncate_chars(s: &str, max: usize) -> String {
    if max == 0 { return String::new(); }
    if unicode_width::UnicodeWidthStr::width(s) <= max { return s.to_string(); }
    let limit = max.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(1);
        if used + cw > limit { break; }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}
