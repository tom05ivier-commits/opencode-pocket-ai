// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

//! Durable task queue: enqueue, claim, heartbeat, complete, fail, retry, reap.

use anyhow::anyhow;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row, ToSql};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::store::db::{now_ms, with_db, with_tx};
use crate::store::events::append_event_in;
use crate::types::{EnqueueTaskInput, Json, JsonObject, Task, TaskEvent, TaskStatus};

#[derive(Debug, Clone, Default)]
pub struct TaskFilter {
    pub status: Option<TaskStatus>,
    pub kind: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

fn row_to_task(row: &Row<'_>) -> rusqlite::Result<Task> {
    let payload: String = row.get("payload")?;
    let tags: String = row.get("tags")?;
    let result: Option<String> = row.get("result")?;
    Ok(Task {
        id: row.get("id")?,
        kind: row.get("kind")?,
        payload: serde_json::from_str(&payload).unwrap_or_default(),
        status: TaskStatus::parse(&row.get::<_, String>("status")?),
        priority: row.get("priority")?,
        attempts: row.get("attempts")?,
        max_attempts: row.get("max_attempts")?,
        run_at: row.get("run_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        lease_owner: row.get("lease_owner")?,
        lease_expires_at: row.get("lease_expires_at")?,
        result: result.map(|r| serde_json::from_str(&r).unwrap_or(Value::Null)),
        error: row.get("error")?,
        idempotency_key: row.get("idempotency_key")?,
        parent_id: row.get("parent_id")?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
    })
}

fn query_task(conn: &Connection, id: &str) -> rusqlite::Result<Option<Task>> {
    conn.query_row("SELECT * FROM tasks WHERE id = ?", params![id], row_to_task).optional()
}

fn log_event(conn: &Connection, task_id: &str, event_type: &str, data: &Value, at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO task_events(task_id, type, at, data) VALUES (?, ?, ?, ?)",
        params![task_id, event_type, at, data.to_string()],
    )?;
    Ok(())
}

/// Exponential backoff with full jitter, capped.
pub fn backoff_ms(attempt: i64, base_ms: i64, cap_ms: i64) -> i64 {
    let exp = (base_ms as f64 * 2f64.powi((attempt - 1).max(0) as i32)).min(cap_ms as f64);
    (rand::random::<f64>() * exp).floor() as i64
}

pub fn enqueue_task(input: EnqueueTaskInput) -> anyhow::Result<Task> {
    let now = now_ms();
    let kind = input.kind.trim().to_string();
    if kind.is_empty() {
        return Err(anyhow!("task kind must be non-empty"));
    }
    let id = Uuid::new_v4().to_string();
    let run_at = input.run_at.unwrap_or(now + input.delay_ms.unwrap_or(0));

    with_tx(|tx| {
        if let Some(key) = &input.idempotency_key {
            let existing = tx
                .query_row("SELECT * FROM tasks WHERE idempotency_key = ?", params![key], row_to_task)
                .optional()?;
            if let Some(task) = existing {
                return Ok(task);
            }
        }
        tx.execute(
            r#"INSERT INTO tasks(id, kind, payload, status, priority, attempts, max_attempts, run_at, created_at, updated_at,
                                lease_owner, lease_expires_at, result, error, idempotency_key, parent_id, tags)
               VALUES (?, ?, ?, 'pending', ?, 0, ?, ?, ?, ?, NULL, NULL, NULL, NULL, ?, ?, ?)"#,
            params![
                id,
                kind,
                Value::Object(input.payload.clone().unwrap_or_default()).to_string(),
                input.priority.unwrap_or(0),
                input.max_attempts.unwrap_or(5),
                run_at,
                now,
                now,
                input.idempotency_key,
                input.parent_id,
                serde_json::to_string(&input.tags.clone().unwrap_or_default()).unwrap_or_else(|_| "[]".into()),
            ],
        )?;
        log_event(tx, &id, "enqueued", &json!({ "kind": kind, "runAt": run_at }), now)?;
        append_event_in(tx, "task.enqueued", "tasks", &json!({ "taskId": id, "kind": kind }), now)?;
        query_task(tx, &id)?.ok_or_else(|| anyhow!("task missing after insert"))
    })
}

pub fn get_task(id: &str) -> anyhow::Result<Option<Task>> {
    Ok(with_db(|conn| query_task(conn, id))?)
}

pub fn list_tasks(filter: TaskFilter) -> anyhow::Result<Vec<Task>> {
    with_db(|conn| {
        let mut clauses: Vec<&str> = Vec::new();
        if filter.status.is_some() {
            clauses.push("status = ?");
        }
        if filter.kind.is_some() {
            clauses.push("kind = ?");
        }
        let where_sql = if clauses.is_empty() { String::new() } else { format!("WHERE {}", clauses.join(" AND ")) };
        let limit = filter.limit.unwrap_or(100).clamp(1, 1000);
        let offset = filter.offset.unwrap_or(0).max(0);
        let sql = format!("SELECT * FROM tasks {where_sql} ORDER BY created_at DESC LIMIT ? OFFSET ?");
        let mut stmt = conn.prepare(&sql)?;
        let mut values: Vec<Box<dyn ToSql>> = Vec::new();
        if let Some(status) = filter.status {
            values.push(Box::new(status.as_str().to_string()));
        }
        if let Some(kind) = filter.kind {
            values.push(Box::new(kind));
        }
        values.push(Box::new(limit));
        values.push(Box::new(offset));
        let refs: Vec<&dyn ToSql> = values.iter().map(|v| v.as_ref()).collect();
        let rows = stmt.query_map(params_from_iter(refs), row_to_task)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

pub fn count_tasks(status: Option<TaskStatus>) -> anyhow::Result<i64> {
    Ok(with_db(|conn| match status {
        Some(status) => conn.query_row("SELECT COUNT(*) FROM tasks WHERE status = ?", params![status.as_str()], |r| r.get(0)),
        None => conn.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)),
    })?)
}

pub fn task_events(task_id: &str, limit: i64) -> anyhow::Result<Vec<TaskEvent>> {
    with_db(|conn| {
        let mut stmt = conn.prepare("SELECT * FROM task_events WHERE task_id = ? ORDER BY id ASC LIMIT ?")?;
        let rows = stmt.query_map(params![task_id, limit.min(1000)], |r| {
            let data: String = r.get("data")?;
            Ok(TaskEvent {
                id: r.get("id")?,
                task_id: r.get("task_id")?,
                event_type: r.get("type")?,
                at: r.get("at")?,
                data: serde_json::from_str(&data).unwrap_or(Value::Null),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// Atomically claim the next runnable task: priority DESC, then earliest runAt, then oldest created.
pub fn claim_task(owner: &str, lease_ms: i64) -> anyhow::Result<Option<Task>> {
    let now = now_ms();
    with_tx(|tx| {
        let claimed = tx
            .query_row(
                r#"UPDATE tasks
                   SET status = 'running', lease_owner = ?, lease_expires_at = ?, updated_at = ?
                   WHERE id = (
                     SELECT id FROM tasks
                     WHERE status = 'pending' AND run_at <= ?
                     ORDER BY priority DESC, run_at ASC, created_at ASC
                     LIMIT 1
                   ) AND status = 'pending'
                   RETURNING *"#,
                params![owner, now + lease_ms, now, now],
                row_to_task,
            )
            .optional()?;
        if let Some(task) = &claimed {
            log_event(tx, &task.id, "claimed", &json!({ "owner": owner, "leaseExpiresAt": now + lease_ms }), now)?;
        }
        Ok(claimed)
    })
}

/// Extend the lease on a task you own (heartbeat).
pub fn heartbeat_task(id: &str, owner: &str, lease_ms: i64) -> anyhow::Result<bool> {
    let now = now_ms();
    Ok(with_db(|conn| {
        conn.execute(
            "UPDATE tasks SET lease_expires_at = ?, updated_at = ? WHERE id = ? AND status = 'running' AND lease_owner = ?",
            params![now + lease_ms, now, id, owner],
        )
    })? > 0)
}

pub fn complete_task(id: &str, result: Json) -> anyhow::Result<Option<Task>> {
    with_tx(|tx| {
        let now = now_ms();
        let changed = tx.execute(
            "UPDATE tasks SET status = 'succeeded', result = ?, error = NULL, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
            params![result.to_string(), now, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        log_event(tx, id, "succeeded", &json!({}), now)?;
        append_event_in(tx, "task.succeeded", "tasks", &json!({ "taskId": id }), now)?;
        Ok(query_task(tx, id)?)
    })
}

/// Fail a task: retry with backoff until maxAttempts, then dead-letter.
pub fn fail_task(id: &str, error: &str) -> anyhow::Result<Option<Task>> {
    with_tx(|tx| {
        let now = now_ms();
        let current: Option<(i64, i64)> = tx
            .query_row("SELECT attempts, max_attempts FROM tasks WHERE id = ?", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((attempts, max_attempts)) = current else { return Ok(None) };
        let attempts = attempts + 1;
        if attempts < max_attempts {
            let run_at = now + backoff_ms(attempts, 500, 60_000);
            tx.execute(
                "UPDATE tasks SET status = 'pending', attempts = ?, error = ?, run_at = ?, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
                params![attempts, error, run_at, now, id],
            )?;
            log_event(tx, id, "retry_scheduled", &json!({ "error": error, "runAt": run_at, "attempt": attempts }), now)?;
            append_event_in(tx, "task.retry_scheduled", "tasks", &json!({ "taskId": id, "error": error }), now)?;
        } else {
            tx.execute(
                "UPDATE tasks SET status = 'dead', attempts = ?, error = ?, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
                params![attempts, error, now, id],
            )?;
            log_event(tx, id, "dead", &json!({ "error": error, "attempts": attempts }), now)?;
            append_event_in(tx, "task.dead", "tasks", &json!({ "taskId": id, "error": error }), now)?;
        }
        Ok(query_task(tx, id)?)
    })
}

/// Dead-letter a task immediately, without retrying.
pub fn dead_letter_task(id: &str, error: &str) -> anyhow::Result<Option<Task>> {
    with_tx(|tx| {
        let now = now_ms();
        let changed = tx.execute(
            "UPDATE tasks SET status = 'dead', error = ?, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
            params![error, now, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        log_event(tx, id, "dead", &json!({ "error": error, "reason": "permanent" }), now)?;
        append_event_in(tx, "task.dead", "tasks", &json!({ "taskId": id, "error": error }), now)?;
        Ok(query_task(tx, id)?)
    })
}

pub fn cancel_task(id: &str) -> anyhow::Result<Option<Task>> {
    with_tx(|tx| {
        let now = now_ms();
        let changed = tx.execute(
            "UPDATE tasks SET status = 'cancelled', lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ? AND status IN ('pending','running')",
            params![now, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        log_event(tx, id, "cancelled", &json!({}), now)?;
        append_event_in(tx, "task.cancelled", "tasks", &json!({ "taskId": id }), now)?;
        Ok(query_task(tx, id)?)
    })
}

/// Retry a failed/dead/cancelled task now.
pub fn retry_task(id: &str) -> anyhow::Result<Option<Task>> {
    with_tx(|tx| {
        let now = now_ms();
        let changed = tx.execute(
            "UPDATE tasks SET status = 'pending', run_at = ?, error = NULL, updated_at = ? WHERE id = ? AND status IN ('failed','dead','cancelled')",
            params![now, now, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        log_event(tx, id, "enqueued", &json!({ "retry": true }), now)?;
        Ok(query_task(tx, id)?)
    })
}

/// Reaper: requeue tasks whose lease expired while 'running'. Returns count.
pub fn reap_stalled() -> anyhow::Result<usize> {
    with_tx(|tx| {
        let now = now_ms();
        let stalled: Vec<(String, i64, i64)> = {
            let mut stmt = tx.prepare(
                "SELECT id, attempts, max_attempts FROM tasks WHERE status = 'running' AND lease_expires_at IS NOT NULL AND lease_expires_at <= ?",
            )?;
            let rows = stmt.query_map(params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };
        let mut n = 0usize;
        for (id, attempts, max_attempts) in stalled {
            let attempts = attempts + 1;
            let will_retry = attempts < max_attempts;
            if will_retry {
                tx.execute(
                    "UPDATE tasks SET status = 'pending', attempts = ?, run_at = ?, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
                    params![attempts, now, now, id],
                )?;
                log_event(tx, &id, "reaped", &json!({ "willRetry": true, "attempts": attempts }), now)?;
            } else {
                tx.execute(
                    "UPDATE tasks SET status = 'dead', attempts = ?, lease_owner = NULL, lease_expires_at = NULL, updated_at = ? WHERE id = ?",
                    params![attempts, now, id],
                )?;
                log_event(tx, &id, "dead", &json!({ "reason": "lease expired", "attempts": attempts }), now)?;
            }
            append_event_in(tx, "task.reaped", "tasks", &json!({ "taskId": id, "willRetry": will_retry }), now)?;
            n += 1;
        }
        Ok(n)
    })
}

#[allow(dead_code)]
fn _assert_object(v: Json) -> JsonObject {
    match v {
        Value::Object(o) => o,
        _ => JsonObject::new(),
    }
}
