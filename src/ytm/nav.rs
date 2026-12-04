//! Navigation paths — port of ytmusicapi/navigation.py (release 1.12.4).
//!
//! `nav()` walks a JSON tree by a sequence of string keys and integer
//! indices. Every parser in this crate walks these constants.

use serde_json::Value;

/// One path segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P {
    K(&'static str),
    I(usize),
}

impl From<&'static str> for P {
    fn from(s: &'static str) -> Self { P::K(s) }
}

impl From<usize> for P {
    fn from(i: usize) -> Self { P::I(i) }
}

/// Access a nested object in `root` by the item sequence. Returns `None` if
/// any step is absent (malformed responses are skipped and logged by callers).
pub fn nav<'a>(root: &'a Value, items: &[P], none_if_absent: bool) -> Option<&'a Value> {
    let _ = none_if_absent;
    let mut node = root;
    for k in items {
        node = match k {
            P::K(key) => node.get(key)?,
            P::I(i) => node.get(*i)?,
        };
    }
    Some(node)
}

// --- commonly used navigation paths (constants from navigation.py) ---

pub const CONTENT: [P; 2] = [P::K("contents"), P::I(0)];
pub const RUN_TEXT: [P; 3] = [P::K("runs"), P::I(0), P::K("text")];
pub const TAB_CONTENT: [P; 4] = [P::K("tabs"), P::I(0), P::K("tabRenderer"), P::K("content")];
pub const TAB_1_CONTENT: [P; 4] = [P::K("tabs"), P::I(1), P::K("tabRenderer"), P::K("content")];
pub const TAB_2_CONTENT: [P; 4] = [P::K("tabs"), P::I(2), P::K("tabRenderer"), P::K("content")];
pub const TWO_COLUMN_RENDERER: [P; 2] = [P::K("contents"), P::K("twoColumnBrowseResultsRenderer")];
pub const SINGLE_COLUMN: [P; 2] = [P::K("contents"), P::K("singleColumnBrowseResultsRenderer")];
pub const SINGLE_COLUMN_TAB: [P; 6] = [
    P::K("contents"), P::K("singleColumnBrowseResultsRenderer"), P::K("tabs"), P::I(0),
    P::K("tabRenderer"), P::K("content"),
];
pub const SECTION: [P; 1] = [P::K("sectionListRenderer")];
pub const SECTION_LIST: [P; 2] = [P::K("sectionListRenderer"), P::K("contents")];
pub const SECTION_LIST_ITEM: [P; 3] = [P::K("sectionListRenderer"), P::K("contents"), P::I(0)];
pub const RESPONSIVE_HEADER: [P; 1] = [P::K("musicResponsiveHeaderRenderer")];
pub const ITEM_SECTION: [P; 3] = [P::K("itemSectionRenderer"), P::K("contents"), P::I(0)];
pub const MUSIC_SHELF: [P; 1] = [P::K("musicShelfRenderer")];
pub const GRID: [P; 1] = [P::K("gridRenderer")];
pub const GRID_ITEMS: [P; 2] = [P::K("gridRenderer"), P::K("items")];
pub const MENU: [P; 2] = [P::K("menu"), P::K("menuRenderer")];
pub const MENU_ITEMS: [P; 3] = [P::K("menu"), P::K("menuRenderer"), P::K("items")];
pub const MENU_LIKE_STATUS: [P; 6] = [
    P::K("menu"), P::K("menuRenderer"), P::K("topLevelButtons"), P::I(0),
    P::K("likeButtonRenderer"), P::K("likeStatus"),
];
pub const MENU_SERVICE: [P; 2] = [P::K("menuServiceItemRenderer"), P::K("serviceEndpoint")];
pub const OVERLAY_RENDERER: [P; 3] = [
    P::K("musicItemThumbnailOverlayRenderer"), P::K("content"), P::K("musicPlayButtonRenderer"),
];
pub const PLAY_BUTTON: [P; 4] = [
    P::K("overlay"), P::K("musicItemThumbnailOverlayRenderer"), P::K("content"),
    P::K("musicPlayButtonRenderer"),
];
pub const NAVIGATION_BROWSE: [P; 2] = [P::K("navigationEndpoint"), P::K("browseEndpoint")];
pub const NAVIGATION_BROWSE_ID: [P; 3] = [P::K("navigationEndpoint"), P::K("browseEndpoint"), P::K("browseId")];
pub const PAGE_TYPE: [P; 3] = [
    P::K("browseEndpointContextSupportedConfigs"), P::K("browseEndpointContextMusicConfig"), P::K("pageType"),
];
pub const WATCH_VIDEO_ID: [P; 2] = [P::K("watchEndpoint"), P::K("videoId")];
pub const PLAYLIST_ID: [P; 1] = [P::K("playlistId")];
pub const WATCH_PLAYLIST_ID: [P; 2] = [P::K("watchEndpoint"), P::K("playlistId")];
pub const NAVIGATION_VIDEO_ID: [P; 3] = [P::K("navigationEndpoint"), P::K("watchEndpoint"), P::K("videoId")];
pub const QUEUE_VIDEO_ID: [P; 3] = [P::K("queueAddEndpoint"), P::K("queueTarget"), P::K("videoId")];
pub const NAVIGATION_PLAYLIST_ID: [P; 3] = [P::K("navigationEndpoint"), P::K("watchEndpoint"), P::K("playlistId")];
pub const WATCH_PID: [P; 2] = [P::K("watchPlaylistEndpoint"), P::K("playlistId")];
pub const NAVIGATION_WATCH_PLAYLIST_ID: [P; 3] = [P::K("navigationEndpoint"), P::K("watchPlaylistEndpoint"), P::K("playlistId")];
pub const NAVIGATION_VIDEO_TYPE: [P; 4] = [
    P::K("watchEndpoint"), P::K("watchEndpointMusicSupportedConfigs"), P::K("watchEndpointMusicConfig"), P::K("musicVideoType"),
];
pub const ICON_TYPE: [P; 2] = [P::K("icon"), P::K("iconType")];
pub const TOGGLED_BUTTON: [P; 2] = [P::K("toggleButtonRenderer"), P::K("isToggled")];
pub const TITLE: [P; 3] = [P::K("title"), P::K("runs"), P::I(0)];
pub const TITLE_TEXT: [P; 4] = [P::K("title"), P::K("runs"), P::I(0), P::K("text")];
pub const TEXT_RUNS: [P; 2] = [P::K("text"), P::K("runs")];
pub const TEXT_RUN: [P; 3] = [P::K("text"), P::K("runs"), P::I(0)];
pub const TEXT_RUN_TEXT: [P; 4] = [P::K("text"), P::K("runs"), P::I(0), P::K("text")];
pub const SUBTITLE: [P; 4] = [P::K("subtitle"), P::K("runs"), P::I(0), P::K("text")];
pub const SUBTITLE_RUNS: [P; 2] = [P::K("subtitle"), P::K("runs")];
pub const SUBTITLE_RUN: [P; 3] = [P::K("subtitle"), P::K("runs"), P::I(0)];
pub const SUBTITLE2: [P; 4] = [P::K("subtitle"), P::K("runs"), P::I(2), P::K("text")];
pub const SUBTITLE3: [P; 4] = [P::K("subtitle"), P::K("runs"), P::I(4), P::K("text")];
pub const THUMBNAIL: [P; 2] = [P::K("thumbnail"), P::K("thumbnails")];
pub const THUMBNAILS: [P; 4] = [P::K("thumbnail"), P::K("musicThumbnailRenderer"), P::K("thumbnail"), P::K("thumbnails")];
pub const THUMBNAIL_RENDERER: [P; 4] = [P::K("thumbnailRenderer"), P::K("musicThumbnailRenderer"), P::K("thumbnail"), P::K("thumbnails")];
pub const THUMBNAIL_OVERLAY_NAVIGATION: [P; 5] = [
    P::K("thumbnailOverlay"), P::K("musicItemThumbnailOverlayRenderer"), P::K("content"),
    P::K("musicPlayButtonRenderer"), P::K("playNavigationEndpoint"),
];
pub const THUMBNAIL_OVERLAY: [P; 7] = [
    P::K("thumbnailOverlay"), P::K("musicItemThumbnailOverlayRenderer"), P::K("content"),
    P::K("musicPlayButtonRenderer"), P::K("playNavigationEndpoint"), P::K("watchPlaylistEndpoint"), P::K("playlistId"),
];
pub const THUMBNAIL_CROPPED: [P; 4] = [P::K("thumbnail"), P::K("croppedSquareThumbnailRenderer"), P::K("thumbnail"), P::K("thumbnails")];
pub const FEEDBACK_TOKEN: [P; 2] = [P::K("feedbackEndpoint"), P::K("feedbackToken")];
pub const BADGE_PATH: [P; 5] = [P::I(0), P::K("musicInlineBadgeRenderer"), P::K("accessibilityData"), P::K("accessibilityData"), P::K("label")];
pub const BADGE_LABEL: [P; 6] = [P::K("badges"), P::I(0), P::K("musicInlineBadgeRenderer"), P::K("accessibilityData"), P::K("accessibilityData"), P::K("label")];
pub const SUBTITLE_BADGE_LABEL: [P; 6] = [P::K("subtitleBadges"), P::I(0), P::K("musicInlineBadgeRenderer"), P::K("accessibilityData"), P::K("accessibilityData"), P::K("label")];
pub const CATEGORY_TITLE: [P; 5] = [P::K("musicNavigationButtonRenderer"), P::K("buttonText"), P::K("runs"), P::I(0), P::K("text")];
pub const CATEGORY_PARAMS: [P; 4] = [P::K("musicNavigationButtonRenderer"), P::K("clickCommand"), P::K("browseEndpoint"), P::K("params")];
pub const TASTE_PROFILE_ITEMS: [P; 3] = [P::K("contents"), P::K("tastebuilderRenderer"), P::K("contents")];
pub const SECTION_LIST_CONTINUATION: [P; 2] = [P::K("continuationContents"), P::K("sectionListContinuation")];
pub const MENU_PLAYLIST_ID: [P; 8] = [
    P::K("menu"), P::K("menuRenderer"), P::K("items"), P::I(0), P::K("menuNavigationItemRenderer"),
    P::K("navigationEndpoint"), P::K("watchPlaylistEndpoint"), P::K("playlistId"),
];
pub const MULTI_SELECT: [P; 1] = [P::K("musicMultiSelectMenuItemRenderer")];
pub const HEADER: [P; 1] = [P::K("header")];
pub const HEADER_DETAIL: [P; 2] = [P::K("header"), P::K("musicDetailHeaderRenderer")];
pub const HEADER_EDITABLE_DETAIL: [P; 2] = [P::K("header"), P::K("musicEditablePlaylistDetailHeaderRenderer")];
pub const HEADER_SIDE: [P; 2] = [P::K("header"), P::K("musicSideAlignedItemRenderer")];
pub const HEADER_MUSIC_VISUAL: [P; 2] = [P::K("header"), P::K("musicVisualHeaderRenderer")];
pub const DESCRIPTION: [P; 4] = [P::K("description"), P::K("runs"), P::I(0), P::K("text")];
pub const DESCRIPTION_RUN_LIST: [P; 2] = [P::K("description"), P::K("runs")];
pub const CAROUSEL: [P; 1] = [P::K("musicCarouselShelfRenderer")];
pub const IMMERSIVE_CAROUSEL: [P; 1] = [P::K("musicImmersiveCarouselShelfRenderer")];
pub const CAROUSEL_CONTENTS: [P; 2] = [P::K("musicCarouselShelfRenderer"), P::K("contents")];
pub const CAROUSEL_TITLE: [P; 5] = [P::K("header"), P::K("musicCarouselShelfBasicHeaderRenderer"), P::K("title"), P::K("runs"), P::I(0)];
pub const CAROUSEL_STRAPLINE: [P; 5] = [P::K("header"), P::K("musicCarouselShelfBasicHeaderRenderer"), P::K("strapline"), P::K("runs"), P::I(0)];
pub const CARD_SHELF_TITLE: [P; 6] = [P::K("header"), P::K("musicCardShelfHeaderBasicRenderer"), P::K("title"), P::K("runs"), P::I(0), P::K("text")];
pub const FRAMEWORK_MUTATIONS: [P; 3] = [P::K("frameworkUpdates"), P::K("entityBatchUpdate"), P::K("mutations")];
pub const TIMESTAMPED_LYRICS: [P; 8] = [
    P::K("contents"), P::K("elementRenderer"), P::K("newElement"), P::K("type"),
    P::K("componentType"), P::K("model"), P::K("timedLyricsModel"), P::K("lyricsData"),
];
pub const ENGAGEMENT_BAR: [P; 6] = [
    P::K("engagementBar"), P::K("engagementBarViewModel"), P::K("actions"), P::I(0),
    P::K("votingViewModel"), P::K("initialState"),
];
pub const CREDITS_SECTIONS: [P; 6] = [
    P::K("onResponseReceivedActions"), P::I(0), P::K("openPopupAction"), P::K("popup"),
    P::K("dismissableDialogRenderer"), P::K("sections"),
];

/// Plain string path (no indices) for plain-string constants.
pub const TOGGLE_MENU: &str = "toggleMenuServiceItemRenderer";

// Renderer id constants (from navigation.py).
pub const MMRIR: &str = "musicMultiRowListItemRenderer";
pub const MRLIR: &str = "musicResponsiveListItemRenderer";
pub const MTRIR: &str = "musicTwoRowItemRenderer";
pub const MNIR: &str = "menuNavigationItemRenderer";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nav_walks_nested_paths() {
        let doc = json!({"contents": [{"runs": [{"text": "hello"}]}]});
        let item = nav(&doc, &CONTENT, false).unwrap();
        assert_eq!(item, &doc["contents"][0]);
        assert_eq!(nav(item, &RUN_TEXT, false).unwrap(), &json!("hello"));
    }

    #[test]
    fn nav_absent_returns_none() {
        let doc = json!({"contents": []});
        assert!(nav(&doc, &CONTENT, false).is_none());
        assert!(nav(&doc, &[P::K("nope")], false).is_none());
    }

    #[test]
    fn nav_into_array_by_index() {
        let doc = json!({"a": [{"b": 1}, {"b": 2}]});
        assert_eq!(nav(&doc, &[P::K("a"), P::I(1), P::K("b")], false).unwrap(), &json!(2));
    }
}
