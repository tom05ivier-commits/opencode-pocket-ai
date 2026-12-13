// SPDX-License-Identifier: LicenseRef-opencode-pocket-ai-1.0
// Copyright (c) 2026 Tomi Vier (Owner/CEO)

use std::sync::{Mutex, OnceLock};

use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::Value;

use crate::store::db::{now_ms, with_db};

#[derive(Debug, Clone, Serialize)]
pub struct DomainEvent {
    pub id: i64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub at: i64,
    pub source: String,
    pub data: Value,
}

type Listener = Box<dyn Fn(&DomainEvent) + Send + Sync>;

fn listeners() -> &'static Mutex<Vec<(u64, Listener)>> {
    static LISTENERS: OnceLock<Mutex<Vec<(u64, Listener)>>> = OnceLock::new();
    LISTENERS.get_or_init(|| Mutex::new(Vec::new()))
}

fn next_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Insert an event inside an existing transaction/connection.
pub fn append_event_in(conn: &Connection, event_type: &str, source: &str, data: &Value, at: i64) -> rusqlite::Result<DomainEvent> {
    let id: i64 = conn.query_row(
        "INSERT INTO events(type, at, source, data) VALUES (?, ?, ?, ?) RETURNING id",
        params![event_type, at, source, data.to_string()],
        |r| r.get(0),
    )?;
    Ok(DomainEvent { id, event_type: event_type.to_string(), at, source: source.to_string(), data: data.clone() })
}

/// Append an event to the durable log and notify in-process listeners.
pub fn append_event(event_type: &str, source: &str, data: Value) -> anyhow::Result<DomainEvent> {
    let evt = with_db(|conn| append_event_in(conn, event_type, source, &data, now_ms()))?;
    for (_, listener) in listeners().lock().unwrap().iter() {
        listener(&evt);
    }
    Ok(evt)
}

pub fn list_events(event_type: Option<&str>, since: Option<i64>, limit: Option<i64>) -> anyhow::Result<Vec<DomainEvent>> {
    let mut sql = String::from("SELECT id, type, at, source, data FROM events");
    let mut clauses: Vec<&str> = Vec::new();
    if event_type.is_some() {
        clauses.push("type = ?");
    }
    if since.is_some() {
        clauses.push("id > ?");
    }
    if !clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&clauses.join(" AND "));
    }
    let limit = limit.unwrap_or(100).clamp(1, 1000);
    sql.push_str(" ORDER BY id ASC LIMIT ?");

    with_db(|conn| {
        let mut stmt = conn.prepare(&sql)?;
        let mut param_values: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if let Some(t) = event_type {
            param_values.push(Box::new(t.to_string()));
        }
        if let Some(s) = since {
            param_values.push(Box::new(s));
        }
        param_values.push(Box::new(limit));
        let params_ref: Vec<&dyn rusqlite::ToSql> = param_values.iter().map(|p| p.as_ref()).collect();
        let rows = stmt.query_map(params_ref.as_slice(), |r| {
            let data: String = r.get(4)?;
            Ok(DomainEvent {
                id: r.get(0)?,
                event_type: r.get(1)?,
                at: r.get(2)?,
                source: r.get(3)?,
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

pub fn on_event(listener: impl Fn(&DomainEvent) + Send + Sync + 'static) -> u64 {
    let id = next_id();
    listeners().lock().unwrap().push((id, Box::new(listener)));
    id
}

pub fn off_event(id: u64) {
    listeners().lock().unwrap().retain(|(lid, _)| *lid != id);
}
