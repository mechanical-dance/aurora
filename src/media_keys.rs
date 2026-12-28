//! System media-key tap (F7/F8/F9 and similar) via a CoreGraphics
//! CGEventTap — Aurora takes over the hardware keys itself instead of
//! relying on Music.app (or mpv's keybind path) to win the race.
//!
//! The tap consumes the keys Aurora owns (play/pause, next, previous, and
//! the fast/rewind variants) so Music.app never sees them; every other key
//! passes through untouched. Aurora needs the Accessibility permission to
//! install the tap; if it cannot, `TapMsg::Failed` is sent and Aurora runs
//! with the plain keybind path — the status line says the tap is
//! unavailable.
//!
//! The tap is only installed in the interactive path (main.rs); headless
//! and test entry points never install one.
//!
//! `decode_media_key` is a pure function (no platform calls) so the
//! sys-defined event decoding can be unit-tested on any platform. The
//! platform module below only builds the tap on macOS.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::player::MediaKey;

/// Events sent from the tap thread to the app.
#[derive(Debug)]
pub enum TapMsg {
    /// A media key was pressed (down edge, not auto-repeat).
    Key(MediaKey),
    /// The tap could not be started. Aurora stays up with the plain
    /// keybind path; the reason is shown in the status line.
    Failed(String),
}

// --- sys-defined event decoding -------------------------------------------
//
// A system-defined event (CGEventType 14) with subtype 8 carries a media
// key: `data1 = (keyType << 16) | (state << 8) | repeat`, where 0x0A is the
// down edge and 0x0B is the up edge. The subtype and the private field ids
// below are not exposed by the public CoreGraphics headers (they live in
// the private IOKit ev_keymap.h); they match the values the system uses
// for the keys and are verified by the passthrough + handling logic.

/// CGEventType::SystemDefined.
const TYPE_SYSDEFINED: u32 = 14;
/// kCGEventSubtypeAUXControlButtons (IOKit ev_keymap.h).
const SUBTYPE_AUX_CONTROL_BUTTONS: i64 = 8;
/// Private CGEvent field ids: subtype = 83 (0x53), data1 = 149 (0x95).
const FIELD_SUBTYPE: u32 = 83;
const FIELD_DATA1: u32 = 149;

const STATE_DOWN: i64 = 0x0A;
const STATE_UP: i64 = 0x0B;

// NX key types (ev_keymap.h) — only the media keys Aurora owns. Volume and
// brightness keys are deliberately absent: they keep system behavior.
const KEYTYPE_PLAY: i64 = 16;
const KEYTYPE_NEXT: i64 = 17;
const KEYTYPE_PREVIOUS: i64 = 18;
const KEYTYPE_FAST: i64 = 19;
const KEYTYPE_REWIND: i64 = 20;

/// Decode a sys-defined AUXC_CONTROL_BUTTONS event. Returns
/// `(key, is_down)` for the media keys Aurora owns; `None` for anything
/// else (other subtypes, volume/brightness keys, garbled events) so it
/// passes through to Music.app/mpv.
pub(crate) fn decode_media_key(
    type_: u32,
    subtype: i64,
    data1: i64,
) -> Option<(MediaKey, bool)> {
    if type_ != TYPE_SYSDEFINED {
        return None;
    }
    if subtype != SUBTYPE_AUX_CONTROL_BUTTONS {
        return None;
    }
    let key = (data1 >> 16) & 0xFFFF;
    let state = (data1 >> 8) & 0xFF;
    if state != STATE_DOWN && state != STATE_UP {
        return None;
    }
    let media_key = match key {
        KEYTYPE_PLAY => MediaKey::TogglePause,
        KEYTYPE_NEXT | KEYTYPE_FAST => MediaKey::Next,
        KEYTYPE_PREVIOUS | KEYTYPE_REWIND => MediaKey::Prev,
        _ => return None,
    };
    Some((media_key, state == STATE_DOWN))
}

/// Owns the media-key tap thread. The OS tap is invalidated and the thread
/// joined on drop, so dropping the tap is always the clean shutdown path.
pub struct MediaKeyTap {
    stop: Arc<AtomicBool>,
    /// Raw CFRunLoopRef of the tap thread's loop (0 = not registered yet).
    run_loop: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl MediaKeyTap {
    /// Start the tap thread. The receiver carries `Key` events while the
    /// tap is live; `Failed` (or a disconnect) means it is not.
    pub fn start() -> (MediaKeyTap, Receiver<TapMsg>) {
        #[cfg(not(target_os = "macos"))]
        {
            let (tx, rx) = channel();
            let _ = tx.send(TapMsg::Failed(
                "media keys are only supported on macOS".to_string(),
            ));
            return (
                MediaKeyTap {
                    stop: Arc::new(AtomicBool::new(true)),
                    run_loop: Arc::new(AtomicUsize::new(0)),
                    thread: None,
                },
                rx,
            );
        }
        #[cfg(target_os = "macos")]
        {
            let (tx, rx) = channel();
            let tx = Arc::new(tx);
            let stop = Arc::new(AtomicBool::new(false));
            let run_loop = Arc::new(AtomicUsize::new(0));
            let spawned = std::thread::Builder::new()
                .name("aurora-media-keys".to_string())
                .spawn({
                    let tx = tx.clone();
                    let stop = stop.clone();
                    let run_loop = run_loop.clone();
                    move || platform::run_tap(tx, stop, run_loop)
                });
            let thread = match spawned {
                Ok(t) => Some(t),
                Err(e) => {
                    // The tap thread never started; report the failure
                    // through the (still-live) sender so the app can show it.
                    let _ = tx.send(TapMsg::Failed(format!(
                        "media-key tap thread failed to start: {e}"
                    )));
                    None
                }
            };
            (MediaKeyTap { stop, run_loop, thread }, rx)
        }
    }
}

impl Drop for MediaKeyTap {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(target_os = "macos")]
        {
            // The tap thread may not have published the run loop pointer
            // yet; poll briefly, then join regardless (the stop flag covers
            // the not-yet-started case).
            let mut waited = std::time::Duration::ZERO;
            while self.run_loop.load(Ordering::SeqCst) == 0
                && !self.thread.as_ref().is_some_and(|t| t.is_finished())
                && waited < std::time::Duration::from_millis(2000)
            {
                std::thread::sleep(std::time::Duration::from_millis(1));
                waited += std::time::Duration::from_millis(1);
            }
            let ptr = self.run_loop.load(Ordering::SeqCst);
            if ptr != 0 {
                platform::stop_run_loop(ptr as *mut std::ffi::c_void);
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Ask macOS for Accessibility trust on the main thread — the one-click
/// prompt only appears for the frontmost app, so it must be requested here,
/// not on the tap thread (which may start before the app is frontmost).
/// Returns true if the process is trusted afterwards.
#[cfg(target_os = "macos")]
pub fn ensure_accessibility() -> bool {
    platform::ensure_accessibility()
}

#[cfg(not(target_os = "macos"))]
pub fn ensure_accessibility() -> bool {
    false
}

/// Enable the tap on a dedicated thread, run its run loop until the
/// stop flag is seen or the loop ends, then tear the OS state down.
#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use core_foundation::base::TCFType;
    use core_foundation::mach_port::{CFMachPort, CFMachPortInvalidate, CFMachPortRef};
    use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
    use std::ffi::c_void;

    /// CGEventTapCreate/CGEventTapEnable/CGEventGetIntegerValueField/
    /// CFRunLoopStop are plain C functions from CoreGraphics/CoreFoundation
    /// (not wrapped by the core-foundation crate).
    type EventTapCallback = unsafe extern "C" fn(
        proxy: *const c_void,
        etype: u32,
        event: *mut c_void,
        user_info: *const c_void,
    ) -> *mut c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        /// kCGEventTapLocationHID = 0, kCGEventTapPlacementHeadInsertEventTap = 0,
        /// kCGEventTapOptionDefault = 0 — passing these raw; the type also
        /// accepts session taps via the first argument if needed.
        fn CGRequestListenEventAccess() -> u8;
        fn CGPreflightListenEventAccess() -> u8;
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            eventsOfInterest: u64,
            callback: EventTapCallback,
            userInfo: *const c_void,
        ) -> *mut c_void;
        fn CGEventTapEnable(tap: *mut c_void, enable: u8);
        fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
        fn CFRunLoopStop(runLoop: *mut c_void);
    }

    // kCGEventTapLocationHID = 0, kCGEventTapPlacementHeadInsertEventTap = 0,
    // kCGEventTapOptionDefault = 0.
    const TAP_HID: u32 = 0;
    const TAP_HEAD_INSERT: u32 = 0;
    const TAP_DEFAULT_OPTION: u32 = 0;

    /// kCGEventTapDisabledByTimeout / kCGEventTapDisabledByUserInput are the
    /// reserved event types the system delivers to the callback when the tap
    /// is disabled; the app is expected to re-enable it in the callback.
    const EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

    /// Everything the tap callback needs, shared through the user_info
    /// pointer. Freed by the tap thread when the run loop exits.
    struct TapState {
        tx: Arc<Sender<TapMsg>>,
        /// Raw CFMachPortRef — needed to re-enable a disabled tap.
        port: *mut c_void,
    }

    unsafe extern "C" fn tap_callback(
        _proxy: *const c_void,
        etype: u32,
        event: *mut c_void,
        user_info: *const c_void,
    ) -> *mut c_void {
        let state = &*(user_info as *const TapState);
        // Apple's documented recovery: a disabled tap is re-enabled from
        // the callback. Pass the event through.
        if etype == EVENT_TAP_DISABLED_BY_TIMEOUT
            || etype == EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            CGEventTapEnable(state.port, 1);
            return event;
        }
        let subtype = CGEventGetIntegerValueField(event, FIELD_SUBTYPE);
        let data1 = CGEventGetIntegerValueField(event, FIELD_DATA1);
        match decode_media_key(etype, subtype, data1) {
            Some((key, is_down)) => {
                // Only the down edge, and not auto-repeat, is an action.
                let repeat = data1 & 1 != 0;
                if is_down && !repeat {
                    let _ = state.tx.send(TapMsg::Key(key));
                }
                // Consume the whole event (down and up) so Music.app/mpv
                // never see it.
                std::ptr::null_mut()
            }
            None => event,
        }
    }

    /// Preflight, then request the one-click prompt (only shown for the
    /// frontmost app). Returns true if trusted afterwards.
    pub(super) fn ensure_accessibility() -> bool {
        unsafe {
            if CGPreflightListenEventAccess() != 0 {
                return true;
            }
            CGRequestListenEventAccess();
            CGPreflightListenEventAccess() != 0
        }
    }

    /// Enter the tap run loop. Runs on its own thread.
    pub(super) fn run_tap(
        tx: Arc<Sender<TapMsg>>,
        stop: Arc<AtomicBool>,
        run_loop_ptr: Arc<AtomicUsize>,
    ) {
        let state = Box::into_raw(Box::new(TapState {
            tx,
            port: std::ptr::null_mut(),
        }));

        // 0. Trust was requested on the main thread (the one-click prompt
        // only appears for the frontmost app). Preflight here; if still not
        // trusted, the tap is not created and the app falls back to the
        // plain keybind path.
        unsafe {
            if CGPreflightListenEventAccess() == 0 {
                let st = unsafe { Box::from_raw(state) };
                let _ = st.tx.send(TapMsg::Failed(
                    format!("media-key event tap could not be created — grant aurora {} permission (System Settings → Privacy & Security → {}), then restart", permission_pane_name(), permission_pane_name()),
                ));
                return;
            }
        }

        // 1. Create the tap. The mask covers only sys-defined events (the
        // only event type we decode; defense in depth with the decode-side
        // type check).
        let port = unsafe {
            CGEventTapCreate(
                TAP_HID,
                TAP_HEAD_INSERT,
                TAP_DEFAULT_OPTION,
                1u64 << TYPE_SYSDEFINED,
                tap_callback,
                state as *const c_void,
            )
        };
        if port.is_null() {
            let st = unsafe { Box::from_raw(state) };
            let _ = st.tx.send(TapMsg::Failed(
                format!("media-key event tap could not be created — grant aurora {} permission (System Settings → Privacy & Security → {}), then restart", permission_pane_name(), permission_pane_name()),
            ));
            return;
        }
        unsafe {
            (*state).port = port;
        }

        // 2. Run-loop plumbing. The tap must live on the current thread's
        // run loop or it is never processed.
        // SAFETY: the port came from CGEventTapCreate above, which transfers ownership to us.
        let mach_port = unsafe { CFMachPort::wrap_under_create_rule(port as CFMachPortRef) };
        let source = mach_port.create_runloop_source(0);
        let source = match source {
            Ok(s) => s,
            Err(()) => {
                unsafe { CFMachPortInvalidate(mach_port.as_concrete_TypeRef()) };
                let st = unsafe { Box::from_raw(state) };
                let _ = st.tx.send(TapMsg::Failed(
                    "media-key tap: could not create a run-loop source".to_string(),
                ));
                return;
            }
        };
        let current = CFRunLoop::get_current();
        run_loop_ptr.store(current.as_CFTypeRef() as usize, Ordering::SeqCst);
        current.add_source(&source, unsafe { kCFRunLoopCommonModes });
        unsafe {
            CGEventTapEnable(port, 1);
        }

        // 3. Run until stopped (or stopped before the loop started).
        if !stop.load(Ordering::SeqCst) {
            CFRunLoop::run_current();
        }

        // 4. Teardown: invalidate the port first, then release the source.
        unsafe {
            CFMachPortInvalidate(mach_port.as_concrete_TypeRef());
        }
        drop(source);
        drop(mach_port);
        // Drop the state box last: the callback can no longer fire after
        // the tap is invalidated and the run loop has exited.
        drop(unsafe { Box::from_raw(state) });
    }

    /// Called from the main thread on drop to wake the tap thread's run loop.
    pub(super) fn stop_run_loop(ptr: *mut c_void) {
        unsafe { CFRunLoopStop(ptr) }
    }
}


#[cfg(target_os = "macos")]
mod accessibility_prompt {
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use std::ffi::c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> i32;
    }

    /// Returns 1/0 per AXIsProcessTrustedWithOptions.
    pub(super) unsafe fn prompt() -> i32 {
        let key = CFString::new("AXTrustedCheckOptionPrompt");
        let value = CFBoolean::true_value();
        let dict = CFDictionary::from_CFType_pairs(&[(key, value)]);
        AXIsProcessTrustedWithOptions(dict.as_CFTypeRef())
    }
}

/// Ask macOS to show the one-click "Turn on" Accessibility dialog, then fall
/// back to opening the grant pane if the prompt cannot be shown. On macOS
/// 27.3+ the one-click prompt no longer appears at all, so the pane is
/// opened directly; the System & App Protection Override pane has no deep
/// link, so the Privacy & Security root is opened and the user clicks through.
#[cfg(target_os = "macos")]
pub fn open_accessibility_settings() {
    if protection_override() {
        let _ = std::process::Command::new("open")
            .args(["x-apple.systempreferences:com.apple.preference.security"])
            .spawn();
        return;
    }
    let trusted = unsafe { accessibility_prompt::prompt() };
    if trusted == 0 {
        // The prompt didn't do anything (e.g. the app can't be prompted from
        // this context) — open the pane so the user can grant it manually.
        let _ = std::process::Command::new("open")
            .args(["x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"])
            .spawn();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn open_accessibility_settings() {}


/// Pure version check — true on 27.3+, where the Accessibility grant moved
/// to the System & App Protection Override pane.
fn is_protection_override_version(version: &str) -> bool {
    let mut parts = version.trim().split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    major > 27 || (major == 27 && minor >= 3)
}

/// True on macOS 27.3+, where the Accessibility grant moved to the
/// "System & App Protection Override" pane and the one-click prompt no
/// longer appears. Cached — the version never changes at runtime.
#[cfg(target_os = "macos")]
pub fn protection_override() -> bool {
    use std::sync::OnceLock;
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| {
        let out = std::process::Command::new("sw_vers")
            .args(["-productVersion"])
            .output();
        let Ok(out) = out else { return false };
        let text = String::from_utf8_lossy(&out.stdout);
        is_protection_override_version(&text)
    })
}

#[cfg(not(target_os = "macos"))]
pub fn protection_override() -> bool {
    false
}

/// The pane name the user grants the media-key tap in, for overlay text.
pub fn permission_pane_name() -> &'static str {
    if protection_override() {
        "System & App Protection Override"
    } else {
        "Accessibility"
    }
}

#[cfg(test)]
mod version_tests {
    use super::is_protection_override_version;

    #[test]
    fn v27_3_and_above_use_protection_override() {
        assert!(is_protection_override_version("27.3"));
        assert!(is_protection_override_version("27.3.1"));
        assert!(is_protection_override_version("27.4"));
        assert!(is_protection_override_version("28.0"));
        assert!(is_protection_override_version("27.3\n"));
    }

    #[test]
    fn v27_0_to_27_2_use_accessibility() {
        assert!(!is_protection_override_version("27.0"));
        assert!(!is_protection_override_version("27.1"));
        assert!(!is_protection_override_version("27.2"));
        assert!(!is_protection_override_version("26.5"));
        assert!(!is_protection_override_version(""));
        assert!(!is_protection_override_version("garbage"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data1(key: i64, state: u8, repeat: bool) -> i64 {
        (key << 16) | ((state as i64) << 8) | if repeat { 1 } else { 0 }
    }

    #[test]
    fn decode_play_down_is_toggle_pause() {
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_PLAY, 0x0A, false)),
            Some((MediaKey::TogglePause, true))
        );
    }

    #[test]
    fn decode_play_up_is_not_an_action_but_consumed() {
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_PLAY, 0x0B, false)),
            Some((MediaKey::TogglePause, false))
        );
    }

    #[test]
    fn decode_next_and_fast_are_next() {
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_NEXT, 0x0A, false)),
            Some((MediaKey::Next, true))
        );
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_FAST, 0x0A, false)),
            Some((MediaKey::Next, true))
        );
    }

    #[test]
    fn decode_previous_and_rewind_are_prev() {
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_PREVIOUS, 0x0B, false)),
            Some((MediaKey::Prev, false))
        );
        assert_eq!(
            decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_REWIND, 0x0A, false)),
            Some((MediaKey::Prev, true))
        );
    }

    #[test]
    fn decode_ignores_other_event_types() {
        // KeyDown (10) with a plausible subtype/data1 — must not match.
        assert_eq!(decode_media_key(10, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_PLAY, 0x0A, false)), None);
    }

    #[test]
    fn decode_ignores_other_subtypes() {
        assert_eq!(decode_media_key(TYPE_SYSDEFINED, 9, data1(KEYTYPE_PLAY, 0x0A, false)), None);
    }

    #[test]
    fn decode_ignores_unknown_states_and_keys() {
        // Unknown state (0x0C) — not down/up.
        assert_eq!(decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(KEYTYPE_PLAY, 0x0C, false)), None);
        // Volume-up (0) — not an owned media key.
        assert_eq!(decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, data1(0, 0x0A, false)), None);
        // Garbage data1 — state 0 is not down/up.
        assert_eq!(decode_media_key(TYPE_SYSDEFINED, SUBTYPE_AUX_CONTROL_BUTTONS, 0), None);
    }
}
