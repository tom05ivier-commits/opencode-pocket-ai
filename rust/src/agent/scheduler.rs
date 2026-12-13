// SPDX-License-Identifier: LicenseRef-opencode-pocket-AI-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Scheduler: recurring tasks + delayed enqueue + stalled-lease reaper.
//! Cron subset: "@every <ms>", "@hourly", "@daily", "@weekly", "m h * * *" (5-field, UTC).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Datelike, Timelike, Utc};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::logger::{debug, error, info, warn};
use crate::metrics::metrics;
use crate::store::db::now_ms;
use crate::store::tasks::{count_tasks, enqueue_task, reap_stalled};
use crate::types::{EnqueueTaskInput, JsonObject, Task, TaskStatus};

#[derive(Debug, Clone)]
pub struct RecurringJob {
    pub name: String,
    pub schedule: String,
    pub task_kind: String,
    pub payload: Option<JsonObject>,
    pub priority: Option<i64>,
    pub max_attempts: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub struct SchedulerOptions {
    pub interval_ms: u64,
    pub reaper_interval_ms: u64,
}

type CronMatcher = Box<dyn Fn(&DateTime<Utc>) -> bool + Send + Sync>;

fn parse_field(field: &str, min: i64, max: i64) -> Result<HashSet<i64>, String> {
    let mut out = HashSet::new();
    if field == "*" {
        for i in min..=max {
            out.insert(i);
        }
        return Ok(out);
    }
    for part in field.split(',') {
        let (base, step) = match part.split_once('/') {
            Some((b, s)) => (b, s.parse::<i64>().map_err(|_| format!("invalid cron field: {field}"))?),
            None => (part, 1),
        };
        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((a, b)) = base.split_once('-') {
            (
                a.parse::<i64>().map_err(|_| format!("invalid cron field: {field}"))?,
                b.parse::<i64>().map_err(|_| format!("invalid cron field: {field}"))?,
            )
        } else {
            let v = base.parse::<i64>().map_err(|_| format!("invalid cron field: {field}"))?;
            (v, v)
        };
        let mut i = start;
        while i <= end {
            if i >= min && i <= max {
                out.insert(i);
            }
            i += step.max(1);
        }
    }
    Ok(out)
}

pub fn parse_cron(expr: &str) -> Result<CronMatcher, String> {
    let expanded = match expr.trim() {
        "@hourly" => "0 * * * *".to_string(),
        "@daily" | "@midnight" => "0 0 * * *".to_string(),
        "@weekly" => "0 0 * * 0".to_string(),
        "@monthly" => "0 0 1 * *".to_string(),
        "@yearly" | "@annually" => "0 0 1 1 *".to_string(),
        other => other.to_string(),
    };
    cron_match(&expanded)
}

fn cron_match(expr: &str) -> Result<CronMatcher, String> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Err(format!("cron needs 5 fields: {expr}"));
    }
    let min = parse_field(parts[0], 0, 59)?;
    let hour = parse_field(parts[1], 0, 23)?;
    let dom = parse_field(parts[2], 1, 31)?;
    let mon = parse_field(parts[3], 1, 12)?;
    let dow = parse_field(parts[4], 0, 6)?;
    Ok(Box::new(move |d: &DateTime<Utc>| {
        min.contains(&(d.minute() as i64))
            && hour.contains(&(d.hour() as i64))
            && dom.contains(&(d.day() as i64))
            && mon.contains(&(d.month() as i64))
            && dow.contains(&(d.weekday().num_days_from_sunday() as i64))
    }))
}

#[derive(Clone)]
pub struct Scheduler {
    opts: SchedulerOptions,
    jobs: Arc<Mutex<Vec<RecurringJob>>>,
    last_fired: Arc<Mutex<HashMap<String, i64>>>,
    interval_matchers: Arc<Mutex<HashMap<String, (u64, i64)>>>,
    signal: CancellationToken,
}

impl Scheduler {
    pub fn new(opts: SchedulerOptions) -> Self {
        Scheduler {
            opts,
            jobs: Arc::new(Mutex::new(Vec::new())),
            last_fired: Arc::new(Mutex::new(HashMap::new())),
            interval_matchers: Arc::new(Mutex::new(HashMap::new())),
            signal: CancellationToken::new(),
        }
    }

    pub fn add_job(&self, job: RecurringJob) -> &Self {
        self.jobs.lock().unwrap().push(job);
        self
    }

    /// Schedule a one-off task.
    pub fn schedule(&self, input: EnqueueTaskInput) -> anyhow::Result<Task> {
        enqueue_task(input)
    }

    pub fn start(&self) {
        let ticker = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(ticker.opts.interval_ms.max(50)));
            loop {
                tokio::select! {
                    _ = ticker.signal.cancelled() => break,
                    _ = interval.tick() => ticker.tick(),
                }
            }
        });
        let reaper = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_millis(reaper.opts.reaper_interval_ms.max(1000)));
            loop {
                tokio::select! {
                    _ = reaper.signal.cancelled() => break,
                    _ = interval.tick() => {
                        match reap_stalled() {
                            Ok(n) if n > 0 => warn("reaped stalled tasks", json!({ "count": n })),
                            Ok(_) => {}
                            Err(e) => error("reaper error", json!({ "error": e.to_string() })),
                        }
                    }
                }
            }
        });
        info("scheduler started", json!({ "jobs": self.jobs.lock().unwrap().len() }));
    }

    fn tick(&self) {
        let now = now_ms();
        if let Ok(n) = count_tasks(Some(TaskStatus::Pending)) {
            metrics().set("agent_queue_depth", n as f64, &[]);
        }
        let minute_key = now / 60_000;
        let jobs = self.jobs.lock().unwrap().clone();
        for job in jobs {
            if let Err(e) = self.maybe_fire(&job, now, minute_key) {
                error("job tick error", json!({ "job": job.name, "error": e }));
            }
        }
    }

    fn maybe_fire(&self, job: &RecurringJob, now: i64, minute_key: i64) -> Result<(), String> {
        let schedule = job.schedule.trim().to_string();
        if schedule.to_lowercase().starts_with("@every") {
            let re = regex::Regex::new(r"(?i)^@every\s+(\d+)(ms|s|m|h)?$").unwrap();
            let Some(caps) = re.captures(&schedule) else { return Ok(()) };
            let n: u64 = caps.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
            let mult: u64 = match caps.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default().as_str() {
                "h" => 3_600_000,
                "m" => 60_000,
                "s" => 1000,
                "ms" => 1,
                _ => 1,
            };
            let every = n * mult;
            let should_fire = {
                let mut matchers = self.interval_matchers.lock().unwrap();
                let entry = matchers.entry(job.name.clone()).or_insert((every, 0));
                entry.0 = every;
                if (now - entry.1).max(0) as u64 >= every && every > 0 {
                    entry.1 = now;
                    true
                } else {
                    false
                }
            };
            if should_fire {
                self.fire(job, now);
            }
            return Ok(());
        }

        let matcher = parse_cron(&schedule)?;
        if matcher(&Utc::now()) {
            let mut last_fired = self.last_fired.lock().unwrap();
            let key = format!("{}:{}", job.name, minute_key);
            if last_fired.get(&job.name) == Some(&minute_key) || last_fired.contains_key(&key) {
                return Ok(());
            }
            last_fired.insert(job.name.clone(), minute_key);
            last_fired.insert(key, minute_key);
            drop(last_fired);
            self.fire(job, now);
        }
        Ok(())
    }

    fn fire(&self, job: &RecurringJob, now: i64) {
        let _ = enqueue_task(EnqueueTaskInput {
            kind: job.task_kind.clone(),
            payload: job.payload.clone(),
            priority: job.priority,
            max_attempts: Some(job.max_attempts.unwrap_or(3)),
            idempotency_key: Some(format!("{}:{}", job.name, now / 60_000)),
            tags: Some(vec!["scheduled".to_string(), job.name.clone()]),
            ..Default::default()
        });
        debug("job fired", json!({ "job": job.name }));
    }

    pub fn stop(&self) {
        self.signal.cancel();
    }
}

#[allow(dead_code)]
fn _json_value(v: Value) -> Value {
    v
}
