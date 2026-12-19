//! In-process Prometheus-style metrics registry. Counters/gauges are cheap
//! (a HashMap hit); histograms use fixed buckets. Everything is rendered as
//! plain text on /metrics and scraped by vmagent — no per-event pushes.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Counter,
    Gauge,
    Histogram,
}

struct Metric {
    kind: Kind,
    labels: Vec<(String, String)>,
    value: f64,
    count: u64,
    sum: f64,
    bounds: Vec<f64>,
    hist_counts: Vec<u64>,
}

struct State {
    scalars: HashMap<(String, Vec<(String, String)>), Metric>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with(f: impl FnOnce(&mut State)) {
    let mut g = STATE.lock().unwrap();
    let st = g.get_or_insert_with(|| State { scalars: HashMap::new() });
    f(st);
}

fn label_key(labels: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = labels.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

pub fn counter_inc(name: &str, labels: &[(&str, &str)], by: f64) {
    with(|st| {
        let key = (name.to_string(), label_key(labels));
        let m = st.scalars.entry(key.clone()).or_insert_with(|| Metric {
            kind: Kind::Counter, labels: key.1.clone(), value: 0.0, count: 0, sum: 0.0,
            bounds: Vec::new(), hist_counts: Vec::new(),
        });
        m.value += by;
    });
}

pub fn gauge_set(name: &str, labels: &[(&str, &str)], value: f64) {
    with(|st| {
        let key = (name.to_string(), label_key(labels));
        let m = st.scalars.entry(key.clone()).or_insert_with(|| Metric {
            kind: Kind::Gauge, labels: key.1.clone(), value: 0.0, count: 0, sum: 0.0,
            bounds: Vec::new(), hist_counts: Vec::new(),
        });
        m.value = value;
    });
}

pub fn histogram_observe(name: &str, labels: &[(&str, &str)], seconds: f64, bounds: &[f64]) {
    with(|st| {
        let key = (name.to_string(), label_key(labels));
        let bounds = bounds.to_vec();
        let m = st.scalars.entry(key.clone()).or_insert_with(|| Metric {
            kind: Kind::Histogram, labels: key.1.clone(), value: 0.0, count: 0, sum: 0.0,
            bounds: Vec::new(), hist_counts: Vec::new(),
        });
        if m.bounds.is_empty() {
            m.bounds = bounds;
            m.hist_counts = vec![0; m.bounds.len()];
        }
        m.count += 1;
        m.sum += seconds;
        m.value = seconds;
        for (i, b) in m.bounds.iter().enumerate() {
            if seconds <= *b {
                m.hist_counts[i] += 1;
            }
        }
    });
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

pub fn render() -> String {
    let mut out = String::new();
    with(|st| {
        let mut keys: Vec<_> = st.scalars.keys().cloned().collect();
        keys.sort();
        for key in keys {
            let m = &st.scalars[&key];
            let labels = if m.labels.is_empty() {
                String::new()
            } else {
                let parts: Vec<String> = m.labels.iter().map(|(k, v)| format!("{}=\"{}\"", k, escape(v))).collect();
                format!("{{{}}}", parts.join(","))
            };
            match m.kind {
                Kind::Counter => out.push_str(&format!("# TYPE {} counter\n{}{} {}\n", key.0, key.0, labels, m.value)),
                Kind::Gauge => out.push_str(&format!("# TYPE {} gauge\n{}{} {}\n", key.0, key.0, labels, m.value)),
                Kind::Histogram => {
                    out.push_str(&format!("# TYPE {} histogram\n", key.0));
                    let base_parts: Vec<String> = m.labels.iter().map(|(k, v)| format!("{}=\"{}\"", k, escape(v))).collect();
                    for (i, b) in m.bounds.iter().enumerate() {
                        // hist_counts[i] is already cumulative: values <= bounds[i].
                        let parts: Vec<String> = base_parts.iter().cloned().chain(std::iter::once(format!("le=\"{}\"", b))).collect();
                        out.push_str(&format!("{}_bucket{{{}}} {}\n", key.0, parts.join(","), m.hist_counts[i]));
                    }
                    let parts: Vec<String> = base_parts.iter().cloned().chain(std::iter::once("le=\"+Inf\"".to_string())).collect();
                    out.push_str(&format!("{}_bucket{{{}}} {}\n", key.0, parts.join(","), m.count));
                    out.push_str(&format!("{}_sum{} {}\n", key.0, labels, m.sum));
                    out.push_str(&format!("{}_count{} {}\n", key.0, labels, m.count));
                }
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn counter_gauge_histogram_render() {
        super::counter_inc("test_counter", &[("k", "v")], 3.0);
        super::gauge_set("test_gauge", &[], 42.0);
        super::histogram_observe("test_hist", &[], 0.4, &[0.25, 0.5]);
        let out = super::render();
        assert!(out.contains("test_counter"));
        assert!(out.contains("test_gauge"));
        assert!(out.contains("test_hist_bucket{le=\"0.5\"} 1"));
        assert!(out.contains("test_hist_count"));
        assert!(out.contains("test_hist_sum"));
        assert!(out.contains("test_hist_count"));
    }
}
