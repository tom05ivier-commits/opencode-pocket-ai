// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Durable worker pool. Claims tasks atomically, heartbeats leases, executes
//! handlers, retries with backoff, dead-letters, graceful shutdown.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::logger::{info, warn};
use crate::metrics::metrics;
use crate::store::audit::record_audit;
use crate::store::tasks::{claim_task, complete_task, dead_letter_task, fail_task, heartbeat_task};
use crate::types::{JsonObject, Task};

pub type WorkerFut = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
pub type TaskHandler = Arc<dyn Fn(Task, WorkerCtx) -> WorkerFut + Send + Sync>;

#[derive(Clone)]
pub struct WorkerCtx {
    pub signal: CancellationToken,
    pub worker_id: String,
}

#[derive(Debug, Clone)]
pub struct WorkerOptions {
    pub concurrency: usize,
    pub lease_ms: i64,
    pub poll_interval_ms: Option<u64>,
    pub worker_id: Option<String>,
}

pub struct Worker {
    pub worker_id: String,
    opts: WorkerOptions,
    handlers: HashMap<String, TaskHandler>,
    running: bool,
    signal: CancellationToken,
    loops: Vec<JoinHandle<()>>,
}

impl Worker {
    pub fn new(opts: WorkerOptions) -> Self {
        let worker_id = opts.worker_id.clone().unwrap_or_else(|| format!("worker-{}", Uuid::new_v4()));
        Worker {
            worker_id,
            opts,
            handlers: HashMap::new(),
            running: false,
            signal: CancellationToken::new(),
            loops: Vec::new(),
        }
    }

    /// Register a handler for a task kind. "*" = catch-all.
    pub fn on(&mut self, kind: &str, handler: TaskHandler) -> &mut Self {
        self.handlers.insert(kind.to_string(), handler);
        self
    }

    pub fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        self.signal = CancellationToken::new();
        let concurrency = self.opts.concurrency.max(1);
        let handlers: Arc<HashMap<String, TaskHandler>> = Arc::new(self.handlers.clone());
        for i in 0..concurrency {
            let lane_id = format!("{}#{}", self.worker_id, i);
            let signal = self.signal.clone();
            let lease_ms = self.opts.lease_ms;
            let poll = self.opts.poll_interval_ms.unwrap_or(250);
            let handlers = handlers.clone();
            self.loops.push(tokio::spawn(async move {
                loop {
                    if signal.is_cancelled() {
                        break;
                    }
                    match claim_task(&lane_id, lease_ms) {
                        Ok(Some(task)) => run_task(task, &lane_id, &handlers, &signal, lease_ms).await,
                        Ok(None) => {
                            tokio::select! {
                                _ = signal.cancelled() => break,
                                _ = tokio::time::sleep(Duration::from_millis(poll)) => {}
                            }
                        }
                        Err(err) => {
                            warn("claim failed", json!({ "error": err.to_string() }));
                            tokio::time::sleep(Duration::from_millis(poll)).await;
                        }
                    }
                }
            }));
        }
        info("worker started", json!({ "workerId": self.worker_id, "concurrency": concurrency }));
    }

    /// Stop claiming, wait for in-flight work, then return.
    pub async fn stop(&mut self, timeout_ms: u64) {
        self.running = false;
        self.signal.cancel();
        let handles = std::mem::take(&mut self.loops);
        let _ = tokio::time::timeout(Duration::from_millis(timeout_ms), async {
            for handle in handles {
                let _ = handle.await;
            }
        })
        .await;
        info("worker stopped", json!({ "workerId": self.worker_id }));
    }
}

async fn run_task(task: Task, lane_id: &str, handlers: &HashMap<String, TaskHandler>, signal: &CancellationToken, lease_ms: i64) {
    let start = Instant::now();
    let handler = handlers.get(&task.kind).or_else(|| handlers.get("*")).cloned();

    let heartbeat_signal = signal.clone();
    let heartbeat_task_id = task.id.clone();
    let heartbeat_lane = lane_id.to_string();
    let heartbeat = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(((lease_ms as u64) / 3).max(1000)));
        loop {
            interval.tick().await;
            if heartbeat_signal.is_cancelled() {
                break;
            }
            let _ = heartbeat_task(&heartbeat_task_id, &heartbeat_lane, lease_ms);
        }
    });

    let outcome: Result<(), String> = match handler {
        Some(handler) => {
            let ctx = WorkerCtx { signal: signal.clone(), worker_id: lane_id.to_string() };
            match handler(task.clone(), ctx).await {
                Ok(result) => match complete_task(&task.id, result) {
                    Ok(_) => {
                        metrics().inc("agent_tasks_total", &[("status", "succeeded"), ("kind", task.kind.as_str())], 1.0);
                        metrics().observe("agent_task_duration_seconds", start.elapsed().as_secs_f64(), &[("kind", task.kind.as_str())]);
                        let _ = record_audit(lane_id, "task.succeeded", &task.id, json!({ "kind": task.kind }));
                        Ok(())
                    }
                    Err(err) => Err(format!("failed to complete task: {err}")),
                },
                Err(err) => Err(err),
            }
        }
        None => {
            let message = format!("no handler for task kind: {}", task.kind);
            let after = dead_letter_task(&task.id, &message).ok().flatten();
            let status = after.map(|t| t.status.as_str().to_string()).unwrap_or_else(|| "dead".into());
            metrics().inc("agent_tasks_total", &[("status", status.as_str()), ("kind", task.kind.as_str())], 1.0);
            let _ = record_audit(lane_id, "task.failed", &task.id, json!({ "kind": task.kind, "error": message, "status": status }));
            warn("task dead-lettered", json!({ "taskId": task.id, "kind": task.kind, "error": message }));
            heartbeat.abort();
            return;
        }
    };

    if let Err(message) = outcome {
        let cancelled = signal.is_cancelled();
        let after = fail_task(&task.id, &if cancelled { format!("cancelled: {message}") } else { message.clone() }).ok().flatten();
        let status = after.map(|t| t.status.as_str().to_string()).unwrap_or_else(|| "failed".into());
        metrics().inc("agent_tasks_total", &[("status", status.as_str()), ("kind", task.kind.as_str())], 1.0);
        let _ = record_audit(lane_id, "task.failed", &task.id, json!({ "kind": task.kind, "error": message, "status": status }));
        warn("task failed", json!({ "taskId": task.id, "kind": task.kind, "error": message, "status": status }));
    }

    heartbeat.abort();
}

/// Helper: an agent.run task handler that runs the LLM agent on task.payload.goal.
pub fn agent_task_handler<F, Fut>(run: F) -> TaskHandler
where
    F: Fn(String, Option<String>, String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<JsonObject, String>> + Send + 'static,
{
    Arc::new(move |task, _ctx| {
        let goal = task
            .payload
            .get("goal")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| Value::Object(task.payload.clone()).to_string());
        let context = task.payload.get("context").and_then(Value::as_str).map(str::to_string);
        let task_id = task.id.clone();
        let fut = run(goal, context, task_id);
        Box::pin(async move { fut.await.map(Value::Object) })
    })
}
