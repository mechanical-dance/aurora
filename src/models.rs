use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    AppleMusic,
    #[default]
    Local,
    YouTubeMusic,
}

impl std::fmt::Display for SourceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceType::AppleMusic => write!(f, "apple_music"),
            SourceType::Local => write!(f, "local"),
            SourceType::YouTubeMusic => write!(f, "youtube_music"),
        }
    }
}

impl SourceType {
    /// Parse the canonical string form.
    pub fn from_str_canonical(s: &str) -> Option<SourceType> {
        match s {
            "apple_music" => Some(SourceType::AppleMusic),
            "local" => Some(SourceType::Local),
            "youtube_music" => Some(SourceType::YouTubeMusic),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MediaItem {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Seconds (i64 for schema simplicity; floats truncated).
    pub duration_secs: i64,
    pub source_type: SourceType,
    pub file_path: Option<PathBuf>,
    pub art_path: Option<PathBuf>,
    /// Music.app track id (Apple Music only). Used to play precisely.
    pub music_id: Option<String>,
    /// Apple Music catalog id (set by the F5 pass; NULL = not tried,
    /// "" = no match). Used by Apple lyrics.
    pub catalog_id: Option<String>,
    /// Disc number (1-based; 0/unset = None).
    pub disc_no: Option<u32>,
    /// Track number (1-based; 0/unset = None).
    pub track_no: Option<u32>,
    /// The album artist tag (Apple Music / local). NULL = not read;
    /// used by the artist-grouping key, falling back to `artist`.
    pub album_artist: Option<String>,
    /// YouTube Music video id (YouTube Music only). Used to play and to
    /// resolve history — the column is never overloaded with music_id or
    /// catalog_id.
    pub yt_video_id: Option<String>,
    /// YouTube Music thumbnail URL (YouTube Music only). NULL = not stored
    /// (e.g. a pre-existing row); downloaded lazily on track start.
    pub thumbnail_url: Option<String>,
    /// YouTube Music history-ping baseUrl, from the song's
    /// `playbackTracking.videostatsPlaybackUrl.baseUrl` (YouTube Music only).
    /// Used for the history ping on track start; skipped when absent.
    pub ytm_playback_url: Option<String>,
    /// Album year (4-digit), when known (local tags / YouTube Music song
    /// parse). Apple Music: unknown (NULL). Used for chronological album
    /// ordering in the library and the year shown on album header rows.
    pub year: Option<i32>,
    /// Canonical song (link group) id this occurrence belongs to. NULL = not
    /// linked (singleton). Display/filter-only for the library view.
    pub link_id: Option<i64>,
    /// Canonical source types of all members of the linked group (in
    /// member order). Empty when unlinked. Display/filter-only.
    pub group_sources: Vec<String>,
}

/// Extract a 4-digit album year from a release-date string. Tolerates both
/// ISO-ish strings ("2023-03-03", "2023-03-03T00:00:00.000Z") and the
/// JXA/NSDate rendering Music.app emits ("Wed Sep 23 1992 08:00:00 GMT-0400
/// (Eastern Daylight Time)"). Returns None when no plausible year is found.
pub fn year_from_release_date_str(s: &str) -> Option<i32> {
    for tok in s.split(|c: char| !c.is_ascii_digit()) {
        if tok.len() == 4 {
            if let Ok(n) = tok.parse::<i32>() {
                if (1900..=2100).contains(&n) {
                    return Some(n);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod year_parser_tests {
    use super::year_from_release_date_str;

    #[test]
    fn parses_iso_date() {
        assert_eq!(year_from_release_date_str("2023-03-03"), Some(2023));
        assert_eq!(year_from_release_date_str("2023-03-03T00:00:00.000Z"), Some(2023));
    }

    #[test]
    fn parses_jxa_date() {
        assert_eq!(
            year_from_release_date_str("Wed Sep 23 1992 08:00:00 GMT-0400 (Eastern Daylight Time)"),
            Some(1992)
        );
    }

    #[test]
    fn rejects_junk() {
        assert_eq!(year_from_release_date_str(""), None);
        assert_eq!(year_from_release_date_str("no year here"), None);
        assert_eq!(year_from_release_date_str("1812"), None);
        assert_eq!(year_from_release_date_str("zzz 2023 zzz"), Some(2023));
    }
}
