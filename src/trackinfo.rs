//! Track info (M3): tags + stream properties for local files, Music.app
//! properties for Apple tracks, plus Apple credits from amp-api.

use crate::models::{MediaItem, SourceType};
use std::path::{Path, PathBuf};

pub type Rows = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub struct CreditGroup {
    pub title: String,
    pub credits: Vec<(String, String)>, // (name, roles)
}

pub enum TrackInfoMsg {
    Props(String, Result<Rows, String>),
    Credits(String, Result<Vec<CreditGroup>, String>),
}

/// Split a lofty `ItemKey` Debug name into lowercase, space-separated words.
pub fn key_label(k: &lofty::prelude::ItemKey) -> String {
    match k {
        lofty::prelude::ItemKey::Unknown(s) => s.to_lowercase(),
        _ => {
            let dbg = format!("{:?}", k);
            let mut out = String::new();
            for (i, c) in dbg.chars().enumerate() {
                if i > 0 && c.is_uppercase() {
                    out.push(' ');
                }
                out.push(c.to_ascii_lowercase());
            }
            out
        }
    }
}

/// Read local file tags + stream properties. Throws (Err with a message)
/// when the file can't be read; missing values are skipped.
pub fn local_props(path: &Path) -> Result<Rows, String> {
    use lofty::prelude::*;
    let tagged = lofty::read_from_path(path).map_err(|e| format!("{}", e))?;
    let props = tagged.properties();
    let mut rows: Rows = Vec::new();

    rows.push(("path".to_string(), path.to_string_lossy().into_owned()));
    rows.push(("format".to_string(), format!("{:?}", tagged.file_type()).to_lowercase()));

    let secs = props.duration().as_secs();
    if secs > 0 {
        rows.push(("duration".to_string(), format!("{}:{:02}", secs / 60, secs % 60)));
    }
    if let Some(b) = props.audio_bitrate() {
        rows.push(("bitrate".to_string(), format!("{b} kbps")));
    }
    if let Some(sr) = props.sample_rate() {
        rows.push(("sample rate".to_string(), format!("{sr} hz")));
    }
    if let Some(bd) = props.bit_depth() {
        rows.push(("bit depth".to_string(), format!("{bd} bit")));
    }
    if let Some(ch) = props.channels() {
        rows.push(("channels".to_string(), ch.to_string()));
    }
    if let Ok(md) = std::fs::metadata(path) {
        rows.push(("size".to_string(), format!("{:.1} mb", md.len() as f64 / 1_000_000.0)));
    }

    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    if let Some(tag) = tag {
        for item in tag.items() {
            let key = key_label(item.key());
            match item.value() {
                lofty::tag::ItemValue::Text(t) => {
                    if item.key() == &lofty::prelude::ItemKey::Lyrics {
                        let lines = t.lines().count();
                        if lines > 0 {
                            rows.push(("lyrics".to_string(), format!("{lines} lines")));
                        }
                    } else if !t.is_empty() {
                        rows.push((key, t.clone()));
                    }
                }
                lofty::tag::ItemValue::Locator(l) => {
                    if item.key() == &lofty::prelude::ItemKey::Lyrics {
                        let lines = l.lines().count();
                        if lines > 0 {
                            rows.push(("lyrics".to_string(), format!("{lines} lines")));
                        }
                    } else if !l.is_empty() {
                        rows.push((key, l.clone()));
                    }
                }
                lofty::tag::ItemValue::Binary(b) => {
                    rows.push((key, format!("{} bytes", b.len())));
                }
            }
        }
        let pics = tag.pictures();
        if !pics.is_empty() {
            rows.push(("artwork".to_string(), format!("{} picture(s)", pics.len())));
        }
    }

    Ok(rows)
}

/// AppleScript/JXA: fetch Music.app track properties for `pid`.
/// Only runs when Music.app is actually running (never launches it).
const APPLE_PROPS: &str = r#"function run(argv) {
  const t = Application('Music').libraryPlaylists[0].tracks.whose({persistentID: argv[0]})[0];
  const out = [];
  const f = (k, g) => { try { const v = g(); if (v !== null && v !== undefined && v !== '' && v !== 0) out.push([k, String(v)]); } catch (e) {} };
  f('composer', () => t.composer());
  f('album artist', () => t.albumArtist());
  f('genre', () => t.genre());
  f('year', () => t.year());
  f('track', () => t.trackNumber() ? t.trackNumber() + ' of ' + t.trackCount() : '');
  f('disc', () => t.discNumber() ? t.discNumber() + ' of ' + t.discCount() : '');
  f('bpm', () => t.bpm());
  f('grouping', () => t.grouping());
  f('work', () => t.work());
  f('movement', () => t.movement());
  f('comment', () => t.comment());
  f('kind', () => t.kind());
  f('bit rate', () => t.bitRate() ? t.bitRate() + ' kbps' : '');
  f('sample rate', () => t.sampleRate() ? t.sampleRate() + ' hz' : '');
  f('date added', () => t.dateAdded().toISOString().slice(0, 10));
  f('play count', () => t.playedCount());
  f('rating', () => t.rating() ? (t.rating() / 20) + '/5' : '');
  return JSON.stringify(out);
}"#;

pub fn apple_props(pid: &str) -> Result<Rows, String> {
    if !crate::art::music_is_running() {
        return Err("music.app isn't running".into());
    }
    let mut child = std::process::Command::new("osascript")
        .arg("-l")
        .arg("JavaScript")
        .arg("-")
        .arg(pid)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("spawning osascript: {e}"))?;
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("stdin piped");
        stdin.write_all(APPLE_PROPS.as_bytes())
            .map_err(|e| format!("writing AppleScript to osascript stdin: {e}"))?;
    }
    let out = child.wait_with_output()
        .map_err(|e| format!("running osascript: {e}"))?;
    if !out.status.success() {
        return Err("music.app didn't answer".into());
    }
    parse_apple_props(&String::from_utf8_lossy(&out.stdout))
}

/// Read the JSON array of [key, value] pairs the JXA script emits.
pub fn parse_apple_props(json: &str) -> Result<Rows, String> {
    let v: serde_json::Value = serde_json::from_str(json.trim())
        .map_err(|e| format!("parsing apple props: {e}"))?;
    let arr = v.as_array().ok_or_else(|| "apple props: not an array".to_string())?;
    let mut rows = Vec::new();
    for item in arr {
        let pair = item.as_array().ok_or_else(|| "apple props: not a pair".to_string())?;
        if pair.len() != 2 { continue; }
        let Some(key) = pair[0].as_str() else { continue; };
        let value = match &pair[1] {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        rows.push((key.to_string(), value));
    }
    Ok(rows)
}

/// `&amp; &lt; &gt; &quot; &#39;` → the literal character. Single pass,
/// so nested entities decode one level per pass.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let Some(pos) = rest.find('&') else { out.push_str(rest); break; };
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let mut matched = false;
        for (from, to) in [
            ("&amp;", "&"),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&quot;", "\""),
            ("&#39;", "'"),
        ] {
            if let Some(after) = tail.strip_prefix(from) {
                out.push_str(to);
                rest = after;
                matched = true;
                break;
            }
        }
        if !matched {
            out.push('&');
            rest = &rest[pos + 1..];
        }
    }
    out
}

/// `data[]` = groups (`attributes.title`, HTML-unescaped, lowercased —
/// it's chrome), each with `relationships.credit-artists.data[]
/// .attributes.{name, roleNames[]}` (roles joined with ", ").
pub fn parse_credits(body: &str) -> Vec<CreditGroup> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new(); };
    let Some(data) = v.get("data").and_then(|d| d.as_array()) else { return Vec::new(); };
    let mut out = Vec::new();
    for group in data {
        let attrs = group.get("attributes");
        let title = attrs
            .and_then(|a| a.get("title"))
            .and_then(|t| t.as_str())
            .map(unescape)
            .map(|t| t.to_lowercase())
            .unwrap_or_default();
        let mut credits = Vec::new();
        if let Some(rel) = group.get("relationships")
            .and_then(|r| r.get("credit-artists"))
            .and_then(|r| r.get("data"))
            .and_then(|d| d.as_array())
        {
            for c in rel {
                let Some(c_attrs) = c.get("attributes") else { continue };
                let name = c_attrs.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let roles = c_attrs.get("roleNames")
                    .and_then(|r| r.as_array())
                    .map(|arr| arr.iter().filter_map(|r| r.as_str()).collect::<Vec<&str>>().join(", "))
                    .unwrap_or_default();
                if !name.is_empty() {
                    credits.push((name.to_string(), roles));
                }
            }
        }
        if !title.is_empty() || !credits.is_empty() {
            out.push(CreditGroup { title, credits });
        }
    }
    out
}

pub fn fetch_credits(catalog_id: &str, db_path: &Path) -> Result<Vec<CreditGroup>, String> {
    use crate::catalog::{self, CatalogTransport};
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
            Err(_) => return Err("apple token expired".into()),
        }
    }

    let url = format!(
        "https://amp-api.music.apple.com/v1/catalog/us/songs/{catalog_id}/credits?l=en-US"
    );
    let mut retried = false;
    loop {
        let headers: Vec<(&str, String)> = vec![
            ("Authorization", format!("Bearer {}", amp_token.as_deref().unwrap_or(""))),
            ("Origin", "https://music.apple.com".to_string()),
            ("User-Agent", "Mozilla/5.0".to_string()),
        ];
        let headers_ref: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let result = match catalog::CurlCatalogTransport.get_json(&url, &headers_ref) {
            Ok(r) => r,
            Err(e) => return Err(format!("credits request failed: {e:#}")),
        };
        match result.status {
            200 => return Ok(parse_credits(&result.body)),
            404 => return Ok(vec![]), // code 40403 = no credits
            401 | 403 => {
                if retried {
                    return Err("apple token expired".into());
                }
                retried = true;
                match catalog::fetch_amp_token(&catalog::CurlCatalogTransport) {
                    Ok(fresh) => {
                        if let Ok(mut db) = crate::db::Db::open(db_path) {
                            let _ = db.set_meta("amp_token", &fresh);
                        }
                        amp_token = Some(fresh);
                        continue;
                    }
                    Err(_) => return Err("apple token expired".into()),
                }
            }
            code => return Err(format!("credits request failed: HTTP {code}")),
        }
    }
}

/// Spawn the background track-info load. Sends `Props` for the item, then
/// (for Apple items with a non-empty catalog id) `Credits`.
pub fn spawn(item: MediaItem, db_path: PathBuf, skip_credits: bool) -> std::sync::mpsc::Receiver<TrackInfoMsg> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let id = item.id.clone();
        let props = match item.source_type {
            SourceType::Local => match item.file_path.as_ref() {
                Some(p) => local_props(p),
                None => Err("no file".into()),
            },
            SourceType::AppleMusic => match item.music_id.as_ref() {
                Some(pid) => apple_props(pid),
                None => Err("no music.app id".into()),
            },
            SourceType::YouTubeMusic => Err("no track info for this song".into()),
        };
        let _ = tx.send(TrackInfoMsg::Props(id.clone(), props));
        if item.source_type == SourceType::AppleMusic && !skip_credits {
            if let Some(cid) = item.catalog_id.as_ref().filter(|s| !s.is_empty()) {
                let credits = fetch_credits(cid, &db_path);
                let _ = tx.send(TrackInfoMsg::Credits(id, credits));
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_label_known() {
        assert_eq!(key_label(&lofty::prelude::ItemKey::AlbumArtist), "album artist");
        assert_eq!(key_label(&lofty::prelude::ItemKey::TrackTitle), "track title");
    }

    #[test]
    fn key_label_unknown() {
        assert_eq!(key_label(&lofty::prelude::ItemKey::Unknown("FOO".into())), "foo");
    }

    #[test]
    fn local_props_missing_path() {
        assert!(local_props(Path::new("/nonexistent/path/to/nothing.mp3")).is_err());
    }

    #[test]
    fn parse_apple_props_keeps_order() {
        let rows = parse_apple_props(r#"[["composer","A"],["year","1975"]]"#).unwrap();
        assert_eq!(rows, vec![("composer".to_string(), "A".to_string()), ("year".to_string(), "1975".to_string())]);
    }

    #[test]
    fn parse_apple_props_rejects_garbage() {
        assert!(parse_apple_props("not json").is_err());
        assert!(parse_apple_props("{}").is_err());
    }

    #[test]
    fn parse_credits_fixture() {
        let body = r#"{"data":[{"attributes":{"title":"PERFORMING ARTISTS &amp; CO"},"relationships":{"credit-artists":{"data":[{"attributes":{"name":"Freddie Mercury","roleNames":["Lead Vocals","Piano"]}}]}}}]}"#;
        let groups = parse_credits(body);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].title, "performing artists & co");
        assert_eq!(groups[0].credits, vec![("Freddie Mercury".to_string(), "Lead Vocals, Piano".to_string())]);
    }

    #[test]
    fn parse_credits_empty() {
        assert!(parse_credits("{}").is_empty());
    }

    #[test]
    fn unescape_fixture() {
        assert_eq!(unescape("a &amp; b &lt; c &gt; d &quot; e &#39; f"), "a & b < c > d \" e ' f");
    }
}
