// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! HTTP API (axum). Optional bearer token via API_KEY / AGENTY_API_TOKEN.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::agent::agent::{run_agent, AgentDeps};
use crate::agent::guardrails::GuardrailPolicy;
use crate::config::Config;
use crate::llm::LlmClient;
use crate::metrics::metrics;
use crate::store::audit::{list_audit, verify_audit_chain};
use crate::store::db::now_ms;
use crate::store::events::list_events;
use crate::store::memory::{forget, list_memory, recall, remember};
use crate::store::tasks::{
    cancel_task, count_tasks, enqueue_task, get_task, list_tasks, retry_task, task_events, TaskFilter,
};
use crate::tools::registry::{deny_approvals, ToolRegistry};
use crate::types::{AgentRunInput, EnqueueTaskInput, JsonObject, TaskStatus};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub llm: Arc<LlmClient>,
    pub registry: Arc<ToolRegistry>,
    pub policy: Arc<GuardrailPolicy>,
}

type ApiResult = (StatusCode, Json<Value>);

fn value_of<T: serde::Serialize>(v: T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

pub fn build_server(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/metrics", get(metrics_text))
        .route("/metrics.json", get(metrics_json))
        .route("/tasks", post(create_task).get(list_tasks_handler))
        .route("/tasks/:id", get(get_task_handler))
        .route("/tasks/:id/events", get(task_events_handler))
        .route("/tasks/:id/cancel", post(cancel_task_handler))
        .route("/tasks/:id/retry", post(retry_task_handler))
        .route("/agent/run", post(agent_run))
        .route("/agent/tasks", post(agent_task))
        .route("/memory", post(memory_remember))
        .route("/memory/:ns", get(memory_list))
        .route("/memory/:ns/:key", get(memory_recall).delete(memory_forget))
        .route("/audit", get(audit_list))
        .route("/audit/verify", get(audit_verify))
        .route("/events", get(events_list))
        .with_state(state.clone());

    if state.cfg.api_token.is_some() {
        api.layer(middleware::from_fn_with_state(state, auth))
    } else {
        api
    }
}

async fn auth(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if path == "/health" || path == "/ready" {
        return next.run(req).await;
    }
    let expected = format!("Bearer {}", state.cfg.api_token.as_deref().unwrap_or_default());
    let given = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or("");
    if given != expected {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "unauthorized" }))).into_response();
    }
    next.run(req).await
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "ts": now_ms() }))
}

async fn ready() -> Json<Value> {
    Json(json!({ "ready": count_tasks(None).is_ok() }))
}

async fn metrics_text() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], metrics().render_prometheus())
}

async fn metrics_json() -> Json<Value> {
    Json(metrics().snapshot())
}

// ---- tasks ----

async fn create_task(Json(body): Json<Value>) -> ApiResult {
    let b = body.as_object().cloned().unwrap_or_default();
    let Some(kind) = b.get("kind").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "kind required" })));
    };
    let input = EnqueueTaskInput {
        kind: kind.to_string(),
        payload: Some(b.get("payload").and_then(Value::as_object).cloned().unwrap_or_default()),
        priority: b.get("priority").and_then(Value::as_i64),
        max_attempts: b.get("maxAttempts").and_then(Value::as_i64),
        run_at: b.get("runAt").and_then(Value::as_i64),
        delay_ms: b.get("delayMs").and_then(Value::as_i64),
        idempotency_key: b.get("idempotencyKey").and_then(Value::as_str).map(str::to_string),
        parent_id: b.get("parentId").and_then(Value::as_str).map(str::to_string),
        tags: b
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()),
    };
    match enqueue_task(input) {
        Ok(task) => (StatusCode::CREATED, Json(value_of(task))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn list_tasks_handler(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let filter = TaskFilter {
        status: q.get("status").map(|s| TaskStatus::parse(s)),
        kind: q.get("kind").cloned(),
        limit: q.get("limit").and_then(|s| s.parse().ok()),
        offset: q.get("offset").and_then(|s| s.parse().ok()),
    };
    match list_tasks(filter) {
        Ok(tasks) => Json(value_of(tasks)),
        Err(e) => Json(json!({ "error": e.to_string() })),
    }
}

async fn get_task_handler(Path(id): Path<String>) -> ApiResult {
    match get_task(&id) {
        Ok(Some(task)) => (StatusCode::OK, Json(value_of(task))),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn task_events_handler(Path(id): Path<String>) -> Json<Value> {
    Json(task_events(&id, 200).map(value_of).unwrap_or(Value::Null))
}

async fn cancel_task_handler(Path(id): Path<String>) -> ApiResult {
    match cancel_task(&id) {
        Ok(Some(task)) => (StatusCode::OK, Json(value_of(task))),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found or not cancellable" }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn retry_task_handler(Path(id): Path<String>) -> ApiResult {
    match retry_task(&id) {
        Ok(Some(task)) => (StatusCode::OK, Json(value_of(task))),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found or not retryable" }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

// ---- agent ----

async fn agent_run(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let b = body.as_object().cloned().unwrap_or_default();
    let Some(goal) = b.get("goal").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "goal required" })));
    };
    let deps = AgentDeps {
        llm: state.llm.clone(),
        registry: state.registry.clone(),
        policy: state.policy.clone(),
        system_prompt: None,
        request_approval: Some(deny_approvals()),
        memory_namespace: None,
    };
    let input = AgentRunInput {
        goal: goal.to_string(),
        context: b.get("context").and_then(Value::as_str).map(str::to_string),
        max_steps: b.get("maxSteps").and_then(Value::as_u64).map(|v| v as usize),
        token_budget: b.get("tokenBudget").and_then(Value::as_i64),
        ..Default::default()
    };
    let result = run_agent(&deps, input, None).await;
    (StatusCode::OK, Json(value_of(result)))
}

async fn agent_task(Json(body): Json<Value>) -> ApiResult {
    let b = body.as_object().cloned().unwrap_or_default();
    let Some(goal) = b.get("goal").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "goal required" })));
    };
    let payload: JsonObject = json!({ "goal": goal, "context": b.get("context").cloned().unwrap_or(Value::Null) })
        .as_object()
        .cloned()
        .unwrap_or_default();
    match enqueue_task(EnqueueTaskInput {
        kind: "agent.run".into(),
        payload: Some(payload),
        tags: Some(vec!["agent".into()]),
        ..Default::default()
    }) {
        Ok(task) => (StatusCode::CREATED, Json(value_of(task))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

// ---- memory ----

async fn memory_remember(Json(body): Json<Value>) -> ApiResult {
    let b = body.as_object().cloned().unwrap_or_default();
    let (Some(namespace), Some(key)) = (b.get("namespace").and_then(Value::as_str), b.get("key").and_then(Value::as_str)) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "namespace+key required" })));
    };
    let value = b.get("value").cloned().unwrap_or(Value::Null);
    let tags = b
        .get("tags")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let ttl = b.get("ttlMs").and_then(Value::as_i64);
    match remember(namespace, key, value, tags, ttl) {
        Ok(entry) => (StatusCode::CREATED, Json(value_of(entry))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn memory_list(Path(ns): Path<String>) -> Json<Value> {
    Json(list_memory(&ns, None, Some(100)).map(value_of).unwrap_or(Value::Null))
}

async fn memory_recall(Path((ns, key)): Path<(String, String)>) -> ApiResult {
    match recall(&ns, &key) {
        Ok(Some(entry)) => (StatusCode::OK, Json(value_of(entry))),
        Ok(None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))),
    }
}

async fn memory_forget(Path((ns, key)): Path<(String, String)>) -> Json<Value> {
    Json(json!({ "deleted": forget(&ns, &key).unwrap_or(false) }))
}

// ---- audit / events ----

async fn audit_list(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    Json(
        list_audit(
            q.get("limit").and_then(|s| s.parse().ok()),
            q.get("offset").and_then(|s| s.parse().ok()),
            q.get("actor").map(String::as_str),
            q.get("action").map(String::as_str),
        )
        .map(value_of)
        .unwrap_or(Value::Null),
    )
}

async fn audit_verify() -> Json<Value> {
    Json(verify_audit_chain().map(value_of).unwrap_or(Value::Null))
}

async fn events_list(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    Json(
        list_events(
            q.get("type").map(String::as_str),
            q.get("since").and_then(|s| s.parse().ok()),
            q.get("limit").and_then(|s| s.parse().ok()),
        )
        .map(value_of)
        .unwrap_or(Value::Null),
    )
}
