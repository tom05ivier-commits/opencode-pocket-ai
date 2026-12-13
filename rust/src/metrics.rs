// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! In-process metrics registry with Prometheus text exposition.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

#[derive(Debug, Clone)]
struct Histogram {
    count: f64,
    sum: f64,
    buckets: Vec<f64>,
    counts: Vec<f64>,
}

const DEFAULT_BUCKETS: [f64; 13] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0];

#[derive(Default)]
pub struct Metrics {
    counters: Mutex<BTreeMap<String, f64>>,
    gauges: Mutex<BTreeMap<String, f64>>,
    histograms: Mutex<BTreeMap<String, Histogram>>,
    meta: Mutex<BTreeMap<String, (String, String)>>,
}

fn label_key(name: &str, labels: &[(String, String)]) -> String {
    if labels.is_empty() {
        return name.to_string();
    }
    let mut sorted = labels.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let inner = sorted
        .iter()
        .map(|(k, v)| format!("{}=\"{}\"", k, v.replace(['\\', '"', '\n'], "_")))
        .collect::<Vec<_>>()
        .join(",");
    format!("{name}{{{inner}}}")
}

fn labels(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
}

impl Metrics {
    pub fn describe(&self, name: &str, kind: &str, help: &str) {
        self.meta.lock().unwrap().insert(name.to_string(), (kind.to_string(), help.to_string()));
    }

    pub fn inc(&self, name: &str, label_items: &[(&str, &str)], by: f64) {
        let key = label_key(name, &labels(label_items));
        *self.counters.lock().unwrap().entry(key).or_insert(0.0) += by;
    }

    pub fn set(&self, name: &str, value: f64, label_items: &[(&str, &str)]) {
        let key = label_key(name, &labels(label_items));
        self.gauges.lock().unwrap().insert(key, value);
    }

    pub fn observe(&self, name: &str, value: f64, label_items: &[(&str, &str)]) {
        let key = label_key(name, &labels(label_items));
        let mut hist = self.histograms.lock().unwrap();
        let h = hist.entry(key).or_insert_with(|| Histogram {
            count: 0.0,
            sum: 0.0,
            buckets: DEFAULT_BUCKETS.to_vec(),
            counts: vec![0.0; DEFAULT_BUCKETS.len()],
        });
        h.count += 1.0;
        h.sum += value;
        for (i, bound) in h.buckets.iter().enumerate() {
            if value <= *bound {
                h.counts[i] += 1.0;
            }
        }
    }

    pub fn snapshot(&self) -> Value {
        let counters: Map<String, Value> = self.counters.lock().unwrap().iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let gauges: Map<String, Value> = self.gauges.lock().unwrap().iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let histograms: Map<String, Value> = self
            .histograms
            .lock()
            .unwrap()
            .iter()
            .map(|(k, h)| (k.clone(), json!({ "count": h.count, "sum": h.sum, "buckets": h.buckets, "counts": h.counts })))
            .collect();
        json!({ "counters": counters, "gauges": gauges, "histograms": histograms })
    }

    pub fn render_prometheus(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let mut emitted: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut emit_meta = |key: &str, out: &mut Vec<String>, emitted: &mut std::collections::BTreeSet<String>| {
            let base = key.split('{').next().unwrap_or(key);
            if emitted.contains(base) {
                return;
            }
            emitted.insert(base.to_string());
            if let Some((kind, help)) = self.meta.lock().unwrap().get(base) {
                out.push(format!("# HELP {base} {help}"));
                out.push(format!("# TYPE {base} {kind}"));
            }
        };
        {
            let counters = self.counters.lock().unwrap();
            for (k, v) in counters.iter() {
                emit_meta(k, &mut out, &mut emitted);
                out.push(format!("{k} {v}"));
            }
        }
        {
            let gauges = self.gauges.lock().unwrap();
            for (k, v) in gauges.iter() {
                emit_meta(k, &mut out, &mut emitted);
                out.push(format!("{k} {v}"));
            }
        }
        {
            let histograms = self.histograms.lock().unwrap();
            for (k, h) in histograms.iter() {
                let base = k.split('{').next().unwrap_or(k);
                let label_inside = match k.find('{') {
                    Some(i) => format!("{},", &k[i + 1..k.len() - 1]),
                    None => String::new(),
                };
                emit_meta(k, &mut out, &mut emitted);
                for (i, bound) in h.buckets.iter().enumerate() {
                    out.push(format!("{base}_bucket{{{label_inside}le=\"{bound}\"}} {}", h.counts[i]));
                }
                out.push(format!("{base}_bucket{{{label_inside}le=\"+Inf\"}} {}", h.count));
                let suffix = match k.find('{') { Some(i) => &k[i..], None => "" };
                out.push(format!("{base}_sum{suffix} {}", h.sum));
                out.push(format!("{base}_count{suffix} {}", h.count));
            }
        }
        out.join("\n") + "\n"
    }
}

static METRICS: OnceLock<Metrics> = OnceLock::new();

pub fn metrics() -> &'static Metrics {
    METRICS.get_or_init(|| {
        let m = Metrics::default();
        m.describe("agent_tasks_total", "counter", "Tasks processed by status");
        m.describe("agent_task_duration_seconds", "histogram", "Task processing time");
        m.describe("agent_tool_calls_total", "counter", "Tool invocations");
        m.describe("agent_llm_tokens_total", "counter", "LLM tokens consumed");
        m.describe("agent_llm_requests_total", "counter", "LLM requests");
        m.describe("agent_queue_depth", "gauge", "Pending tasks");
        m.describe("agent_steps_total", "counter", "Agent steps by tool");
        m.describe("agent_runs_total", "counter", "Agent runs by status");
        m
    })
}
