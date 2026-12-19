//! Best-effort push of aurora events and metrics to the local Victoria
//! pipeline (VictoriaLogs :9428 for event lines, VictoriaMetrics :8428 via the
//! import endpoint for counters). Mirrors the collector in
//! ~/code/ml/telemetry/backfill.py. Every failure is swallowed - aurora must
//! never break because a metrics push did.

use std::sync::OnceLock;

struct State {
    vl_url: String,
    vm_url: String,
    session: String,
}

static STATE: OnceLock<State> = OnceLock::new();

/// Enable (or disable) pushes. `session` is a run-scoped id carried on every
/// event so runs can be filtered in the dashboards. Never re-inits.
pub fn init(enabled: bool, vl_url: &str, vm_url: &str, session: &str) {
    if !enabled {
        return;
    }
    let _ = STATE.set(State {
        vl_url: vl_url.trim_end_matches('/').to_string(),
        vm_url: vm_url.trim_end_matches('/').to_string(),
        session: session.to_string(),
    });
}

fn ts_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn prom_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

/// Emit one event line to VictoriaLogs (source=aurora, kind=<kind>, run=<session>).
pub fn record_event(kind: &str, msg: &str) {
    let Some(st) = STATE.get() else { return };
    let body = format!(
        "{{\"ts\":{},\"source\":\"aurora\",\"kind\":\"{}\",\"run\":\"{}\",\"raw\":\"{}\"}}\n",
        ts_ms(),
        json_escape(kind),
        json_escape(&st.session),
        json_escape(msg)
    );
    let vl = st.vl_url.clone();
    std::thread::spawn(move || {
        let url = format!("{}/insert/jsonline?_time_field=ts&_msg_field=raw&_stream_fields=source,kind,run", vl);
        let _ = ureq::post(&url)
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(2)))
            .build()
            .header("Content-Type", "application/stream+json")
            .send(body.as_bytes());
    });
}

/// Emit one sample to VictoriaMetrics via /api/v1/import/prometheus.
pub fn record_metric(name: &str, labels: &[(&str, &str)], value: f64) {
    let Some(st) = STATE.get() else { return };
    let mut line = String::from(name);
    if !labels.is_empty() {
        line.push('{');
        line.push_str(
            &labels
                .iter()
                .map(|(k, v)| format!("{}=\"{}\"", k, prom_escape(v)))
                .collect::<Vec<_>>()
                .join(","),
        );
        line.push('}');
    }
    line.push_str(&format!(" {} {}", value, ts_ms()));
    let body = format!("{}\n", line);
    let vm = st.vm_url.clone();
    std::thread::spawn(move || {
        let url = format!("{}/api/v1/import/prometheus", vm);
        let _ = ureq::post(&url)
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(2)))
            .build()
            .header("Content-Type", "text/plain")
            .send(body.as_bytes());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_escape_basic() {
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }

    #[test]
    fn prom_escape_basic() {
        assert_eq!(prom_escape("a\"b"), "a\\\"b");
    }
}

