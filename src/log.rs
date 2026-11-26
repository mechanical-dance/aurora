//! Timestamped error log. One line per event; the app surfaces the last
//! error in the status line, but for anything important (index failure,
//! playback failure) we also write it here so it survives a missed frame.

use std::io::Write;
use std::path::Path;

/// Append one line to `path`. Creates the parent directory if needed.
pub fn write_log_line(path: &Path, kind: &str, msg: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let line = format!("{} [{:<12}] {}\n", iso_now(), kind, msg.replace('\n', " "));
        let _ = f.write_all(line.as_bytes());
    }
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
}
