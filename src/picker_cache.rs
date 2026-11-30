//! Cache the terminal picker query ($TERM_PROGRAM + $ZELLIJ) so a launch
//! doesn't pay the query cost every time.

use crate::db::Db;

/// Cache key: $TERM_PROGRAM + whether $ZELLIJ is set.
pub fn cache_key() -> String {
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_else(|_| "unknown".to_string());
    let zellij = if std::env::var_os("ZELLIJ").is_some() { "zellij" } else { "plain" };
    format!("picker:{}:{}", term_program, zellij)
}

fn protocol_name(p: ratatui_image::picker::ProtocolType) -> &'static str {
    match p {
        ratatui_image::picker::ProtocolType::Halfblocks => "Halfblocks",
        ratatui_image::picker::ProtocolType::Sixel => "Sixel",
        ratatui_image::picker::ProtocolType::Kitty => "Kitty",
        ratatui_image::picker::ProtocolType::Iterm2 => "Iterm2",
    }
}

fn parse_protocol(s: &str) -> Option<ratatui_image::picker::ProtocolType> {
    match s {
        "Halfblocks" => Some(ratatui_image::picker::ProtocolType::Halfblocks),
        "Sixel" => Some(ratatui_image::picker::ProtocolType::Sixel),
        "Kitty" => Some(ratatui_image::picker::ProtocolType::Kitty),
        "Iterm2" => Some(ratatui_image::picker::ProtocolType::Iterm2),
        _ => None,
    }
}

fn parse_cached(v: &str) -> Option<((u16, u16), ratatui_image::picker::ProtocolType)> {
    let (size, proto) = v.split_once('|')?;
    let (w, h) = size.split_once('x')?;
    let w: u16 = w.parse().ok()?;
    let h: u16 = h.parse().ok()?;
    Some(((w, h), parse_protocol(proto)?))
}

/// Load the cached picker for the current environment, or query the terminal.
/// On a successful query the result is stored in `meta` under the key.
pub fn load(db: &mut Db) -> ratatui_image::picker::Picker {
    let key = cache_key();
    if let Some(v) = db.get_meta(&key) {
        if let Some((size, proto)) = parse_cached(&v) {
            let mut p = ratatui_image::picker::Picker::from_fontsize(size);
            p.set_protocol_type(proto);
            return p;
        }
    }
    match ratatui_image::picker::Picker::from_query_stdio() {
        Ok(p) => {
            let (w, h) = p.font_size();
            let _ = db.set_meta(&key, &format!("{}x{}|{}", w, h, protocol_name(p.protocol_type())));
            p
        }
        Err(_) => ratatui_image::picker::Picker::from_fontsize((8, 16)),
    }
}

/// Drop the cached picker meta (called when the user presses `i` so the
/// next launch re-queries).
pub fn clear(db: &mut Db) {
    let _ = db.delete_meta(&cache_key());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cached_roundtrip() {
        let (size, proto) = parse_cached("8x16|Kitty").unwrap();
        assert_eq!(size, (8u16, 16u16));
        assert_eq!(protocol_name(proto), "Kitty");
    }

    #[test]
    fn parse_cached_rejects_garbage() {
        assert!(parse_cached("nope").is_none());
        assert!(parse_cached("8x16|Bogus").is_none());
        assert!(parse_cached("w x h|Kitty").is_none());
    }
}
