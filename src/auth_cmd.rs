//! `aurora auth` — auth health report + re-auth helper for the two
//! credentialed surfaces (Apple Music `media-user-token` in the Keychain,
//! YouTube Music auth spec in a file or the Keychain).
//!
//! Non-interactive by default: prints per-side presence, then verifies
//! present tokens with one live request each (non-fatal on network
//! failure — reported as "unknown"). `--open` opens both login tabs in the
//! default browser first. `--capture <apple|ytm>` takes the value through
//! a masked prompt and stores it (Apple: Keychain; YTM: Keychain entry
//! `ytm-auth`, re-pointing `ytm_auth` at it in config if you set it).

use anyhow::{bail, Context, Result};
use std::io::{self, BufRead, Write};

pub(crate) fn keychain_write(account: &str, value: &str) -> Result<()> {
    let out = std::process::Command::new("security")
        .args([
            "add-generic-password",
            "-U",
            "-s",
            "aurora",
            "-a",
            account,
            "-w",
            value,
        ])
        .output()
        .context("running security add-generic-password")?;
    if !out.status.success() {
        bail!(
            "security add-generic-password exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

#[cfg(not(test))]
use std::sync::mpsc::RecvTimeoutError;
#[cfg(not(test))]
use std::time::Duration;

pub fn run(open: bool, capture: Option<&str>, browser: bool) -> Result<()> {
    let config = crate::config::Config::load()?;

    #[cfg(not(test))]
    if browser {
        return auth_browser_capture();
    }
    #[cfg(test)]
    if browser {
        anyhow::bail!("browser capture not available in tests");
    }

    if open {
        let _ = std::process::Command::new("open")
            .arg("https://music.apple.com")
            .arg("https://music.youtube.com")
            .status();
        println!("login tabs opened — sign in (or re-login) in the browser, then press Enter here.");
        io::stdin().lock().read_line(&mut String::new())?;
    }

    if let Some(side) = capture {
        let url = match side {
            "apple" => "https://music.apple.com",
            _ => "https://music.youtube.com",
        };
        let _ = std::process::Command::new("open").arg(url).status();
        println!("tab opened — sign in there, then press Enter here.");
        io::stdin().lock().read_line(&mut String::new())?;
        capture_value(side)?;
        return report_and_probe(crate::config::Config::load()?);
    }

    report_and_probe(config)
}

fn report_and_probe(config: crate::config::Config) -> Result<()> {
    let apple_token = crate::catalog::apple_token();
    let ytm_spec = config.ytm_auth.as_deref().unwrap_or("").trim().to_string();
    let ytm_usable = !ytm_spec.is_empty() && crate::ytm::client::ytm_auth_usable(Some(&ytm_spec));

    println!("auth check");
    println!(
        "  Apple: {}",
        match apple_token {
            Some(_) => "media-user-token present in Keychain".to_string(),
            None => "media-user-token missing — login needed".to_string(),
        }
    );
    println!(
        "  YouTube Music: {}",
        match (ytm_spec.is_empty(), ytm_usable) {
            (true, _) => "ytm_auth not configured".to_string(),
            (false, true) => "auth spec usable".to_string(),
            (false, false) => "auth spec present but unusable — file/keychain value needs re-capture".to_string(),
        }
    );

    #[cfg(not(test))]
    if !config.ytm_auth.as_deref().unwrap_or("").is_empty() || apple_token.is_some() {
        let catalog_id = crate::db::Db::open(&config.db_path)
            .ok()
            .and_then(|db| db.list_songs("").ok())
            .and_then(|items| items.into_iter().find_map(|i| i.catalog_id))
            .filter(|c| !c.trim().is_empty());
        let rx = crate::auth_probe::spawn(
            config.db_path.clone(),
            if apple_token.is_some() { catalog_id } else { None },
            if ytm_usable { Some(ytm_spec.clone()) } else { None },
        );
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(msg) => {
                println!("  Apple probe: {}", fmt_verdict(msg.apple));
                println!("  YTM probe:   {}", fmt_verdict(msg.ytm));
            }
            Err(RecvTimeoutError::Timeout) => {
                println!("  probe timed out — treating as unknown (offline or slow network)");
            }
            Err(RecvTimeoutError::Disconnected) => {
                println!("  probe worker ended without a verdict");
            }
        }
    }

    let mut bad = false;
    if apple_token.is_none() {
        bad = true;
        println!("Apple: run `aurora --auth-capture apple` (opens the Safari tab, masked paste, stores + probes)");
    }
    if ytm_spec.is_empty() || !ytm_usable {
        bad = true;
        println!("YouTube Music: run `aurora --auth-capture ytm` (masked paste — the reliable path) or `aurora --auth-browser` (scripted; Google may gate it)");
    }
    if bad {
        bail!("auth incomplete");
    }
    Ok(())
}

/// Launch the scripted Chromium extractor: the user logs in inside the window,
/// then the cookie header is written to ~/.config/aurora/ytm-headers.json and the
/// `aurora`/`ytm-auth` Keychain entry.
#[cfg(not(test))]
fn auth_browser_capture() -> Result<()> {
    let script = std::env::current_dir()?.join("scripts/auth-browser.mjs");
    if !script.exists() {
        anyhow::bail!("scripts/auth-browser.mjs not found ({}) — run `aurora` from the aurora repo root", script.display());
    }
    let status = std::process::Command::new("node").arg(&script).status()?;
    if !status.success() {
        anyhow::bail!("browser auth capture failed (exit {status})");
    }
    Ok(())
}

#[cfg(not(test))]
fn fmt_verdict(v: Option<crate::auth_probe::Verdict>) -> &'static str {
    match v {
        Some(crate::auth_probe::Verdict::Alive) => "alive",
        Some(crate::auth_probe::Verdict::Dead) => "DEAD — re-auth needed",
        Some(crate::auth_probe::Verdict::Unknown) => "unknown (network/offline — not proof of death)",
        None => "not probed (missing token or disabled source)",
    }
}


/// Normalize a pasted YTM value into the JSON shape the client parses.
/// Accepts a JSON object, a raw header dump ("Cookie: …" anywhere in the
/// text), or a bare cookie string — junk around the cookie is ignored.
fn normalize_ytm_paste(value: &str) -> Result<String> {
    let trimmed = value.trim();
    // 1) JSON object anywhere in the text?
    if let Some(v) = extract_json_object(trimmed) {
        if let Some(cookie) = v.get("cookie").and_then(|c| c.as_str().map(|s| s.trim().to_string())) {
            if !cookie.is_empty() {
                let authuser = v.get("x-goog-authuser").and_then(|u| u.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).unwrap_or_else(|| "0".into());
                return Ok(serde_json::json!({ "cookie": cookie, "x-goog-authuser": authuser }).to_string());
            }
        }
    }
    // 2) Cookie region: a run of cookie pairs anywhere in the text. Search
    //    for all candidate matches; prefer one carrying the 3PAPISID marker.
    let re = regex::Regex::new(r"[A-Za-z0-9_.%~+/-]+=[A-Za-z0-9_.%~+=/-]+(?:\s*;\s*[A-Za-z0-9_.%~+/-]+=[A-Za-z0-9_.%~+=/-]+)+").unwrap();
    let mut best = String::new();
    for m in re.find_iter(trimmed) {
        let mut candidate = m.as_str().trim().to_string();
        // Cut at the first following header marker (dump uses 'j' as a
        // separator but the marker letter 'j' can also appear inside a value
        // start; a real "x-" marker starts a header).
        for marker in ["x-goog-authuser", "x-youtube-", "x-origin", "priority:"] {
            if let Some(p) = candidate.to_ascii_lowercase().find(marker) {
                candidate.truncate(p);
                break;
            }
        }
        let candidate = candidate.trim().trim_matches('j').trim().to_string();
        if candidate.to_ascii_lowercase().contains("__secure-3papisid") {
            return finish_ytm_json(candidate, trimmed);
        }
        if candidate.len() > best.len() {
            best = candidate;
        }
    }
    if !best.is_empty() {
        return finish_ytm_json(best, trimmed);
    }
    // 3) No pair run: look for the longest maximal cookie-charset run.
    let mut run = String::new();
    let mut cur = String::new();
    for ch in trimmed.chars() {
        if is_cookie_char(ch) { cur.push(ch); } else { if cur.len() > run.len() { run = std::mem::take(&mut cur); } else { cur.clear(); } }
    }
    if cur.len() > run.len() { run = cur; }
    if run.is_empty() {
        bail!("no cookie found in paste");
    }
    finish_ytm_json(run, trimmed)
}

fn finish_ytm_json(cookie: String, text: &str) -> Result<String> {
    let cookie = cookie.trim().to_string();
    if cookie.is_empty() {
        bail!("no cookie found in paste");
    }
    let lower = text.to_ascii_lowercase();
    let mut authuser = "0".to_string();
    if let Some(pos) = lower.find("x-goog-authuser:") {
        let val = text[pos + "x-goog-authuser:".len()..]
            .trim()
            .split(['\n', 'j'])
            .next()
            .unwrap_or("0")
            .trim()
            .to_string();
        if !val.is_empty() {
            authuser = val;
        }
    }
    Ok(serde_json::json!({ "cookie": cookie, "x-goog-authuser": authuser }).to_string())
}

/// Look for a JSON object anywhere in the text and return it.
fn extract_json_object(text: &str) -> Option<serde_json::Value> {
    let mut best: Option<serde_json::Value> = None;
    let mut offset = 0;
    while let Some(start) = text[offset..].find('{') {
        let start = offset + start;
        let mut depth = 0usize;
        let mut end = None;
        for (i, ch) in text[start..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(start + i + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end) = end {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text[start..end]) {
                if v.get("cookie").is_some() {
                    return Some(v);
                }
                best = Some(v);
            }
        }
        offset = start + 1;
    }
    best
}

fn is_cookie_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '=' | ';' | '-' | '_' | '.' | '%' | '~' | '+' | '/' | ':' | '@' | ' ')
}

/// Short how-to shown before each masked prompt.
fn print_capture_instructions(side: &str) {
    if side == "ytm" {
        println!(
            "How to get the cookie (works in Safari/Chrome/Brave DevTools):\
             \n  1. In a browser signed in to music.youtube.com, open DevTools (Safari: Cmd+Option+I, Chrome/Brave: F12).\
             \n  2. Open the Network tab, then reload music.youtube.com.\
             \n  3. Click any request to music.youtube.com (e.g. /youtubei/v1/browse).\
             \n  4. Right-click the request -> Copy -> Copy Request headers (or copy the header block).\
             \n  5. Paste that whole dump here. The cookie line inside it is extracted automatically.\
             \nPress Enter / click OK below, then paste when prompted.\
            "
        );
    } else {
        println!(
            "How to get the Apple Music media token:\
             \n  1. Open music.apple.com signed in to your Apple ID.\
             \n  2. DevTools (Safari: Cmd+Option+I, Chrome: F12) -> Network -> reload.\
             \n  3. Find a music.apple.com request; copy the media-user-token request header (long, starts with eyJ).\
             \n  4. Paste it here.\
            "
        );
    }
}

fn capture_value(side: &str) -> Result<()> {
    print_capture_instructions(side);
    let value = masked_prompt_manual(side)?;
    let value = value.trim().to_string();
    if value.is_empty() {
        bail!("empty value — nothing stored");
    }
    match side {
        "apple" => {
            crate::catalog::set_apple_token(&value)?;
            println!("stored media-user-token in Keychain (aurora/media-user-token)");
        }
        "ytm" => {
            let value = normalize_ytm_paste(&value)?;
            if !value.to_ascii_lowercase().contains("__secure-3papisid") {
                bail!("paste is missing __Secure-3PAPISID — not a valid YTM session. Nothing stored.");
            }
            keychain_write("ytm-auth", &value)?;
            println!("stored YTM auth in Keychain (aurora/ytm-auth)");
            point_ytm_auth_at_keychain()?;
        }
        other => bail!("unknown auth side '{other}' (expected apple|ytm)"),
    }
    Ok(())
}


fn point_ytm_auth_at_keychain() -> Result<()> {
    let h = std::env::var("HOME")?;
    let path = std::path::PathBuf::from(h).join(".config/aurora/config.toml");
    let backup = path.with_extension("toml.bak");
    let current = std::fs::read_to_string(&path).context("reading config.toml")?;
    let mut out = String::new();
    let mut found = false;
    for line in current.lines() {
        if line.trim_start().starts_with("ytm_auth") && line.contains('=') {
            out.push_str("ytm_auth = \"keychain\"\n");
            found = true;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !found {
        out.push_str("\nytm_auth = \"keychain\"\n");
    }
    std::fs::copy(&path, &backup).context("backing up config.toml")?;
    std::fs::write(&path, out).context("writing config.toml")?;
    println!("config.toml now points ytm_auth at the Keychain (backup: {})", backup.display());
    Ok(())
}

/// Plain (non-raw-mode) masked prompt: read a line with echo disabled via
/// crossterm raw mode, byte-wise.
fn masked_prompt_manual(side: &str) -> Result<String> {
    use crossterm::event::{read, Event, KeyCode, KeyEventKind};
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
    let label = if side == "apple" { "media-user-token" } else { "ytm auth (cookie or header JSON)" };
    io::stdout().write_all(format!("{label} (input hidden): ").as_bytes())?;
    let _ = io::stdout().flush();
    enable_raw_mode()?;
    let mut value = String::new();
    loop {
        match read()? {
            Event::Key(k) if k.kind == KeyEventKind::Press => match k.code {
                KeyCode::Enter => break,
                KeyCode::Backspace => { value.pop(); }
                KeyCode::Char(c) => value.push(c),
                _ => {}
            },
            _ => {}
        }
    }
    disable_raw_mode()?;
    io::stdout().write_all(b"\n")?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::normalize_ytm_paste;

    #[test]
    fn normalize_raw_header_dump() {
        let raw = ":method: POSTj:scheme: httpsj:authority: music.youtube.comjCookie: SIDCC=a; b=1; __Secure-3PAPISID=xyzjX-Goog-AuthUser: 0jX-Youtube-Bootstrap-Logged-In: truej";
        let json = normalize_ytm_paste(raw).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["cookie"], "SIDCC=a; b=1; __Secure-3PAPISID=xyz");
        assert_eq!(v["x-goog-authuser"], "0");
    }

    #[test]
    fn normalize_json_passthrough() {
        let json = normalize_ytm_paste("{\"cookie\":\"a=b\"}").unwrap();
        assert!(json.contains("\"cookie\":\"a=b\""));
    }

    #[test]
    fn normalize_bare_cookie() {
        let json = normalize_ytm_paste("a=1; b=2; __Secure-3PAPISID=x").unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["cookie"], "a=1; b=2; __Secure-3PAPISID=x");
    }
}

#[cfg(test)]
mod tests2 {
    use super::normalize_ytm_paste;

    #[test]
    fn junk_around_cookie_is_ignored() {
        let text = "Here is my paste:\ncookie = junk, not a marker\nSome note\nSIDCC=a; __Secure-3PAPISID=xyz; VISITOR_INFO1_LIVE=1\nAnd more junk\n";
        let v: serde_json::Value = serde_json::from_str(&normalize_ytm_paste(text).unwrap()).unwrap();
        assert!(v["cookie"].as_str().unwrap().contains("__Secure-3PAPISID=xyz"));
    }

    #[test]
    fn json_embedded_in_text() {
        let text = "here: {\"cookie\":\"a=b; __Secure-3PAPISID=zz\"} trailing";
        let v: serde_json::Value = serde_json::from_str(&normalize_ytm_paste(text).unwrap()).unwrap();
        assert_eq!(v["cookie"], "a=b; __Secure-3PAPISID=zz");
    }

    #[test]
    fn raw_dump_with_junk_lines() {
        let text = "junk\n:method: POST\nj:scheme: https\njCookie: SIDCC=a; __Secure-3PAPISID=b\njX-Goog-AuthUser: 0\njPriority: u=3\njnote";
        let v: serde_json::Value = serde_json::from_str(&normalize_ytm_paste(text).unwrap()).unwrap();
        assert!(v["cookie"].as_str().unwrap().contains("__Secure-3PAPISID=b"));
        assert_eq!(v["x-goog-authuser"], "0");
    }
}
