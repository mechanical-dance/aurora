//! Timestamped error log. One line per event; the app surfaces the last
//! error in the status line, but for anything important (index failure,
//! playback failure) we also write it here so it survives a missed frame.

use std::io::Write;
use std::path::Path;

/// Append one line to `path`. Creates the parent directory if needed.
const MAX_LOG_BYTES: u64 = 256 * 1024; // rotate at 256 KiB
const KEEP_BYTES: u64 = 128 * 1024; // keep the tail

pub fn write_log_line(path: &Path, kind: &str, msg: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    rotate_if_oversized(path);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let line = format!("{} [{:<12}] {}\n", iso_now(), kind, msg.replace('\n', " "));
        let _ = f.write_all(line.as_bytes());
    }
}

/// Rotate the append-only telemetry log when it grows past MAX_LOG_BYTES.
/// Keeps the most recent KEEP_BYTES. Never fails playback — every failure
/// is swallowed.
fn rotate_if_oversized(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else { return };
    if meta.len() <= MAX_LOG_BYTES { return; }
    let Ok(data) = std::fs::read(path) else { return };
    let tail = &data[data.len().saturating_sub(KEEP_BYTES as usize)..];
    let _ = std::fs::write(path, tail);
}

/// UTC timestamp as `YYYY-MM-DDTHH:MM:SSZ`.
fn iso_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (y, mo, d, h, mi, s) = civil_from_unix(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Civil date from unix epoch seconds (Howard Hinnant's algorithm).
fn civil_from_unix(secs: u64) -> (i32, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let time_of_day = secs % 86_400;
    let h = time_of_day / 3600;
    let mi = (time_of_day % 3600) / 60;
    let s = time_of_day % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i32 + era as i32 * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32, h as u32, mi as u32, s as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_are_sane() {
        // 2026-10-06T22:40:00Z = 1791326400
        assert_eq!(civil_from_unix(1_791_326_400), (2026, 10, 6, 22, 40, 0));
        // 1970-01-01T00:00:00Z = 0
        assert_eq!(civil_from_unix(0), (1970, 1, 1, 0, 0, 0));
    }

    #[test]
    fn write_log_line_creates_parent_dirs_and_formats() {
        let dir = std::env::temp_dir().join(format!("aurora-log-test-{}", std::process::id()));
        let path = dir.join("nested/telemetry.log");
        write_log_line(&path, "cmd-test", "hello");
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("cmd-test"));
        assert!(content.contains("hello"));
        assert!(content.lines().count() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotate_if_oversized_caps_the_file() {
        let dir = std::env::temp_dir().join(format!("aurora-rotate-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("telemetry.log");
        let mut big = String::new();
        for i in 0..6000 {
            big.push_str(&format!("2026-11-28T00:00:00Z [kind        ] line {:04} payload padding padding padding\n", i));
        }
        std::fs::write(&path, &big).unwrap();
        let before = std::fs::metadata(&path).unwrap().len();
        assert!(before > MAX_LOG_BYTES);
        rotate_if_oversized(&path);
        let after = std::fs::metadata(&path).unwrap().len();
        assert!(after <= KEEP_BYTES);
        // tail content preserved
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("payload"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
