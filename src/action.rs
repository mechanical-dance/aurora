#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Quit,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    AddToQueue,
    PlayNext,
    QueueRemove,
    ClearQueue,
    QueueMoveUp,
    QueueMoveDown,
    SaveQueue,
    MoveUp,
    MoveDown,
    PageUp,
    PageDown,
    Top,
    Bottom,
    Left,
    Right,
    Play,
    TogglePause,
    Next,
    Prev,
    SeekBack,
    SeekForward,
    CycleSort,
    ToggleShuffle,
    CycleRepeat,
    ToggleVisualizer,
    ToggleLyrics,
    ToggleLock,
    Search,
    Index,
    ForceIndex,
    Refresh,
    Help,
    Palette,
    /// Set the media-user-token for Apple lyrics (palette-only).
    SetAppleToken,
    /// Open the theme picker (palette-only). Also reachable via the `:theme` magic word.
    Theme,
    ToggleSidebar,
    ToggleLibrary,
    ToggleNowPlaying,
    ContextMenu,
    /// Toggle selection mode: first press marks the cursor track and anchors there.
    Mark,
    /// Fallback stepwise selection: select current track, move up.
    RangeMarkUp,
    /// Fallback stepwise selection: select current track, move down.
    RangeMarkDown,
    /// Yank selected tracks (or the cursor track) into the copy buffer.
    CopyTracks,
    /// Remove all selected tracks.
    ClearMarks,
    /// Open the destination picker for selected tracks (or the cursor track).
    AddToPlaylist,
    /// Open the destination picker for the copied batch.
    PasteCopy,
    /// Jump to the first row in the current list starting with the letter.
    /// Triggered by the configured jump modifier + letter (Alt/Option+letter by default).
    JumpToLetter,
    /// Toggle the favorite flag on the cursor track (and its linked group).
    ToggleFavorite,
    /// Sidebar: expand/collapse the library row or toggle a source child.
    /// (Queue and playlists rows are handled by their own pass.)
    Tab,
}

/// All actions, in definition order.
pub const ALL: &[Action] = &[
    Action::Quit,
    Action::VolumeUp,
    Action::VolumeDown,
    Action::ToggleMute,
    Action::AddToQueue,
    Action::PlayNext,
    Action::QueueRemove,
    Action::ClearQueue,
    Action::QueueMoveUp,
    Action::QueueMoveDown,
    Action::SaveQueue,
    Action::MoveUp,
    Action::MoveDown,
    Action::PageUp,
    Action::PageDown,
    Action::Top,
    Action::Bottom,
    Action::Left,
    Action::Right,
    Action::Play,
    Action::TogglePause,
    Action::Next,
    Action::Prev,
    Action::SeekBack,
    Action::SeekForward,
    Action::CycleSort,
    Action::ToggleShuffle,
    Action::CycleRepeat,
    Action::ToggleVisualizer,
    Action::ToggleLyrics,
    Action::ToggleLock,
    Action::Search,
    Action::Index,
    Action::ForceIndex,
    Action::Refresh,
    Action::Help,
    Action::Palette,
    Action::SetAppleToken,
    Action::Theme,
    Action::ToggleSidebar,
    Action::ToggleLibrary,
    Action::ToggleNowPlaying,
    Action::ContextMenu,
    Action::Mark,
    Action::RangeMarkUp,
    Action::RangeMarkDown,
    Action::CopyTracks,
    Action::ClearMarks,
    Action::AddToPlaylist,
    Action::PasteCopy,
    Action::JumpToLetter,
    Action::Tab,
    Action::ToggleFavorite,
];

impl Action {

    /// The human label for display. Internal action names (used for config
    /// keys, parsing, and matching) never change; the label is what the
    /// palette, help, and menus show.
    pub const fn label(&self) -> &'static str {
        match self {
            Action::ToggleFavorite => "favorite",
            Action::Mark => "select",
            Action::RangeMarkUp => "select up",
            Action::RangeMarkDown => "select down",
            Action::CopyTracks => "copy selection",
            Action::ClearMarks => "clear selection",
            _ => self.name(),
        }
    }

    pub const fn name(&self) -> &'static str {
        match self {
            Action::Quit => "quit",
            Action::VolumeUp => "volume-up",
            Action::VolumeDown => "volume-down",
            Action::ToggleMute => "toggle-mute",
            Action::AddToQueue => "add-to-queue",
            Action::PlayNext => "play-next",
            Action::QueueRemove => "queue-remove",
            Action::ClearQueue => "clear-queue",
            Action::QueueMoveUp => "queue-move-up",
            Action::QueueMoveDown => "queue-move-down",
            Action::SaveQueue => "save-queue",
            Action::MoveUp => "move-up",
            Action::MoveDown => "move-down",
            Action::PageUp => "page-up",
            Action::PageDown => "page-down",
            Action::Top => "top",
            Action::Bottom => "bottom",
            Action::Left => "left",
            Action::Right => "right",
            Action::Play => "play",
            Action::TogglePause => "toggle-pause",
            Action::Next => "next",
            Action::Prev => "prev",
            Action::SeekBack => "seek-back",
            Action::SeekForward => "seek-forward",
            Action::CycleSort => "cycle-sort",
            Action::ToggleShuffle => "toggle-shuffle",
            Action::CycleRepeat => "cycle-repeat",
            Action::ToggleVisualizer => "toggle-visualizer",
            Action::ToggleLyrics => "toggle-lyrics",
            Action::ToggleLock => "toggle-lock",
            Action::Search => "search",
            Action::Index => "index",
            Action::ForceIndex => "force-index",
            Action::Refresh => "refresh",
            Action::Help => "help",
            Action::Palette => "palette",
            Action::SetAppleToken => "set-apple-token",
            Action::Theme => "theme",
            Action::ToggleSidebar => "toggle-sidebar",
            Action::ToggleLibrary => "toggle-library",
            Action::ToggleNowPlaying => "toggle-now-playing",
            Action::ContextMenu => "context-menu",
            Action::Mark => "mark",
            Action::RangeMarkUp => "range-mark-up",
            Action::RangeMarkDown => "range-mark-down",
            Action::CopyTracks => "copy-tracks",
            Action::ClearMarks => "clear-marks",
            Action::AddToPlaylist => "add-to-playlist",
            Action::PasteCopy => "paste-copied",
            Action::JumpToLetter => "jump-to-letter",
            Action::Tab => "tab",
            Action::ToggleFavorite => "toggle-favorite",
        }
    }

    pub const fn describe(&self) -> &'static str {
        match self {
            Action::Quit => "quit aurora",
            Action::VolumeUp => "increase volume",
            Action::VolumeDown => "decrease volume",
            Action::ToggleMute => "toggle mute",
            Action::AddToQueue => "add selected song to queue",
            Action::PlayNext => "play selected song next",
            Action::QueueRemove => "remove selected queue row",
            Action::ClearQueue => "remove the whole queue (asks first)",
            Action::QueueMoveUp => "move selected queue row up",
            Action::QueueMoveDown => "move selected queue row down",
            Action::SaveQueue => "save queue as playlist",
            Action::MoveUp => "move selection up",
            Action::MoveDown => "move selection down",
            Action::PageUp => "move selection up a page",
            Action::PageDown => "move selection down a page",
            Action::Top => "jump to first row",
            Action::Bottom => "jump to last row",
            Action::Left => "back / clear search / previous section",
            Action::Right => "next section / drill in",
            Action::Play => "play selected track",
            Action::TogglePause => "pause or resume playback",
            Action::Next => "next track",
            Action::Prev => "previous track",
            Action::SeekBack => "seek back 10 seconds",
            Action::SeekForward => "seek forward 10 seconds",
            Action::CycleSort => "cycle sort order",
            Action::ToggleShuffle => "toggle shuffle",
            Action::CycleRepeat => "cycle repeat mode",
            Action::ToggleVisualizer => "toggle visualizer",
            Action::ToggleLyrics => "lyrics: off → mini → full",
            Action::ToggleLock => "lock / unlock the UI",
            Action::Search => "toggle search",
            Action::Index => "incremental re-index",
            Action::ForceIndex => "full re-index",
            Action::Refresh => "refresh library",
            Action::Help => "open help screen",
            Action::Palette => "open command palette",
            Action::SetAppleToken => "set apple lyrics token",
            Action::Theme => "open the theme picker (btop* presets are Aurora btop-style themes)",
            Action::ToggleSidebar => "collapse / expand the sidebar",
            Action::ToggleLibrary => "collapse / expand the library",
            Action::ToggleNowPlaying => "collapse / expand now playing",
            Action::ContextMenu => "song menu (go to, queue, playlists, info)",
            Action::Mark => "toggle selection mode (first press selects the cursor track; arrows extend the range; press again to finish)",
            Action::RangeMarkUp => "select the current track and move up",
            Action::RangeMarkDown => "select the current track and move down",
            Action::CopyTracks => "copy selected tracks (or cursor track)",
            Action::ClearMarks => "clear the selection",
            Action::AddToPlaylist => "add selected tracks (or the cursor track) to a playlist",
            Action::PasteCopy => "add the copied batch to a playlist",
            Action::JumpToLetter => "jump to the first row starting with the letter (modifier+letter)",
            Action::Tab => "expand / collapse the library row, or toggle a source child",
            Action::ToggleFavorite => "toggle favorite on the cursor track",
        }
    }

    pub const fn group(&self) -> &'static str {
        match self {
            Action::Quit | Action::Help | Action::Palette | Action::ToggleLock | Action::SetAppleToken | Action::Theme => "app",
            Action::VolumeUp | Action::VolumeDown | Action::ToggleMute | Action::AddToQueue | Action::PlayNext | Action::QueueRemove | Action::QueueMoveUp | Action::QueueMoveDown | Action::SaveQueue | Action::ClearQueue => "playback",
            Action::MoveUp | Action::MoveDown | Action::PageUp | Action::PageDown | Action::Top | Action::Bottom | Action::Left | Action::Right => "navigation",
            Action::Play | Action::TogglePause | Action::Next | Action::Prev | Action::SeekBack | Action::SeekForward | Action::ToggleShuffle | Action::CycleRepeat | Action::ToggleVisualizer | Action::ToggleLyrics => "playback",
            Action::CycleSort | Action::Search | Action::Index | Action::ForceIndex | Action::Refresh | Action::ContextMenu | Action::Mark | Action::RangeMarkUp | Action::RangeMarkDown | Action::CopyTracks | Action::ClearMarks | Action::AddToPlaylist | Action::PasteCopy | Action::JumpToLetter | Action::Tab | Action::ToggleFavorite => "library",
            Action::ToggleSidebar | Action::ToggleLibrary | Action::ToggleNowPlaying => "view",
        }
    }
}

pub type Keymap = std::collections::HashMap<KeyCombo, Action>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub code: crossterm::event::KeyCode,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Build a `KeyCombo` from a raw event. `alt` maps to Option/Alt on
/// macOS (terminals deliver Option as `KeyModifiers::ALT`).
pub fn combo_from_event(code: crossterm::event::KeyCode, modifiers: crossterm::event::KeyModifiers) -> KeyCombo {
    let ctrl = modifiers.contains(crossterm::event::KeyModifiers::CONTROL);
    let alt = modifiers.contains(crossterm::event::KeyModifiers::ALT);
    let shift = match code {
        // With ctrl/alt both unset, derive shift from the reported char:
        // crossterm drops SHIFT once the shifted char is reported, and
        // `?`/`/`-style symbols carry no shift in parse_key. Named keys keep
        // the event's shift; ctrl/alt chords keep the event's shift too.
        crossterm::event::KeyCode::Char(c) if !ctrl && !alt => c.is_ascii_uppercase(),
        _ => modifiers.contains(crossterm::event::KeyModifiers::SHIFT),
    };
    KeyCombo { code, ctrl, shift, alt }
}

/// Effective modifier (and any extras) for the jump-to-letter feature.
/// `alt` maps to the macOS Option key (terminals deliver Option as
/// `KeyModifiers::ALT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JumpModifier {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Default for JumpModifier {
    fn default() -> Self { Self { ctrl: false, shift: false, alt: true } }
}

impl JumpModifier {
    /// Exact match against an event's modifier set (any other keys pressed
    /// with the letter are not part of this spec).
    pub fn matches(&self, m: crossterm::event::KeyModifiers) -> bool {
        self.ctrl == m.contains(crossterm::event::KeyModifiers::CONTROL)
            && self.shift == m.contains(crossterm::event::KeyModifiers::SHIFT)
            && self.alt == m.contains(crossterm::event::KeyModifiers::ALT)
    }

    /// "alt", "ctrl+alt", "meta", "option", "shift+ctrl", ...
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl { parts.push("ctrl"); }
        if self.shift { parts.push("shift"); }
        if self.alt { parts.push("alt"); }
        if parts.is_empty() { "none".to_string() } else { parts.join("+") }
    }
}

/// Parse a modifier-only jump spec (`"alt"`, `"ctrl+shift"`, `"meta"`, ...).
/// `meta`/`option` are accepted aliases of `alt`. Returns `None` when the
/// spec has content beyond modifiers or names no modifier at all.
pub fn parse_jump_modifier(spec: &str) -> Option<JumpModifier> {
    let mut text = spec.trim().to_lowercase();
    if text.is_empty() { return None; }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    loop {
        let before = text.clone();
        for (prefix, flip) in [
            ("ctrl+", "ctrl"),
            ("alt+", "alt"),
            ("meta+", "alt"),
            ("option+", "alt"),
            ("shift+", "shift"),
        ] {
            if text.starts_with(prefix) {
                text = text[prefix.len()..].trim().to_string();
                match flip {
                    "ctrl" => ctrl = true,
                    "shift" => shift = true,
                    _ => alt = true,
                }
                break;
            }
        }
        if text == before {
            match text.as_str() {
                "ctrl" => ctrl = true,
                "alt" | "meta" | "option" => alt = true,
                "shift" => shift = true,
                _ => return None,
            }
            break;
        }
    }
    if !ctrl && !alt && !shift { return None; }
    Some(JumpModifier { ctrl, alt, shift })
}

/// Parse a key spec like `"j"`, `"ctrl+l"`, `"shift+up"`, `"alt+enter"`,
/// `"f1"` or `"alt+f5"`. Modifier prefixes (`ctrl`, `alt`, `shift`;
/// `meta`/`option` are accepted aliases of `alt`) may appear in any order.
/// Uppercase letters carry shift (crossterm reports shift+letter as an
/// uppercase char). The macOS Option key is spelled `alt` or `meta`
/// (terminals report Option as `KeyModifiers::ALT`).
pub fn parse_key(s: &str) -> Option<KeyCombo> {
    let mut text = s.trim();
    if text.is_empty() { return None; }
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    loop {
        let before = text;
        for (prefix, flip) in [
            ("ctrl+", "ctrl"),
            ("alt+", "alt"),
            ("meta+", "alt"),
            ("option+", "alt"),
            ("shift+", "shift"),
        ] {
            if before.len() >= prefix.len() && before[..prefix.len()].eq_ignore_ascii_case(prefix) {
                text = before[prefix.len()..].trim();
                match flip {
                    "ctrl" => ctrl = true,
                    "alt" => alt = true,
                    "shift" => shift = true,
                    _ => {}
                }
                break;
            }
        }
        if text == before { break; }
    }
    let base = text.to_lowercase();
    let code = match base.as_str() {
        "space" => Some(crossterm::event::KeyCode::Char(' ')),
        "enter" | "return" => Some(crossterm::event::KeyCode::Enter),
        "esc" | "escape" => Some(crossterm::event::KeyCode::Esc),
        "tab" => Some(crossterm::event::KeyCode::Tab),
        "backspace" => Some(crossterm::event::KeyCode::Backspace),
        "up" => Some(crossterm::event::KeyCode::Up),
        "down" => Some(crossterm::event::KeyCode::Down),
        "left" => Some(crossterm::event::KeyCode::Left),
        "right" => Some(crossterm::event::KeyCode::Right),
        "pageup" => Some(crossterm::event::KeyCode::PageUp),
        "pagedown" => Some(crossterm::event::KeyCode::PageDown),
        "home" => Some(crossterm::event::KeyCode::Home),
        "end" => Some(crossterm::event::KeyCode::End),
        "insert" => Some(crossterm::event::KeyCode::Insert),
        "delete" => Some(crossterm::event::KeyCode::Delete),
        _ => {
            // Function keys: f1 .. f12.
            if let Some(rest) = base.strip_prefix('f') {
                if let Ok(n) = rest.parse::<u8>() {
                    if (1..=12).contains(&n) {
                        return Some(KeyCombo { code: crossterm::event::KeyCode::F(n), ctrl, alt, shift });
                    }
                }
            }
            None
        }
    };
    if let Some(code) = code {
        return Some(KeyCombo { code, ctrl, alt, shift });
    }
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() { return None; }
    // Uppercase letters carry shift (crossterm reports shift+letter as an
    // uppercase char).
    Some(KeyCombo {
        code: crossterm::event::KeyCode::Char(c),
        ctrl,
        alt,
        shift: shift || c.is_ascii_uppercase(),
    })
}

/// Return the sorted list of label strings for the given action (by label length, then label).
/// Callers that show one key should take the first element.
pub fn key_labels(keymap: &Keymap, action: Action) -> Vec<String> {
    let mut v: Vec<String> = keymap.iter()
        .filter(|(_, v)| **v == action)
        .map(|(c, _)| key_label(c))
        .collect();
    v.sort_by(|a, b| (a.len(), a).cmp(&(b.len(), b)));
    v
}

pub fn key_label(k: &KeyCombo) -> String {
    let base = match k.code {
        crossterm::event::KeyCode::Char(' ') => "space".to_string(),
        crossterm::event::KeyCode::Char(c) => c.to_string(),
        crossterm::event::KeyCode::Enter => "enter".to_string(),
        crossterm::event::KeyCode::Esc => "esc".to_string(),
        crossterm::event::KeyCode::Tab => "tab".to_string(),
        crossterm::event::KeyCode::Backspace => "backspace".to_string(),
        crossterm::event::KeyCode::Up => "up".to_string(),
        crossterm::event::KeyCode::Down => "down".to_string(),
        crossterm::event::KeyCode::Left => "left".to_string(),
        crossterm::event::KeyCode::Right => "right".to_string(),
        crossterm::event::KeyCode::PageUp => "pageup".to_string(),
        crossterm::event::KeyCode::PageDown => "pagedown".to_string(),
        crossterm::event::KeyCode::Home => "home".to_string(),
        crossterm::event::KeyCode::End => "end".to_string(),
        crossterm::event::KeyCode::Insert => "insert".to_string(),
        crossterm::event::KeyCode::Delete => "delete".to_string(),
        crossterm::event::KeyCode::F(n) => format!("f{n}"),
        _ => "?".to_string(),
    };
    // Uppercase letters already carry shift semantics in the base itself.
    let bare_upper = matches!(k.code, crossterm::event::KeyCode::Char(c) if c.is_ascii_uppercase());
    let mut parts: Vec<&str> = Vec::new();
    if k.alt { parts.push("alt"); }
    if k.ctrl { parts.push("ctrl"); }
    if k.shift && !bare_upper { parts.push("shift"); }
    if parts.is_empty() { return base; }
    let mut out = parts.join("+");
    out.push_str(&format!("+{}", if bare_upper { base } else { base.to_lowercase() }));
    out
}

/// Resolve an action by name, accepting common spellings: exact names
/// (case-insensitive, hyphens/underscores/spaces ignored) plus short
/// aliases ("up" → "move-up", "pause" → "toggle-pause", …).
pub fn action_by_name(name: &str) -> Option<Action> {
    let key = name.trim().to_lowercase().replace(['-', '_', ' '], "");
    if key.is_empty() { return None; }
    for a in ALL {
        if a.name().replace(['-', '_', ' '], "") == key {
            return Some(*a);
        }
    }
    match key.as_str() {
        "up" => Some(Action::MoveUp),
        "down" => Some(Action::MoveDown),
        "pause" => Some(Action::TogglePause),
        "mute" => Some(Action::ToggleMute),
        "copy" => Some(Action::CopyTracks),
        "context" => Some(Action::ContextMenu),
        "playnext" => Some(Action::PlayNext),
        "queue" => Some(Action::AddToQueue),
        "jump" => Some(Action::JumpToLetter),
        _ => None,
    }
}

pub fn default_keymap() -> Keymap {
    let mut m = Keymap::new();
    let mut put = |keys: &[&str], action: Action| {
        for k in keys {
            if let Some(combo) = parse_key(k) {
                m.insert(combo, action);
            }
        }
    };
    put(&["q"], Action::Quit);
    put(&["j", "down"], Action::MoveDown);
    put(&["k", "up"], Action::MoveUp);
    put(&["h", "left"], Action::Left);
    put(&["l", "right"], Action::Right);
    put(&["enter"], Action::Play);
    put(&["space"], Action::TogglePause);
    put(&["n"], Action::Next);
    put(&["N", "b"], Action::Prev);
    put(&["["], Action::SeekBack);
    put(&["]"], Action::SeekForward);
    put(&["s"], Action::CycleSort);
    put(&["S"], Action::ToggleShuffle);
    put(&["R"], Action::CycleRepeat);
    put(&["a"], Action::AddToQueue);
    put(&["A"], Action::PlayNext);
    put(&["x"], Action::QueueRemove);
    put(&["K"], Action::QueueMoveUp);
    put(&["J"], Action::QueueMoveDown);
    put(&["w"], Action::SaveQueue);
    put(&["=", "+"], Action::VolumeUp);
    put(&["-"], Action::VolumeDown);
    put(&["m"], Action::ToggleMute);
    put(&["v"], Action::ToggleVisualizer);
    put(&["y"], Action::ToggleLyrics);
    put(&["ctrl+l"], Action::ToggleLock);
    put(&["/"], Action::Search);
    put(&["i"], Action::Index);
    put(&["I"], Action::ForceIndex);
    put(&["r"], Action::Refresh);
    put(&["pageup"], Action::PageUp);
    put(&["pagedown"], Action::PageDown);
    put(&["home", "g"], Action::Top);
    put(&["end", "G"], Action::Bottom);
    put(&["tab"], Action::Tab);
    put(&["?"], Action::Help);
    put(&[":"], Action::Palette);
    put(&["1"], Action::ToggleSidebar);
    put(&["2"], Action::ToggleLibrary);
    put(&["3"], Action::ToggleNowPlaying);
    put(&["o"], Action::ContextMenu);
    put(&["t"], Action::Mark);
    put(&["shift+up"], Action::RangeMarkUp);
    put(&["shift+down"], Action::RangeMarkDown);
    put(&["Y"], Action::CopyTracks);
    put(&["C"], Action::ClearMarks);
    put(&["p"], Action::AddToPlaylist);
    put(&["f"], Action::ToggleFavorite);
    put(&["P"], Action::PasteCopy);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label_of(spec: &str) -> String {
        key_label(&parse_key(spec).unwrap())
    }

    #[test]
    fn parse_key_modifier_prefixes_in_any_order() {
        for spec in ["ctrl+alt+f1", "alt+ctrl+f1", "shift+ctrl+f1"] {
            let k = parse_key(spec).expect(spec);
            assert!(k.ctrl, "{spec}");
            assert_eq!(k.code, crossterm::event::KeyCode::F(1));
        }
        assert!(parse_key("alt+f12").unwrap().alt);
        assert!(parse_key("meta+enter").unwrap().alt);
        assert!(parse_key("option+up").unwrap().alt);
        let k = parse_key("ctrl+shift+up").unwrap();
        assert!(k.ctrl && k.shift);
    }

    #[test]
    fn parse_key_supports_shifted_and_named_bases() {
        assert!(parse_key("shift+enter").unwrap().shift);
        let k = parse_key("f1").unwrap();
        assert_eq!(k.code, crossterm::event::KeyCode::F(1));
        let k = parse_key("f12").unwrap();
        assert_eq!(k.code, crossterm::event::KeyCode::F(12));
        assert_eq!(label_of("f1"), "f1");
        assert_eq!(label_of("shift+enter"), "shift+enter");
        assert_eq!(label_of("alt+enter"), "alt+enter");
        assert_eq!(label_of("alt+f5"), "alt+f5");
        assert_eq!(label_of("shift+up"), "shift+up");
        assert_eq!(label_of("alt+up"), "alt+up");
        assert_eq!(label_of("ctrl+l"), "ctrl+l");
        assert_eq!(label_of("space"), "space");
        assert_eq!(label_of("esc"), "esc");
        // Unparseable / empty specs return None rather than panic.
        assert!(parse_key("").is_none());
        assert!(parse_key("f13").is_none());
        assert!(parse_key("shift+whizzle").is_none());
    }

    #[test]
    fn combo_from_event_normalizes_char_shift_like_parse_key() {
        use crossterm::event::{KeyCode, KeyModifiers};
        let km = default_keymap();
        // Char('A') with and without SHIFT both resolve to the default `A` binding.
        let no_shift = combo_from_event(KeyCode::Char('A'), KeyModifiers::NONE);
        let with_shift = combo_from_event(KeyCode::Char('A'), KeyModifiers::SHIFT);
        assert_eq!(no_shift, parse_key("A").unwrap());
        assert_eq!(with_shift, parse_key("A").unwrap());
        assert!(km.get(&no_shift) == km.get(&parse_key("A").unwrap()));
        assert_eq!(km[&no_shift], Action::PlayNext);
        assert_eq!(km[&with_shift], Action::PlayNext);
        // Char('?') with SHIFT resolves to the default `?` binding.
        let q_shift = combo_from_event(KeyCode::Char('?'), KeyModifiers::SHIFT);
        assert_eq!(q_shift, parse_key("?").unwrap());
        assert_eq!(km[&q_shift], Action::Help);
        // Named keys keep the event's shift.
        let up = combo_from_event(KeyCode::Up, KeyModifiers::SHIFT);
        assert!(up.shift);
        // Ctrl chords keep the event's shift.
        let chord = combo_from_event(KeyCode::Char('A'), KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        assert!(chord.ctrl && chord.shift);
    }

    #[test]
    fn uppercase_letters_carry_shift() {
        assert!(parse_key("A").unwrap().shift);
        assert!(!parse_key("a").unwrap().shift);
        assert_eq!(label_of("A"), "A");
    }

    #[test]
    fn action_by_name_accepts_aliases_and_spellings() {
        assert_eq!(action_by_name("move-up"), Some(Action::MoveUp));
        assert_eq!(action_by_name("move-down"), Some(Action::MoveDown));
        assert_eq!(action_by_name("up"), Some(Action::MoveUp));
        assert_eq!(action_by_name("down"), Some(Action::MoveDown));
        assert_eq!(action_by_name("pause"), Some(Action::TogglePause));
        assert_eq!(action_by_name("toggle-pause"), Some(Action::TogglePause));
        assert_eq!(action_by_name("toggle_pause"), Some(Action::TogglePause));
        assert_eq!(action_by_name("context-menu"), Some(Action::ContextMenu));
        assert_eq!(action_by_name("context"), Some(Action::ContextMenu));
        assert_eq!(action_by_name("play-next"), Some(Action::PlayNext));
        assert_eq!(action_by_name("playnext"), Some(Action::PlayNext));
        assert_eq!(action_by_name("next"), Some(Action::Next));
        assert_eq!(action_by_name("prev"), Some(Action::Prev));
        assert_eq!(action_by_name("toggle-lock"), Some(Action::ToggleLock));
        assert_eq!(action_by_name("bogus"), None);
        assert_eq!(action_by_name(""), None);
    }

    #[test]
    fn default_keymap_has_no_duplicate_combos() {
        let km = default_keymap();
        let mut seen: std::collections::HashSet<KeyCombo> = Default::default();
        for c in km.keys() {
            assert!(seen.insert(*c), "duplicate combo in default_keymap: {:?}", c);
        }
        assert!(!km.contains_key(&parse_key("shift+enter").unwrap()), "shift+enter is not a library action");
        assert!(km.contains_key(&parse_key("ctrl+l").unwrap()));
    }
}
