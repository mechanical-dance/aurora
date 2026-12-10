//! Lyrics loading: local .lrc/embedded-tag, Apple via the signed-in
//! web-player API (L3), and YouTube Music via the `MPLYt…` browse (N4).
//!
//! [`Lyrics::Synced`] is timestamped; [`Lyrics::Plain`] is untimed. Fetching
//! happens off the UI thread (see [`spawn_load`]); the caller caches per
//! item id. Raw TTML is stored permanently in the `lyrics` table so only
//! line timing is displayed now — word timing lands later.

use crate::models::{MediaItem, SourceType};
use unicode_segmentation::UnicodeSegmentation;
use crate::catalog::{self, CatalogTransport};
use std::path::PathBuf;
use serde_json::Value;

/// One sung word (or syllable) with its time span. `text` keeps a
/// trailing space when whitespace followed it in the TTML.
#[derive(Clone, Debug, PartialEq)]
pub struct Word { pub begin: f64, pub end: f64, pub text: String }

/// One line with per-word timing (syllable lyrics).
#[derive(Clone, Debug, PartialEq)]
pub struct WordLine {
    pub begin: f64,
    pub words: Vec<Word>,
    /// True when the line was only line-timed (no timed spans in the `<p>`;
    /// synthesized into a single word from its line timing). False for
    /// genuine word/syllable cues — including a real cue that is the only
    /// one on its line.
    pub line_only: bool,
}

impl WordLine {
    pub fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string()
    }
}

/// Result of loading lyrics for an item.
#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    /// (timestamp_seconds, line) — sorted by timestamp.
    Synced(Vec<(f64, String)>),
    /// Untimed text.
    Plain(String),
    /// Per-word timing (syllable lyrics).
    Words(Vec<WordLine>),
}

impl Lyrics {
    /// (begin, text) per timed line; empty for Plain.
    pub fn timed_lines(&self) -> Vec<(f64, String)> {
        match self {
            Lyrics::Synced(l) => l.clone(),
            Lyrics::Words(l) => l.iter().map(|w| (w.begin, w.text())).collect(),
            Lyrics::Plain(_) => Vec::new(),
        }
    }
}
/// Quality rung for ranking duplicate lyric candidates (cross-library
/// siblings, .lrc vs embedded tag, endpoint fallbacks):
/// `0` untimed < `1` line timed < `2` syllable timed. Higher wins.
pub fn quality(lyrics: &Lyrics) -> u8 {
    match lyrics {
        Lyrics::Plain(_) => 0,
        Lyrics::Synced(_) => 1,
        Lyrics::Words(lines) => {
            if lines.iter().any(|l| !l.line_only) { 2 } else { 1 }
        }
    }
}

/// Best-of-candidates: returns the higher-quality one; ties keep the
/// first candidate (callers must order their candidates so the file
/// / endpoint / occurrence they prefer wins ties).
pub fn better_of<I>(candidates: I) -> Option<Lyrics>
where
    I: IntoIterator<Item = Option<Lyrics>>,
{
    let mut best: Option<(u8, Lyrics)> = None;
    for c in candidates.into_iter().flatten() {
        let q = quality(&c);
        let replace = match &best {
            None => true,
            Some((bq, _)) => q > *bq,
        };
        if replace { best = Some((q, c)); }
    }
    best.map(|(_, l)| l)
}

/// Index of the last line that has started (None before the first).
pub fn current_line(lines: &[(f64, String)], pos: f64) -> Option<usize> {
    lines.iter().rposition(|(t, _)| *t <= pos)
}

/// Word brightness as the word is sung: 0.0 before `begin`, ramps up from
/// 0.0 to 1.0 across `[begin, end]` and holds at 1.0 after.
pub fn word_level(pos: f64, begin: f64, end: f64) -> f32 {
    if pos < begin { 0.0 } else if pos >= end { 1.0 } else { ((pos - begin) / (end - begin)) as f32 }
}

/// The sweep interval for a line-only line: `(begin, end)`, where `end` is
/// the explicit line end when present and valid (`end > begin`), else the
/// next strictly later line start. `None` when neither is available — the
/// caller must keep the unpadded begin→end sweep and must not invent an
/// endpoint.
pub fn line_only_interval(lines: &[WordLine], idx: usize) -> Option<(f64, f64)> {
    let wl = lines.get(idx)?;
    if !wl.line_only {
        return None;
    }
    let begin = wl.begin;
    let explicit = wl.words.first().map(|w| w.end).filter(|&e| e > begin);
    let next = lines.get(idx + 1).map(|l| l.begin).filter(|&t| t > begin);
    let end = explicit.or(next)?;
    Some((begin, end))
}

/// Sung grapheme count for the padded line-only sweep: the sweep finishes at
/// 85% of the interval and holds complete for the remaining 15% (the line
/// stays current until the next original start). Returns `(sung, total)`.
/// `None` when no valid interval exists — the caller falls back to the
/// unpadded begin→end sweep.
pub fn line_only_sung(lines: &[WordLine], idx: usize, pos: f64) -> Option<(usize, usize)> {
    let (begin, end) = line_only_interval(lines, idx)?;
    let hold = (end - begin) * 0.85;
    let f = ((pos - begin) / hold).clamp(0.0, 1.0);
    let text = lines.get(idx)?.words.first()?.text.as_str();
    let total = text.graphemes(true).count();
    let sung = (f * total as f64).round() as usize;
    Some((sung, total))
}

/// Result of loading lyrics for an item: (item_id, lyrics, status_line).
pub type LyricsMsg = (String, Option<Lyrics>, Option<String>);

/// Spawn a background thread; the receiver yields
/// `(item_id, Option<Lyrics>, Option<status_line>)`. `status_line` is a
/// one-line message naming why no lyrics were found (the pane shows it
/// verbatim); it is None only when lyrics were found.
pub fn spawn_load(
    item: MediaItem,
    db_path: PathBuf,
    ytm_auth: Option<String>,
) -> std::sync::mpsc::Receiver<LyricsMsg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let id = item.id.clone();
        let (lyrics, status) = load(&item, &db_path, ytm_auth.as_deref());
        let _ = tx.send((id, lyrics, status));
    });
    rx
}

/// Synchronous load. Called off the UI thread by [`spawn_load`]. Every
/// exit returns a status line; a load that yields no lyrics always carries
/// one (the lyrics pane renders it verbatim).
pub fn load(item: &MediaItem, db_path: &std::path::Path, ytm_auth: Option<&str>) -> (Option<Lyrics>, Option<String>) {
    match item.source_type {
        SourceType::Local => load_local(item),
        SourceType::AppleMusic => load_apple(item, db_path),
        SourceType::YouTubeMusic => load_ytm(item, ytm_auth),
    }
}

/// YouTube Music lyrics: the watch playlist (`next`) is fetched to pick up
/// the lyrics browseId from its tabs, then a `browse` request returns the
/// lyrics payload (the `MPLYt…` shape) parsed by [`parse_browse_lyrics`].
fn load_ytm(item: &MediaItem, ytm_auth: Option<&str>) -> (Option<Lyrics>, Option<String>) {
    let Some(video_id) = item.yt_video_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, Some("no lyrics for this song".to_string()));
    };
    let client = crate::ytm::client::YtmClient::client_for_auth(ytm_auth);
    load_ytm_with(&client, video_id)
}

/// The two-request YouTube Music lyrics flow, with the client injected so
/// tests can drive it with a fake transport.
fn load_ytm_with(client: &crate::ytm::client::YtmClient, video_id: &str) -> (Option<Lyrics>, Option<String>) {
    let body = match crate::ytm::endpoints::watch_body(Some(video_id), None, false, false) {
        Ok(b) => b,
        Err(_) => return (None, Some("no lyrics for this song".to_string())),
    };
    let watch_payload = match client.post("next", &body, None) {
        Ok(p) => p,
        Err(_) => return (None, Some("youtube music lyrics unavailable — is the yt-music token set?".to_string())),
    };
    let render = crate::ytm::nav::nav(
        &watch_payload,
        &[
            crate::ytm::nav::P::K("contents"),
            crate::ytm::nav::P::K("singleColumnMusicWatchNextResultsRenderer"),
            crate::ytm::nav::P::K("tabbedRenderer"),
            crate::ytm::nav::P::K("watchNextTabbedResultsRenderer"),
        ],
        true,
    );
    let browse_ids = render
        .map(crate::ytm::parse::watch::get_tab_browse_ids)
        .unwrap_or_default();
    let Some(browse_id) = browse_ids.get("MUSIC_PAGE_TYPE_TRACK_LYRICS").and_then(|v| v.as_str()).map(str::to_owned) else {
        return (None, Some("no lyrics for this song".to_string()));
    };
    let payload = match client.post("browse", &serde_json::json!({ "browseId": browse_id }), None) {
        Ok(p) => p,
        Err(_) => return (None, Some("youtube music lyrics unavailable".to_string())),
    };
    match parse_browse_lyrics(&payload) {
        Some(lyrics) => (Some(lyrics), None),
        None => (None, Some("no lyrics for this song".to_string())),
    }
}

/// Parse the `MPLYt…` browse response into [`Lyrics`]. The timed shape is
/// tried first (it carries per-line timing — the only shape with it); the
/// desktop description-shelf shape is the fallback. Returns `None` when
/// neither shape is present or the lyrics array is empty.
pub fn parse_browse_lyrics(response: &Value) -> Option<Lyrics> {
    parse_timed_lyrics(response).or_else(|| parse_plain_lyrics(response))
}

/// Timed shape (`MPLYt…` responses with a `timedLyricsModel`): all lines
/// carry a cueRange → [`Lyrics::Synced`] (seconds, document order);
/// otherwise the lines are joined into untimed text. A line whose cue
/// cannot be read is treated as untimed (the whole lyrics falls back to
/// plain), never as an empty synced entry.
pub fn parse_timed_lyrics(response: &Value) -> Option<Lyrics> {
    let data = crate::ytm::nav::nav(response, &crate::ytm::nav::TIMESTAMPED_LYRICS, true)?;
    let timed = data.get("timedLyricsData").and_then(|v| v.as_array())?;
    if timed.is_empty() {
        return None;
    }
    let mut plain: Vec<String> = Vec::new();
    let mut synced = Vec::new();
    let mut all_timed = true;
    for line in timed {
        let text = line.get("lyricLine").and_then(|v| v.as_str()).map(str::trim).unwrap_or("").to_string();
        if text.is_empty() {
            continue;
        }
        plain.push(text.clone());
        let cue = line.get("cueRange");
        let start_ms = cue
            .and_then(|c| c.get("startTimeMilliseconds"))
            .and_then(|v| v.as_str().and_then(|s| s.parse::<i64>().ok()).or_else(|| v.as_i64()));
        match start_ms {
            Some(ms) => synced.push((ms as f64 / 1000.0, text)),
            None => all_timed = false,
        }
    }
    if plain.is_empty() {
        // Every line was empty — not a lyrics response.
        return None;
    }
    if all_timed && !synced.is_empty() {
        Some(Lyrics::Synced(synced))
    } else {
        Some(Lyrics::Plain(plain.join("\n")))
    }
}

/// Plain shape: the desktop description shelf — one line per `runs[0].text`
/// value, joined verbatim. Returns `None` when no description text exists.
pub fn parse_plain_lyrics(response: &Value) -> Option<Lyrics> {
    let mut path = vec![crate::ytm::nav::P::K("contents")];
    path.extend(crate::ytm::nav::SECTION_LIST_ITEM.iter().copied());
    path.push(crate::ytm::nav::P::K("musicDescriptionShelfRenderer"));
    path.extend(crate::ytm::nav::DESCRIPTION.iter().copied());
    let text = crate::ytm::nav::nav(response, &path, true).and_then(|v| v.as_str())?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return None;
    }
    Some(Lyrics::Plain(trimmed))
}

fn load_local(item: &MediaItem) -> (Option<Lyrics>, Option<String>) {
    let path = match item.file_path.as_ref() {
        Some(p) => p,
        None => return (None, Some("no lyrics for this song".to_string())),
    };
    let lrc_path = {
        let mut p = path.clone();
        p.set_extension("lrc");
        p
    };
    // Both candidates are ranked by quality (untimed < line timed <
    // syllable timed); ties keep the .lrc file over the embedded tag.
    let lrc_candidate = std::fs::read_to_string(&lrc_path).ok().and_then(|text| {
        let parsed = parse_lrc(&text);
        if !parsed.is_empty() {
            return Some(Lyrics::Synced(parsed));
        }
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() { None } else { Some(Lyrics::Plain(trimmed)) }
    });
    let embedded_candidate = embedded_lyrics(path).and_then(|t| {
        let parsed = parse_lrc(&t);
        if !parsed.is_empty() {
            return Some(Lyrics::Synced(parsed));
        }
        let trimmed = t.trim().to_string();
        if trimmed.is_empty() { None } else { Some(Lyrics::Plain(trimmed)) }
    });
    match better_of(vec![lrc_candidate, embedded_candidate]) {
        Some(l) => (Some(l), None),
        None => (None, Some("no lyrics for this song".to_string())),
    }
}

/// Apple lyrics via the signed-in web-player API.
///
/// Returns `(lyrics, status_line)`; `status_line` is Some whenever no
/// lyrics come back (the pane shows it verbatim), None only when lyrics
/// were found.
fn load_apple(item: &MediaItem, db_path: &std::path::Path) -> (Option<Lyrics>, Option<String>) {
    let cid = item.catalog_id.as_deref().unwrap_or("").trim();
    if cid.is_empty() {
        return (None, Some("matching apple catalog ids…".to_string()));
    }

    // Cached raw TTML: parse at load, never re-fetch.
    if let Ok(db) = crate::db::Db::open(db_path) {
        if let Some(cached) = db.get_lyrics_ttml(&item.id) {
            let lyrics = plain_or_none(parse_ttml(&cached));
            if let Some(l) = lyrics {
                return (Some(l), None);
            }
            return (None, Some("no lyrics for this song".to_string()));
        }
    }

    let Some(token) = catalog::apple_token() else {
        return (None, Some(": set-apple-token".to_string()));
    };

    // Bearer is the web-player token (meta `amp_token`); the Keychain token
    // rides in the `media-user-token` and `Cookie` headers.
    let mut amp_token = crate::db::Db::open(db_path)
        .ok()
        .and_then(|db| db.get_meta("amp_token"));
    if amp_token.is_none() {
        match catalog::fetch_amp_token(&catalog::CurlCatalogTransport) {
            Ok(fresh) => {
                if let Ok(mut db) = crate::db::Db::open(db_path) {
                    let _ = db.set_meta("amp_token", &fresh);
                }
                amp_token = Some(fresh);
            }
            Err(_) => {
                return (None, Some("apple token expired — : set-apple-token".to_string()));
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
            let result = catalog::CurlCatalogTransport.get_json(url, &headers_ref);
            match result {
                Ok(result) => match result.status {
                    200 => {
                        let candidate = extract_ttml(&result.body);
                        if plain_or_none(parse_ttml(&candidate)).is_some() {
                            source = src;
                            ttml = candidate;
                            got = true;
                            break;
                        }
                        // Unusable body (empty or unparsable): don't latch
                        // onto a dead 200; try the other endpoint.
                        continue;
                    }
                    404 => {
                        continue; // fall back to the other endpoint
                    }
                    401 | 403 => {
                        if !retried {
                            retried = true;
                            match catalog::fetch_amp_token(&catalog::CurlCatalogTransport) {
                                Ok(fresh) => {
                                    if let Ok(mut db) = crate::db::Db::open(db_path) {
                                        let _ = db.set_meta("amp_token", &fresh);
                                    }
                                    amp_token = Some(fresh);
                                    continue 'attempt;
                                }
                                Err(_) => {
                                    return (None, Some("apple token expired — : set-apple-token".to_string()));
                                }
                            }
                        }
                        return (None, Some("apple token expired — : set-apple-token".to_string()));
                    }
                    _code => {
                        continue;
                    }
                },
                Err(_e) => {
                    continue;
                }
            }
        }
        break;
    }

    if !got {
        return (None, Some("lyrics unavailable".to_string()));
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
    match plain_or_none(lyrics) {
        Some(l) => (Some(l), None),
        None => (None, Some("no lyrics for this song".to_string())),
    }
}

/// An empty `Lyrics::Plain` is treated as no lyrics (the pane would render
/// blank). Everything else passes through.
fn plain_or_none(lyrics: Lyrics) -> Option<Lyrics> {
    match lyrics {
        Lyrics::Plain(p) if p.trim().is_empty() => None,
        l => Some(l),
    }
}

/// Pull the raw TTML out of the web-player API response body.
///
/// Response shape: `{ "data": [ { "attributes": { "ttml": "..." } } ] }`.
fn extract_ttml(body: &str) -> String {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return String::new(),
    };
    v.get("data")
        .and_then(|d| d.as_array())
        .and_then(|a| a.first())
        .and_then(|first| first.get("attributes"))
        .and_then(|a| a.get("ttml"))
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Timed `<span begin=… end=…>word</span>` elements inside one `<p>`
/// body. Spans without timing (e.g. a background-vocal wrapper) are
/// stepped into, not taken.
fn parse_words(body: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(s) = rest.find("<span") {
        let after = &rest[s + 5..];
        let Some(gt) = after.find('>') else { break };
        let head = &after[..gt];
        let inner_start = s + 5 + gt + 1;
        let timed = extract_attr(head, "begin").and_then(|v| parse_time_token(&v))
            .zip(extract_attr(head, "end").and_then(|v| parse_time_token(&v)));
        if let (Some((b, e)), Some(close)) = (timed, rest[inner_start..].find("</span>")) {
            let inner = &rest[inner_start..inner_start + close];
            if !inner.contains('<') {
                let tail = &rest[inner_start + close + 7..];
                let mut text = inner.to_string();
                if tail.starts_with(char::is_whitespace) { text.push(' '); }
                if !text.trim().is_empty() { out.push(Word { begin: b, end: e, text }); }
                rest = tail;
                continue;
            }
        }
        rest = &rest[inner_start..];
    }
    out
}

/// Parse TTML `<p begin="..." end="...">line</p>` elements into
/// [`Lyrics::Words`] — one single-word `WordLine` per timed line, or
/// per-syllable words when any `<p>` carries timed spans. Returns an
/// empty [`Lyrics::Plain`] when no timestamped `<p>` elements parse.
pub fn parse_ttml(ttml: &str) -> Lyrics {
    let mut word_lines: Vec<WordLine> = Vec::new();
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
        // Word-level timing for syllable TTML.
        let words = parse_words(body);
        if !words.is_empty() {
            let begin = words.first().map(|w| w.begin).unwrap_or(0.0);
            word_lines.push(WordLine { begin, words, line_only: false });
        } else if let Some(t) = time {
            // Line-timed TTML: one word per line, same sweep.
            let end = extract_attr(head, "end").and_then(|v| parse_time_token(&v)).unwrap_or(t);
            if !line.is_empty() {
                word_lines.push(WordLine {
                    begin: t,
                    words: vec![Word { begin: t, end, text: line.clone() }],
                    line_only: true,
                });
            }
        }
        // Advance past the closing tag.
        rest = &rest[body_start + p_close + 4..];
    }
    if word_lines.is_empty() {
        return Lyrics::Plain(String::new());
    }
    word_lines.sort_by(|a, b| a.begin.partial_cmp(&b.begin).unwrap_or(std::cmp::Ordering::Equal));
    Lyrics::Words(word_lines)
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
    let s = s.trim().trim_end_matches(['s', 'S']).trim();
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
    let frac = frac.trim().trim_end_matches(['s', 'S']).trim();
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

    #[test]
    fn quality_orders_untimed_line_syllable() {
        let syllable = parse_ttml(r#"<tt><p begin="0.0" end="1.5"><span begin="0.0" end="0.5">we</span><span begin="0.5" end="1.5">are</span></p></tt>"#);
        let line = parse_ttml(r#"<tt><p begin="0.0" end="1.5">hello world</p></tt>"#);
        let untimed = Lyrics::Plain("hello".to_string());
        assert_eq!(quality(&untimed), 0);
        assert_eq!(quality(&line), 1);
        assert_eq!(quality(&syllable), 2);
        assert!(quality(&untimed) < quality(&line));
        assert!(quality(&line) < quality(&syllable));
    }

    #[test]
    fn better_of_prefers_higher_quality_not_first_seen() {
        let synced_line = Some(Lyrics::Synced(vec![(0.0, "a line".to_string())]));
        let plain = Some(Lyrics::Plain("some plain text".to_string()));
        let syllable = Some(parse_ttml(r#"<tt><p begin="0.0" end="1.5"><span begin="0.0" end="0.5">we</span><span begin="0.5" end="1.5">are</span></p></tt>"#));
        // untimed text first, better candidates later — quality wins.
        let picked = better_of(vec![plain.clone(), synced_line.clone()]);
        assert!(matches!(picked, Some(Lyrics::Synced(_))));
        let picked = better_of(vec![plain.clone(), syllable.clone()]);
        assert!(matches!(picked, Some(Lyrics::Words(_))));
        let picked = better_of(vec![syllable.clone(), synced_line.clone()]);
        assert!(matches!(picked, Some(Lyrics::Words(_))), "syllable beats line timed");
        // ties keep the first candidate.
        let picked = better_of(vec![synced_line.clone(), plain]);
        assert!(matches!(picked, Some(Lyrics::Synced(_))));
    }

    #[test]
    fn better_of_empty_candidates_is_none() {
        assert!(better_of(vec![None::<Lyrics>]).is_none());
    }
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
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 2);
        assert!((lines[0].begin - 0.5).abs() < 1e-9);
        assert_eq!(lines[0].text(), "First line");
        assert!((lines[1].begin - 2.1).abs() < 1e-9);
        assert_eq!(lines[1].text(), "Second line");
        assert!((lines[0].words[0].end - 2.0).abs() < 1e-9);
    }

    #[test]
    fn parse_ttml_strips_inner_tags() {
        let ttml = r#"<tt><p begin="10.00" end="12.00"><span>hello</span> <span>world</span></p></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text().trim(), "hello world");
    }

    #[test]
    fn parse_ttml_minutes_and_hours() {
        let ttml = r#"<tt><p begin="1:23.45" end="1:24.00">min line</p><p begin="1:02:03.10" end="1:02:05.00">hour line</p></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 2);
        assert!((lines[0].begin - (60.0 + 23.45)).abs() < 1e-9);
        assert!((lines[1].begin - (3600.0 + 120.0 + 3.10)).abs() < 1e-9);
    }

    #[test]
    fn extract_ttml_reads_unicode_and_escapes() {
        let body = r#"{"data":[{"attributes":{"ttml":"é日本\u00e9"}}]}"#;
        assert_eq!(extract_ttml(body), "é日本é");
    }

    #[test]
    fn parse_ttml_words_from_syllables() {
        let ttml = r#"<tt><body><p begin="0.000" end="2.906"><span begin="0.000" end="0.458">Is</span> <span begin="0.458" end="0.806">this</span> <span begin="0.806" end="1.2">the</span></p></body></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words.len(), 3);
        assert_eq!(lines[0].text(), "Is this the");
        assert!((lines[0].words[1].begin - 0.458).abs() < 1e-9);
    }

    #[test]
    fn parse_ttml_words_split_word() {
        let ttml = r#"<tt><body><p begin="1.0" end="1.5"><span begin="1.0" end="1.2">beau</span><span begin="1.2" end="1.5">tiful</span></p></body></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text(), "beautiful");
    }

    #[test]
    fn parse_ttml_plain_spans_stay_synced() {
        let ttml = r#"<tt><p begin="10.00" end="12.00"><span>hello</span> <span>world</span></p></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text().trim(), "hello world");
    }

    #[test]
    fn word_level_ramps_from_zero_to_one() {
        assert_eq!(word_level(0.5, 1.0, 2.0), 0.0);
        assert!((word_level(1.5, 1.0, 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(word_level(3.0, 1.0, 2.0), 1.0);
    }

    #[test]
    fn current_line_finds_last_started_line() {
        let lines = vec![(1.0, "a".to_string()), (2.0, "b".to_string())];
        assert_eq!(current_line(&lines, 0.5), None);
        assert_eq!(current_line(&lines, 1.5), Some(0));
        assert_eq!(current_line(&lines, 2.0), Some(1));
    }

    #[test]
    fn lyrics_timed_lines_words_passthrough() {
        let l = Lyrics::Words(vec![WordLine {
            begin: 1.5,
            line_only: false,
            words: vec![Word { begin: 1.5, end: 2.0, text: "hello ".to_string() }],
        }]);
        assert_eq!(l.timed_lines(), vec![(1.5, "hello".to_string())]);
    }

    #[test]
    fn parse_ttml_empty_falls_back_to_plain() {
        let lyrics = parse_ttml("no elements at all");
        let Lyrics::Plain(text) = lyrics else { panic!("expected Plain") };
        assert!(text.is_empty(), "empty parse must not return raw TTML: {text:?}");
    }

    #[test]
    fn parse_ttml_never_returns_raw_ttml() {
        // Apple's line-timed TTML uses begin="2.255s" — accepted.
        let lyrics = parse_ttml(r#"<tt><body><p begin="2.255s" end="4.000s">hello</p></body></tt>"#);
        let Lyrics::Words(lines) = lyrics else { panic!("expected Words") };
        assert!((lines[0].begin - 2.255).abs() < 1e-9);
        assert!((lines[0].words[0].end - 4.000).abs() < 1e-9);
        assert_eq!(lines[0].text(), "hello");

        // Garbage that no <p> parses must be empty, never raw TTML.
        let lyrics = parse_ttml(r#"<tt><body><p bad="x">not a timed line</p></body></tt>"#);
        let Lyrics::Plain(text) = lyrics else { panic!("expected Plain") };
        assert!(text.is_empty());
        assert!(!text.contains("<tt>"), "raw TTML leaked into the plain fallback: {text:?}");
    }

    // ---- line-only sweep (item 39) ----

    fn line_only(begin: f64, end: f64, text: &str) -> WordLine {
        WordLine {
            begin,
            line_only: true,
            words: vec![Word { begin, end, text: text.to_string() }],
        }
    }

    #[test]
    fn line_only_interval_prefers_explicit_end() {
        let lines = vec![line_only(0.0, 1.5, "a"), line_only(2.0, 3.0, "b")];
        assert_eq!(line_only_interval(&lines, 0), Some((0.0, 1.5)));
    }

    #[test]
    fn line_only_interval_ignores_invalid_explicit_end_and_uses_next_start() {
        let lines = vec![line_only(0.0, 0.0, "a"), line_only(2.0, 3.0, "b")];
        assert_eq!(line_only_interval(&lines, 0), Some((0.0, 2.0)));
        // A later "end" equal to a next start is not strictly later.
        let lines = vec![line_only(0.0, 0.0, "a"), line_only(0.5, 1.0, "b")];
        assert_eq!(line_only_interval(&lines, 0), Some((0.0, 0.5)));
    }

    #[test]
    fn line_only_interval_none_for_final_line_without_end() {
        let lines = vec![line_only(0.0, 0.0, "a")];
        assert_eq!(line_only_interval(&lines, 0), None);
    }

    #[test]
    fn line_only_interval_none_for_genuine_words() {
        let lines = vec![WordLine {
            begin: 0.0,
            line_only: false,
            words: vec![Word { begin: 0.0, end: 1.0, text: "a".to_string() }],
        }];
        assert_eq!(line_only_interval(&lines, 0), None);
    }

    #[test]
    fn line_only_sung_finishes_at_85_and_holds_for_15() {
        // Explicit end, 1.0s interval: sweep completes at 0.85 and holds.
        let lines = vec![line_only(0.0, 1.0, "hello")];
        let (mid, _) = line_only_sung(&lines, 0, 0.3).unwrap();
        assert_eq!(mid, 2, "mid-sweep: f=0.3/0.85≈0.353, sung≈1.76→2");
        assert_eq!(line_only_sung(&lines, 0, 0.85).unwrap(), (5, 5));
        assert_eq!(line_only_sung(&lines, 0, 0.95).unwrap(), (5, 5), "hold must keep the sweep complete");
        assert_eq!(line_only_sung(&lines, 0, 1.0).unwrap(), (5, 5));
    }

    #[test]
    fn line_only_sung_fast_and_slow_lines_both_finish_at_85() {
        let fast = vec![line_only(0.0, 0.4, "line")];
        let (sung, _) = line_only_sung(&fast, 0, 0.34).unwrap();
        assert_eq!(sung, 4, "fast line completes at 85% of its 0.4s interval");
        let slow = vec![line_only(0.0, 4.0, "line")];
        let (sung, _) = line_only_sung(&slow, 0, 3.4).unwrap();
        assert_eq!(sung, 4, "slow line completes at 85% of its 4.0s interval");
    }

    #[test]
    fn line_only_sung_final_line_without_end_has_no_endpoint() {
        let lines = vec![line_only(0.0, 0.0, "line")];
        assert_eq!(line_only_sung(&lines, 0, 0.5), None);
    }

    #[test]
    fn line_only_sung_seek_into_and_out_of_hold() {
        let lines = vec![line_only(0.0, 2.0, "line")]; // hold at 1.7
        let before = line_only_sung(&lines, 0, 0.0).unwrap().0;
        let mid = line_only_sung(&lines, 0, 0.85).unwrap().0;
        let in_hold = line_only_sung(&lines, 0, 1.75).unwrap().0;
        let back = line_only_sung(&lines, 0, 0.5).unwrap().0; // seek back
        assert_eq!(before, 0);
        assert_eq!(mid, 2, "half-through the hold: f=0.5, sung≈2");
        assert_eq!(in_hold, 4, "in hold, stays complete");
        assert_eq!(back, 1, "seeking back recomputes the sweep");
    }

    #[test]
    fn line_only_sung_sweeps_graphemes_not_chars() {
        // "café" decomposed: e + combining acute is one grapheme
        let text = "cafe\u{0301}";
        let lines = vec![line_only(0.0, 1.0, text)];
        let (_, total) = line_only_sung(&lines, 0, 0.5).unwrap();
        assert_eq!(total, 4, "graphemes: c a f é = 4 clusters");
        // か + combining dakuten is one cluster even though it is two codepoints
        let text = "か\u{3099}";
        let lines = vec![line_only(0.0, 1.0, text)];
        let (sung, total) = line_only_sung(&lines, 0, 0.9).unwrap();
        assert_eq!(total, 1);
        assert_eq!(sung, 1);
    }

    #[test]
    fn line_only_sung_inferred_end_from_next_start() {
        let lines = vec![line_only(0.0, 0.0, "line"), line_only(2.0, 3.0, "next")];
        // Interval is 0.0..2.0 (next start); hold finishes at 1.7
        assert_eq!(line_only_sung(&lines, 0, 1.7).unwrap(), (4, 4));
    }

    #[test]
    fn parse_ttml_single_span_cue_is_not_line_only() {
        let ttml = r#"<tt><p begin="1.0" end="2.0"><span begin="1.0" end="2.0">hello</span></p></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words.len(), 1);
        assert!(!lines[0].line_only, "a real cue that is the only one on its line is a genuine word cue");
    }

    #[test]
    fn parse_ttml_line_only_is_marked() {
        let ttml = r#"<tt><p begin="1.0" end="2.0">hello</p></tt>"#;
        let Lyrics::Words(lines) = parse_ttml(ttml) else { panic!("expected Words") };
        assert!(lines[0].line_only);
    }

    // ---- YouTube Music lyrics (N4) ----

    fn load_fixture(name: &str) -> Option<Value> {
        let path = format!("tests/ytm/{}", name);
        let text = std::fs::read_to_string(path).ok()?;
        Some(serde_json::from_str(&text).unwrap())
    }

    struct FakeTransport {
        pages: std::sync::Mutex<Vec<Result<Value, crate::ytm::YtmError>>>,
        log: std::sync::Mutex<Vec<String>>,
    }

    impl crate::ytm::client::Transport for FakeTransport {
        fn post(&self, endpoint: &str, _body: &Value, _params: Option<&str>) -> Result<Value, crate::ytm::YtmError> {
            self.log.lock().unwrap().push(endpoint.to_string());
            let mut pages = self.pages.lock().unwrap();
            if pages.is_empty() {
                return Err(crate::ytm::YtmError::Transport("no page left".into()));
            }
            pages.remove(0)
        }
    }

    fn fake(pages: Vec<Result<Value, crate::ytm::YtmError>>) -> crate::ytm::client::YtmClient {
        let ckpt = FakeTransport {
            pages: std::sync::Mutex::new(pages),
            log: std::sync::Mutex::new(Vec::new()),
        };
        crate::ytm::client::YtmClient::with_transport(Box::new(ckpt))
    }

    /// The `next` response carrying the lyrics tab, as returned by the live
    /// watch playlist endpoint.
    fn next_with_lyrics_tab(browse_id: &str) -> Value {
        serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [
                                {
                                    "tabRenderer": {
                                        "endpoint": {
                                            "browseEndpoint": {
                                                "browseId": browse_id,
                                                "browseEndpointContextSupportedConfigs": {
                                                    "browseEndpointContextMusicConfig": {
                                                        "pageType": "MUSIC_PAGE_TYPE_TRACK_LYRICS"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            ]
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn parse_timed_lyrics_reads_timed_fixture() {
        let Some(f) = load_fixture("lyrics_browse_timed.json") else { return };
        let Some(Lyrics::Synced(lines)) = parse_timed_lyrics(&f) else { panic!("expected Synced") };
        assert_eq!(
            lines,
            vec![(1.0, "First line".to_string()), (2.2, "Second line".to_string())],
            "fixture lines must map to seconds, document order"
        );
    }

    #[test]
    fn parse_plain_lyrics_reads_plain_fixture() {
        let Some(f) = load_fixture("lyrics_browse_plain.json") else { return };
        let Some(Lyrics::Plain(text)) = parse_plain_lyrics(&f) else { panic!("expected Plain") };
        assert_eq!(text, "First line\nSecond line\nThird line");
    }

    #[test]
    fn parse_browse_lyrics_falls_back_to_plain_shape() {
        let Some(f) = load_fixture("lyrics_browse_plain.json") else { return };
        let Some(Lyrics::Plain(text)) = parse_browse_lyrics(&f) else { panic!("expected Plain") };
        assert!(text.contains("First line"));
    }

    #[test]
    fn parse_timed_lyrics_mixed_shape_falls_back_to_plain() {
        let resp = serde_json::json!({
            "contents": {"elementRenderer": {"newElement": {"type": {"componentType": {"model": {
                "timedLyricsModel": {"lyricsData": {"timedLyricsData": [
                    {"lyricLine": "Timed line", "cueRange": {"startTimeMilliseconds": "1000", "endTimeMilliseconds": "2000", "metadata": {"id": "1"}}},
                    {"lyricLine": "Untimed line"}
                ]}}
            }}}}}}
        });
        let Some(Lyrics::Plain(text)) = parse_timed_lyrics(&resp) else { panic!("expected Plain") };
        assert_eq!(text, "Timed line\nUntimed line");
    }

    #[test]
    fn parse_timed_lyrics_tolerates_unparseable_cue_as_plain() {
        let resp = serde_json::json!({
            "contents": {"elementRenderer": {"newElement": {"type": {"componentType": {"model": {
                "timedLyricsModel": {"lyricsData": {"timedLyricsData": [
                    {"lyricLine": "Line", "cueRange": {"startTimeMilliseconds": "nope", "endTimeMilliseconds": "2000", "metadata": {"id": "1"}}}
                ]}}
            }}}}}}
        });
        let Some(Lyrics::Plain(text)) = parse_timed_lyrics(&resp) else { panic!("expected Plain") };
        assert_eq!(text, "Line");
    }

    #[test]
    fn parse_browse_lyrics_returns_none_for_empty_or_absent_shape() {
        let absent = serde_json::json!({"contents": {}});
        assert!(parse_browse_lyrics(&absent).is_none());
        let empty = serde_json::json!({
            "contents": {"elementRenderer": {"newElement": {"type": {"componentType": {"model": {
                "timedLyricsModel": {"lyricsData": {"timedLyricsData": []}}
            }}}}}}
        });
        assert!(parse_browse_lyrics(&empty).is_none());
    }

    #[test]
    fn load_ytm_with_drives_full_flow_through_fake_transport() {
        let Some(timed_fixture) = load_fixture("lyrics_browse_timed.json") else { return };
        let pages = vec![
            Ok(next_with_lyrics_tab("MPLYt_fake-lyrics-id")),
            Ok(timed_fixture),
        ];
        let client = fake(pages);
        let (lyrics, status) = load_ytm_with(&client, "vid123");
        assert!(status.is_none(), "status must be None on success: {:?}", status);
        let Some(Lyrics::Synced(lines)) = lyrics else { panic!("expected Synced, got {:?}", lyrics) };
        assert_eq!(
            lines,
            vec![(1.0, "First line".to_string()), (2.2, "Second line".to_string())]
        );
    }

    #[test]
    fn load_ytm_with_reports_no_lyrics_when_tab_absent() {
        let next = serde_json::json!({
            "contents": {"singleColumnMusicWatchNextResultsRenderer": {"tabbedRenderer": {
                "watchNextTabbedResultsRenderer": {"tabs": [{"tabRenderer": {"unselectable": {}}}]}
            }}}
        });
        let client = fake(vec![Ok(next)]);
        let (lyrics, status) = load_ytm_with(&client, "vid123");
        assert!(lyrics.is_none());
        assert_eq!(status.as_deref(), Some("no lyrics for this song"));
    }

    #[test]
    fn load_ytm_item_without_video_id_is_no_lyrics() {
        let item = MediaItem::new("title".into(), "artist".into(), "album".into(), 100, SourceType::YouTubeMusic, None);
        let (lyrics, status) = load(&item, std::path::Path::new("/tmp/whatever-db"), None);
        assert!(lyrics.is_none());
        assert_eq!(status.as_deref(), Some("no lyrics for this song"));
    }
}
