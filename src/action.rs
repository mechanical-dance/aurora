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
    /// Mark the song under the cursor (tap toggles, hold + arrows = range).
    Mark,
    /// Fallback stepwise range marking: mark current song, move up.
    RangeMarkUp,
    /// Fallback stepwise range marking: mark current song, move down.
    RangeMarkDown,
    /// Yank marks (or the cursor track) into the copy buffer.
    CopyTracks,
    /// Remove all marks.
    ClearMarks,
    /// Open the destination picker for marked tracks (or the cursor track).
    AddToPlaylist,
    /// Open the destination picker for the copied batch.
    PasteCopy,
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
];

impl Action {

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
            Action::Mark => "mark / hold to mark a range",
            Action::RangeMarkUp => "mark current song and move up",
            Action::RangeMarkDown => "mark current song and move down",
            Action::CopyTracks => "copy marked tracks (or cursor track)",
            Action::ClearMarks => "clear all marks",
            Action::AddToPlaylist => "add marked tracks (or cursor track) to a playlist",
            Action::PasteCopy => "add the copied batch to a playlist",
        }
    }

    pub const fn group(&self) -> &'static str {
        match self {
            Action::Quit | Action::Help | Action::Palette | Action::ToggleLock | Action::SetAppleToken | Action::Theme => "app",
            Action::VolumeUp | Action::VolumeDown | Action::ToggleMute | Action::AddToQueue | Action::PlayNext | Action::QueueRemove | Action::QueueMoveUp | Action::QueueMoveDown | Action::SaveQueue | Action::ClearQueue => "playback",
            Action::MoveUp | Action::MoveDown | Action::PageUp | Action::PageDown | Action::Top | Action::Bottom | Action::Left | Action::Right => "navigation",
            Action::Play | Action::TogglePause | Action::Next | Action::Prev | Action::SeekBack | Action::SeekForward | Action::ToggleShuffle | Action::CycleRepeat | Action::ToggleVisualizer | Action::ToggleLyrics => "playback",
            Action::CycleSort | Action::Search | Action::Index | Action::ForceIndex | Action::Refresh | Action::ContextMenu | Action::Mark | Action::RangeMarkUp | Action::RangeMarkDown | Action::CopyTracks | Action::ClearMarks | Action::AddToPlaylist | Action::PasteCopy => "library",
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
}

pub fn parse_key(s: &str) -> Option<KeyCombo> {
    let s = s.trim();
    if s.is_empty() { return None; }
    if let Some(rest) = s.strip_prefix("ctrl+") {
        let mut chars = rest.chars();
        let c = chars.next()?;
        if c.is_ascii() && chars.next().is_none() {
            return Some(KeyCombo { code: crossterm::event::KeyCode::Char(c), ctrl: true, shift: false });
        }
        return None;
    }
    let (shift, rest) = match s.strip_prefix("shift+") {
        Some(rest) => (true, rest.trim()),
        None => (false, s),
    };
    match rest {
        "space" => Some(KeyCombo { code: crossterm::event::KeyCode::Char(' '), ctrl: false, shift }),
        "enter" | "return" => Some(KeyCombo { code: crossterm::event::KeyCode::Enter, ctrl: false, shift }),
        "esc" | "escape" => Some(KeyCombo { code: crossterm::event::KeyCode::Esc, ctrl: false, shift }),
        "tab" => Some(KeyCombo { code: crossterm::event::KeyCode::Tab, ctrl: false, shift }),
        "backspace" => Some(KeyCombo { code: crossterm::event::KeyCode::Backspace, ctrl: false, shift }),
        "up" => Some(KeyCombo { code: crossterm::event::KeyCode::Up, ctrl: false, shift }),
        "down" => Some(KeyCombo { code: crossterm::event::KeyCode::Down, ctrl: false, shift }),
        "left" => Some(KeyCombo { code: crossterm::event::KeyCode::Left, ctrl: false, shift }),
        "right" => Some(KeyCombo { code: crossterm::event::KeyCode::Right, ctrl: false, shift }),
        "pageup" => Some(KeyCombo { code: crossterm::event::KeyCode::PageUp, ctrl: false, shift }),
        "pagedown" => Some(KeyCombo { code: crossterm::event::KeyCode::PageDown, ctrl: false, shift }),
        "home" => Some(KeyCombo { code: crossterm::event::KeyCode::Home, ctrl: false, shift }),
        "end" => Some(KeyCombo { code: crossterm::event::KeyCode::End, ctrl: false, shift }),
        _ => {
            let mut chars = rest.chars();
            let c = chars.next()?;
            if chars.next().is_none() {
                // Crossterm reports shift+letter as an uppercase char, so an
                // uppercase letter means the combo carries shift.
                Some(KeyCombo { code: crossterm::event::KeyCode::Char(c), ctrl: false, shift: shift || c.is_ascii_uppercase() })
            } else {
                None
            }
        }
    }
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
        _ => "?".to_string(),
    };
    if k.ctrl {
        return format!("ctrl+{}", base.to_lowercase());
    }
    if k.shift && !matches!(k.code, crossterm::event::KeyCode::Char(c) if c.is_ascii_uppercase()) {
        return format!("shift+{}", base.to_lowercase());
    }
    base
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
    put(&["P"], Action::PasteCopy);
    m
}
